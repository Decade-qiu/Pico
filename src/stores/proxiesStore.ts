import { createSignal } from "solid-js";
import { t } from "../i18n";
import {
  getProxiesSnapshot,
  openClashClient,
  refreshProfileUserinfo,
  selectProxyNode,
  testGroupDelay,
  testProxyDelay,
  updateProxyProvider,
} from "../ipc/commands";
import type { ProxiesSnapshotDto, ProxyNodeDto } from "../ipc/types";

const COLLAPSE_STORAGE_KEY = "pico.proxyGroupCollapsed";

function loadSavedCollapsed(): Record<string, boolean> {
  if (typeof localStorage === "undefined") return {};
  try {
    const raw = localStorage.getItem(COLLAPSE_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (parsed && typeof parsed === "object") {
      return parsed as Record<string, boolean>;
    }
  } catch {
    // ignore invalid cache
  }
  return {};
}

function saveCollapsed(map: Record<string, boolean>) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(COLLAPSE_STORAGE_KEY, JSON.stringify(map));
  } catch {
    // ignore storage errors
  }
}

const [proxiesSnapshot, setProxiesSnapshot] = createSignal<ProxiesSnapshotDto | null>(null);
const [loadingProxies, setLoadingProxies] = createSignal(false);
const [proxiesError, setProxiesError] = createSignal<string | null>(null);
const [proxySearch, setProxySearch] = createSignal("");
const [testingGroups, setTestingGroups] = createSignal<Record<string, boolean>>({});
const [testingNodes, setTestingNodes] = createSignal<Record<string, boolean>>({});
const [timedOutNodes, setTimedOutNodes] = createSignal<Record<string, boolean>>({});
const [switchingGroups, setSwitchingGroups] = createSignal<Record<string, boolean>>({});
const [updatingProviderId, setUpdatingProviderId] = createSignal<string | null>(null);
const [refreshingProfileId, setRefreshingProfileId] = createSignal<string | null>(null);
const [collapsedGroups, _setCollapsedGroups] = createSignal<Record<string, boolean>>(
  loadSavedCollapsed()
);
const [showAllSubs, setShowAllSubs] = createSignal(false);
const [proxyNotice, setProxyNotice] = createSignal<{ ok: boolean; msg: string } | null>(null);

let noticeTimer: number | undefined;
let snapshotReqSeq = 0;

export function flashProxyNotice(ok: boolean, msg: string) {
  setProxyNotice({ ok, msg });
  if (noticeTimer) window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => setProxyNotice(null), 3200);
}

export function isGroupExpanded(groupName: string, index: number, mode: string): boolean {
  const saved = collapsedGroups();
  if (groupName in saved) {
    return !saved[groupName];
  }
  if (mode === "global" && groupName === "GLOBAL") {
    return true;
  }
  return index === 0;
}

export function toggleGroupCollapsed(groupName: string, currentlyExpanded: boolean) {
  const next = { ...collapsedGroups(), [groupName]: currentlyExpanded };
  _setCollapsedGroups(next);
  saveCollapsed(next);
}

export function setGroupExpanded(groupName: string, expanded: boolean) {
  const next = { ...collapsedGroups(), [groupName]: !expanded };
  _setCollapsedGroups(next);
  saveCollapsed(next);
}

export function setAllGroupsExpanded(expanded: boolean) {
  const snap = proxiesSnapshot();
  if (!snap) return;
  const next: Record<string, boolean> = {};
  for (const g of snap.groups) {
    next[g.name] = !expanded;
  }
  _setCollapsedGroups(next);
  saveCollapsed(next);
}

export async function loadProxiesSnapshot(force = false) {
  if (!force && loadingProxies()) return;
  const reqId = ++snapshotReqSeq;
  setLoadingProxies(true);
  setProxiesError(null);
  try {
    const snap = await getProxiesSnapshot();
    if (reqId === snapshotReqSeq) {
      setProxiesSnapshot(snap);
    }
  } catch (e) {
    if (reqId === snapshotReqSeq) {
      setProxiesError(String(e));
    }
  } finally {
    if (reqId === snapshotReqSeq) {
      setLoadingProxies(false);
    }
  }
}

export async function handleSelectProxyNode(groupName: string, nodeName: string) {
  if (switchingGroups()[groupName]) return;
  const snap = proxiesSnapshot();
  if (!snap) return;
  const targetGroup = snap.groups.find((g) => g.name === groupName);
  if (!targetGroup || targetGroup.now === nodeName) return;

  const prevNow = targetGroup.now;
  setSwitchingGroups((prev) => ({ ...prev, [groupName]: true }));

  const patchNow = (nextNow?: string) => {
    setProxiesSnapshot((prev) => {
      if (!prev) return prev;
      const nextGroups = prev.groups.map((g) =>
        g.name === groupName ? { ...g, now: nextNow } : g
      );
      const existingNode = prev.nodes[groupName];
      const nextNodes = existingNode
        ? { ...prev.nodes, [groupName]: { ...existingNode, now: nextNow } }
        : prev.nodes;
      return { ...prev, groups: nextGroups, nodes: nextNodes };
    });
  };

  patchNow(nodeName);
  try {
    await selectProxyNode(groupName, nodeName);
  } catch (e) {
    patchNow(prevNow);
    flashProxyNotice(false, String(e));
  } finally {
    setSwitchingGroups((prev) => {
      const next = { ...prev };
      delete next[groupName];
      return next;
    });
  }
}

export async function handleTestSingleNode(nodeName: string) {
  if (testingNodes()[nodeName]) return;
  setTestingNodes((prev) => ({ ...prev, [nodeName]: true }));
  try {
    const delay = await testProxyDelay(nodeName);
    const validDelay = delay && delay > 0 ? delay : undefined;

    setTimedOutNodes((prev) => {
      const next = { ...prev };
      if (validDelay !== undefined) {
        delete next[nodeName];
      } else {
        next[nodeName] = true;
      }
      return next;
    });

    setProxiesSnapshot((prev) => {
      if (!prev) return prev;
      const existing = prev.nodes[nodeName];
      const nextNodes: Record<string, ProxyNodeDto> = existing
        ? { ...prev.nodes, [nodeName]: { ...existing, delay: validDelay } }
        : prev.nodes;
      const nextGroups = prev.groups.map((g) =>
        g.name === nodeName ? { ...g, delay: validDelay } : g
      );
      return { ...prev, groups: nextGroups, nodes: nextNodes };
    });
  } catch (e) {
    flashProxyNotice(false, String(e));
  } finally {
    setTestingNodes((prev) => {
      const next = { ...prev };
      delete next[nodeName];
      return next;
    });
  }
}

const BUILTIN_DIRECT_NODES = new Set([
  "DIRECT",
  "REJECT",
  "REJECT-DROP",
  "PASS",
  "COMPATIBLE",
]);

export async function handleTestGroupDelay(groupName: string) {
  if (testingGroups()[groupName]) return;
  setTestingGroups((prev) => ({ ...prev, [groupName]: true }));
  try {
    const delays = await testGroupDelay(groupName);
    const snap = proxiesSnapshot();
    const members = snap?.groups.find((g) => g.name === groupName)?.all ?? [];
    const nodesSnapshot = snap?.nodes ?? {};

    const isNestedPolicyGroup = (name: string) =>
      (nodesSnapshot[name]?.all.length ?? 0) > 0;

    setTimedOutNodes((prev) => {
      const next = { ...prev };
      for (const member of members) {
        if (BUILTIN_DIRECT_NODES.has(member.toUpperCase()) || isNestedPolicyGroup(member)) {
          continue;
        }
        const d = delays[member];
        if (d && d > 0) {
          delete next[member];
        } else {
          next[member] = true;
        }
      }
      for (const [k, v] of Object.entries(delays)) {
        if (v > 0) delete next[k];
      }
      return next;
    });

    setProxiesSnapshot((prev) => {
      if (!prev) return prev;
      const nextNodes = { ...prev.nodes };
      for (const member of members) {
        if (
          BUILTIN_DIRECT_NODES.has(member.toUpperCase()) ||
          (nextNodes[member]?.all.length ?? 0) > 0
        ) {
          continue;
        }
        const existing = nextNodes[member];
        if (!existing) continue;
        const d = delays[member];
        nextNodes[member] = {
          ...existing,
          delay: d && d > 0 ? d : undefined,
        };
      }
      for (const [name, d] of Object.entries(delays)) {
        const existing = nextNodes[name];
        if (existing && d > 0) {
          nextNodes[name] = { ...existing, delay: d };
        }
      }
      const nextGroups = prev.groups.map((g) => {
        const updated = nextNodes[g.name];
        return updated ? { ...g, delay: updated.delay } : g;
      });
      return { ...prev, groups: nextGroups, nodes: nextNodes };
    });
  } catch (e) {
    flashProxyNotice(false, String(e));
  } finally {
    setTestingGroups((prev) => {
      const next = { ...prev };
      delete next[groupName];
      return next;
    });
  }
}

export async function handleUpdateProvider(name: string) {
  if (updatingProviderId()) return;
  setUpdatingProviderId(name);
  try {
    const fresh = await updateProxyProvider(name);
    snapshotReqSeq++;
    setLoadingProxies(false);
    setProxiesError(null);
    setProxiesSnapshot(fresh);
    flashProxyNotice(true, `${name} · ${t("proxies.sub.updateDone")}`);
  } catch (e) {
    flashProxyNotice(false, String(e));
  } finally {
    setUpdatingProviderId(null);
  }
}

export async function handleRefreshProfileQuota(profileId: string) {
  if (refreshingProfileId()) return;
  setRefreshingProfileId(profileId);
  try {
    const info = await refreshProfileUserinfo(profileId);
    if (!info) {
      flashProxyNotice(false, t("proxies.sub.quotaUnavailable"));
      return;
    }
    setProxiesSnapshot((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        subscriptions: prev.subscriptions.map((sub) =>
          sub.id === profileId ? { ...sub, subscriptionInfo: info } : sub
        ),
      };
    });
    flashProxyNotice(true, t("proxies.sub.quotaUpdated"));
  } catch (e) {
    flashProxyNotice(false, String(e));
  } finally {
    setRefreshingProfileId(null);
  }
}

export async function handleOpenClashClient(clientName: string) {
  try {
    await openClashClient(clientName);
  } catch (e) {
    flashProxyNotice(false, String(e));
  }
}

export {
  loadingProxies,
  proxiesError,
  proxiesSnapshot,
  proxyNotice,
  proxySearch,
  refreshingProfileId,
  setProxySearch,
  setShowAllSubs,
  showAllSubs,
  switchingGroups,
  testingGroups,
  testingNodes,
  timedOutNodes,
  updatingProviderId,
};
