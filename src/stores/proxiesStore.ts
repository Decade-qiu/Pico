import { createSignal } from "solid-js";
import { t } from "../i18n";
import {
  closeSwitchConnections,
  dismissSwitchCheck,
  getProxiesSnapshot,
  inspectSwitchConnections,
  openClashClient,
  refreshProfileUserinfo,
  selectProxyNode,
  testGroupDelay,
  testProxyDelay,
  updateProxyProvider,
} from "../ipc/commands";
import type {
  ProxiesSnapshotDto,
  ProxyNodeDto,
  SwitchCheckReportDto,
  SwitchCheckSummaryDto,
} from "../ipc/types";
import { setAppSettings, updateAppSettingsPatch } from "./appStore";
import { maskProxyGroup, maskSubscriptionName, privacyMode } from "./privacyStore";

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
const [proxySearch, _setProxySearch] = createSignal("");
const [testingGroups, setTestingGroups] = createSignal<Record<string, boolean>>({});
const [testingNodes, setTestingNodes] = createSignal<Record<string, boolean>>({});
const [timedOutNodes, setTimedOutNodes] = createSignal<Record<string, boolean>>({});
const [switchingGroups, setSwitchingGroups] = createSignal<Record<string, boolean>>({});
const [updatingProviderId, setUpdatingProviderId] = createSignal<string | null>(null);
const [refreshingProfileId, setRefreshingProfileId] = createSignal<string | null>(null);
const [collapsedGroups, _setCollapsedGroups] = createSignal<Record<string, boolean>>(
  loadSavedCollapsed()
);
const [filterCollapsedGroups, setFilterCollapsedGroups] = createSignal<Record<string, boolean>>(
  {}
);
const [showAllSubs, setShowAllSubs] = createSignal(false);
const [favoritesOnly, _setFavoritesOnly] = createSignal(false);
const [proxyNotice, setProxyNotice] = createSignal<{ ok: boolean; msg: () => string } | null>(null);
const [switchCheckSummary, setSwitchCheckSummary] = createSignal<SwitchCheckSummaryDto | null>(null);
const [switchCheckReport, setSwitchCheckReport] = createSignal<SwitchCheckReportDto | null>(null);
const [switchCheckOpen, setSwitchCheckOpen] = createSignal(false);
const [switchCheckLoading, setSwitchCheckLoading] = createSignal(false);

let noticeTimer: number | undefined;
let snapshotReqSeq = 0;
let switchInspectSeq = 0;

function flashProxyError(error: unknown) {
  flashProxyNotice(false, () => privacyMode() ? t("privacy.error") : String(error));
}

export function flashProxyNotice(ok: boolean, msg: string | (() => string)) {
  setProxyNotice({ ok, msg: typeof msg === "string" ? () => msg : msg });
  if (noticeTimer) window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => setProxyNotice(null), 3200);
}

const isProxiesFiltered = () => proxySearch().trim().length > 0 || favoritesOnly();

export function setProxySearch(next: string) {
  const wasEmpty = proxySearch().trim().length === 0;
  const isEmpty = next.trim().length === 0;
  _setProxySearch(next);
  if (wasEmpty !== isEmpty) {
    setFilterCollapsedGroups({});
  }
}

export function setFavoritesOnly(next: boolean) {
  _setFavoritesOnly(next);
  setFilterCollapsedGroups({});
}

export function isGroupExpanded(groupName: string, index: number, mode: string): boolean {
  if (isProxiesFiltered()) {
    const overrides = filterCollapsedGroups();
    if (groupName in overrides) {
      return !overrides[groupName];
    }
    return true;
  }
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
  if (isProxiesFiltered()) {
    setFilterCollapsedGroups((prev) => ({ ...prev, [groupName]: currentlyExpanded }));
    return;
  }
  const next = { ...collapsedGroups(), [groupName]: currentlyExpanded };
  _setCollapsedGroups(next);
  saveCollapsed(next);
}

export function setGroupExpanded(groupName: string, expanded: boolean) {
  if (isProxiesFiltered()) {
    setFilterCollapsedGroups((prev) => ({ ...prev, [groupName]: !expanded }));
  }
  const next = { ...collapsedGroups(), [groupName]: !expanded };
  _setCollapsedGroups(next);
  saveCollapsed(next);
}

export function setAllGroupsExpanded(expanded: boolean, groupNames?: string[]) {
  const snap = proxiesSnapshot();
  if (!snap) return;
  if (isProxiesFiltered()) {
    const targets = groupNames ?? snap.groups.map((g) => g.name);
    const next: Record<string, boolean> = { ...filterCollapsedGroups() };
    for (const name of targets) {
      next[name] = !expanded;
    }
    setFilterCollapsedGroups(next);
    return;
  }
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
    const summary = await selectProxyNode(groupName, nodeName, prevNow);
    const nowSec = Math.floor(Date.now() / 1000);
    // Keep frontend settings mirror in sync with persisted recent_proxy_switches immediately
    setAppSettings((prev) => {
      const nextRecent = [
        { group: groupName, node: nodeName, switchedAt: nowSec },
        ...prev.recentProxySwitches.filter(
          (e) => !(e.group === groupName && e.node === nodeName)
        ),
      ].slice(0, 12);
      return { ...prev, recentProxySwitches: nextRecent };
    });

    switchInspectSeq++;
    setSwitchCheckLoading(false);
    if (summary) {
      setSwitchCheckSummary(summary);
      setSwitchCheckReport(null);
      // Immediately inspect once so the user gets live stale-connection count without auto-closing anything
      void handleInspectSwitchConnections();
    } else {
      setSwitchCheckSummary(null);
      setSwitchCheckReport(null);
      setSwitchCheckOpen(false);
    }
  } catch (e) {
    patchNow(prevNow);
    flashProxyError(e);
  } finally {
    setSwitchingGroups((prev) => {
      const next = { ...prev };
      delete next[groupName];
      return next;
    });
  }
}

export async function handleInspectSwitchConnections() {
  const seq = ++switchInspectSeq;
  setSwitchCheckLoading(true);
  try {
    const report = await inspectSwitchConnections();
    if (seq !== switchInspectSeq) return;
    setSwitchCheckReport(report);
    if (report.summary) {
      setSwitchCheckSummary(report.summary);
    } else if (report.status === "none") {
      setSwitchCheckSummary(null);
      setSwitchCheckOpen(false);
    }
  } catch (e) {
    if (seq !== switchInspectSeq) return;
    flashProxyError(e);
  } finally {
    if (seq === switchInspectSeq) {
      setSwitchCheckLoading(false);
    }
  }
}

export async function handleCloseSwitchConnections(
  check: SwitchCheckSummaryDto,
  ids: string[]
): Promise<number> {
  if (ids.length === 0 || check.id !== switchCheckSummary()?.id) return 0;
  if (Date.now() >= check.expiresAt * 1000) {
    await handleInspectSwitchConnections();
    return 0;
  }
  try {
    const closed = await closeSwitchConnections({ checkId: check.id, ids });
    const grp = check.group;
    flashProxyNotice(
      true,
      () => t("proxies.switchCheck.closedNotice")
        .replace("{n}", String(closed))
        .replace("{group}", grp ? maskProxyGroup(grp) : "")
    );
    await handleInspectSwitchConnections();
    return closed;
  } catch (e) {
    if (String(e) === "switch_check_invalid") {
      flashProxyNotice(false, t("proxies.switchCheck.invalid"));
      await handleInspectSwitchConnections();
    } else {
      flashProxyError(e);
    }
    return 0;
  }
}

export async function handleDismissSwitchCheck() {
  switchInspectSeq++;
  setSwitchCheckSummary(null);
  setSwitchCheckReport(null);
  setSwitchCheckOpen(false);
  setSwitchCheckLoading(false);
  try {
    await dismissSwitchCheck();
  } catch {
    // ignore
  }
}

export async function handleToggleFavoriteNode(nodeName: string) {
  try {
    await updateAppSettingsPatch((prev) => {
      const cur = prev.favoriteNodes;
      const exists = cur.includes(nodeName);
      const next = exists
        ? cur.filter((n) => n !== nodeName)
        : [nodeName, ...cur].slice(0, 200);
      return { favoriteNodes: next };
    });
  } catch (e) {
    flashProxyError(e);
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
    flashProxyError(e);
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
    flashProxyError(e);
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
    flashProxyNotice(
      true,
      () => `${maskSubscriptionName(name)} · ${t("proxies.sub.updateDone")}`
    );
  } catch (e) {
    flashProxyError(e);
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
    flashProxyError(e);
  } finally {
    setRefreshingProfileId(null);
  }
}

export async function handleOpenClashClient(clientName: string) {
  try {
    await openClashClient(clientName);
  } catch (e) {
    flashProxyError(e);
  }
}

export {
  favoritesOnly,
  loadingProxies,
  proxiesError,
  proxiesSnapshot,
  proxyNotice,
  proxySearch,
  refreshingProfileId,
  setShowAllSubs,
  setSwitchCheckOpen,
  showAllSubs,
  switchCheckLoading,
  switchCheckOpen,
  switchCheckReport,
  switchCheckSummary,
  switchingGroups,
  testingGroups,
  testingNodes,
  timedOutNodes,
  updatingProviderId,
};
