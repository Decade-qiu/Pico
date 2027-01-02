import { batch, createSignal, createRoot, createEffect, on } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { t } from "../i18n";
import {
  closeSwitchConnections,
  dismissSwitchCheck,
  getProxiesSnapshot,
  inspectSwitchConnections,
  selectProxyNode,
  testGroupDelay,
  testProxyDelay,
  updateProxyProvider,
} from "../ipc/commands";
import type {
  ProxiesSnapshotDto,
  ProxySortMode,
  SwitchCheckReportDto,
  SwitchCheckSummaryDto,
} from "../ipc/types";
import { createThrottledBatcher, DELAY_BATCH_MS, isBuiltinNode } from "../utils/proxies";
import { appSettings, updateAppSettingsPatch, coreStatus, activePage, committedPage, windowVisible } from "./appStore";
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

export const proxySortOptions = [
  ["default", "proxies.sort.default"],
  ["delay_asc", "proxies.sort.delay"],
  ["name_asc", "proxies.sort.name"],
] as const;

// Keep per-group choices through filtering and navigation, never across core generations.
const [groupSorts, setGroupSorts] = createSignal(new Map<string, ProxySortMode>());
export const groupSort = (name: string) => groupSorts().get(name) ?? appSettings().proxySortMode;
export function setGroupSort(name: string, mode: ProxySortMode) {
  setGroupSorts((prev) => new Map(prev).set(name, mode));
}
export async function setDefaultProxySort(mode: ProxySortMode) {
  try {
    await updateAppSettingsPatch({ proxySortMode: mode });
    setGroupSorts(new Map());
  } catch {
    flashProxyNotice(false, () => t("proxies.saveFailed"));
  }
}

const [proxiesSnapshot, setProxiesSnapshot] = createSignal<ProxiesSnapshotDto | null>(null);
const [loadingProxies, setLoadingProxies] = createSignal(false);
const [proxiesError, setProxiesError] = createSignal<string | null>(null);
const [proxySearch, _setProxySearch] = createSignal("");
// Per-key reactive stores: updating one node's test state or latency only
// invalidates the cards/groups referencing that specific key.
const [testingGroups, setTestingGroups] = createStore<Record<string, boolean>>({});
const [testingNodes, setTestingNodes] = createStore<Record<string, boolean>>({});
const [timedOutNodes, setTimedOutNodes] = createStore<Record<string, boolean>>({});
const [switchingGroups, setSwitchingGroups] = createStore<Record<string, boolean>>({});
const [nodeDelays, setNodeDelays] = createStore<Record<string, number | undefined>>({});
const [updatingProviderId, setUpdatingProviderId] = createSignal<string | null>(null);
const [collapsedGroups, _setCollapsedGroups] = createSignal<Record<string, boolean>>(
  loadSavedCollapsed()
);
const [filterCollapsedGroups, setFilterCollapsedGroups] = createSignal<Record<string, boolean>>(
  {}
);
const [favoritesOnly, _setFavoritesOnly] = createSignal(false);
const [proxyNotice, setProxyNotice] = createSignal<{ ok: boolean; msg: () => string } | null>(null);
const [switchCheckSummary, setSwitchCheckSummary] = createSignal<SwitchCheckSummaryDto | null>(null);
const [switchCheckReport, setSwitchCheckReport] = createSignal<SwitchCheckReportDto | null>(null);
const [switchCheckOpen, setSwitchCheckOpen] = createSignal(false);
const [switchCheckLoading, setSwitchCheckLoading] = createSignal(false);

const proxiesVisible = () =>
  activePage() === "proxies" && committedPage() === "proxies" && windowVisible();

let noticeTimer: number | undefined;
let snapshotReqSeq = 0;
let switchInspectSeq = 0;

interface DelayPatch {
  delay: number | undefined;
  timedOut: boolean;
}

const delayBatcher = createThrottledBatcher<string, DelayPatch>(DELAY_BATCH_MS, (entries) => {
  batch(() => {
    for (const [name, patch] of entries) {
      setNodeDelays(name, patch.delay);
      setTimedOutNodes(name, patch.timedOut);
    }
  });
});

// Invalidate in-flight delay batches even if the page is currently unmounted.
createRoot(() => createEffect(on(() => coreStatus()?.generation, () => {
  setGroupSorts(new Map());
  ++snapshotReqSeq;
  ++switchInspectSeq;
  delayBatcher.clear();
  setProxiesSnapshot(null);
  setProxiesError(null);
  setLoadingProxies(false);
  setSwitchCheckSummary(null);
  setSwitchCheckReport(null);
  setSwitchCheckOpen(false);
  setSwitchCheckLoading(false);
  setUpdatingProviderId(null);
  setTestingGroups(reconcile({}));
  setTestingNodes(reconcile({}));
  setSwitchingGroups(reconcile({}));
  setNodeDelays(reconcile({}));
  setTimedOutNodes(reconcile({}));
  if (proxiesVisible() && ["managed", "external"].includes(coreStatus()?.source ?? "")) void loadProxiesSnapshot(true);
}, { defer: true })));

function applyFreshSnapshot(snap: ProxiesSnapshotDto) {
  delayBatcher.clear();
  const nextDelays: Record<string, number | undefined> = {};
  const nextTimedOut: Record<string, boolean> = {};
  for (const [name, node] of Object.entries(snap.nodes)) {
    const valid = node.delay && node.delay > 0 ? node.delay : undefined;
    nextDelays[name] = valid;
    if (node.delay === 0 || (valid === undefined && timedOutNodes[name])) {
      nextTimedOut[name] = true;
    }
  }
  batch(() => {
    setNodeDelays(reconcile(nextDelays));
    setTimedOutNodes(reconcile(nextTimedOut));
    setProxiesSnapshot(snap);
  });
}

function flashProxyError(error: unknown) {
  flashProxyNotice(false, () => privacyMode() ? t("privacy.error") : String(error));
}

export function clearProxyNotice() {
  window.clearTimeout(noticeTimer);
  noticeTimer = undefined;
  setProxyNotice(null);
}

export function flashProxyNotice(ok: boolean, msg: string | (() => string)) {
  if (!proxiesVisible()) return;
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
    return;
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
  if (!proxiesVisible() || (!force && loadingProxies())) return;
  const reqId = ++snapshotReqSeq;
  setLoadingProxies(true);
  setProxiesError(null);
  try {
    const snap = await getProxiesSnapshot();
    if (reqId === snapshotReqSeq && proxiesVisible()) {
      applyFreshSnapshot(snap);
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
  if (switchingGroups[groupName]) return;
  const snap = proxiesSnapshot();
  if (!snap) return;
  const targetGroup = snap.groups.find((g) => g.name === groupName);
  if (targetGroup?.nodeType.toLowerCase() !== "selector" || !targetGroup.all.includes(nodeName) || targetGroup.now === nodeName) return;

  const generation = coreStatus()?.generation;
  const prevNow = targetGroup.now;
  setSwitchingGroups(groupName, true);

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
    if (generation !== coreStatus()?.generation) return;

    switchInspectSeq++;
    setSwitchCheckLoading(false);
    if (summary) {
      setSwitchCheckSummary(summary);
      setSwitchCheckReport(null);
      // Immediately inspect once so the user gets live stale-connection count without auto-closing anything
      if (proxiesVisible()) void handleInspectSwitchConnections();
    } else {
      setSwitchCheckSummary(null);
      setSwitchCheckReport(null);
      setSwitchCheckOpen(false);
    }
  } catch (e) {
    if (generation !== coreStatus()?.generation) return;
    patchNow(prevNow);
    void loadProxiesSnapshot(true);
    flashProxyError(e);
  } finally {
    if (generation === coreStatus()?.generation) setSwitchingGroups(groupName, false);
  }
}

export async function handleInspectSwitchConnections() {
  const seq = ++switchInspectSeq;
  setSwitchCheckLoading(true);
  try {
    const report = await inspectSwitchConnections();
    if (seq !== switchInspectSeq) return;
    // Only show expiry/reconnect notices for a check the user can already see.
    if (!switchCheckSummary() && report.status !== "active") return;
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
    if (proxiesVisible()) await handleInspectSwitchConnections();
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
    if (proxiesVisible()) await handleInspectSwitchConnections();
    return closed;
  } catch (e) {
    if (String(e) === "switch_check_invalid") {
      flashProxyNotice(false, t("proxies.switchCheck.invalid"));
      if (proxiesVisible()) await handleInspectSwitchConnections();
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
  if (testingNodes[nodeName]) return;
  const epoch = snapshotReqSeq;
  const generation = coreStatus()?.generation;
  setTestingNodes(nodeName, true);
  try {
    const delay = await testProxyDelay(nodeName);
    if (epoch !== snapshotReqSeq) return;
    const validDelay = delay && delay > 0 ? delay : undefined;
    delayBatcher.enqueue(nodeName, {
      delay: validDelay,
      timedOut: validDelay === undefined,
    });
  } catch (e) {
    if (generation === coreStatus()?.generation) flashProxyError(e);
  } finally {
    if (generation === coreStatus()?.generation) setTestingNodes(nodeName, false);
  }
}

export async function handleTestGroupDelay(groupName: string) {
  if (testingGroups[groupName]) return;
  const epoch = snapshotReqSeq;
  const generation = coreStatus()?.generation;
  setTestingGroups(groupName, true);
  try {
    const delays = await testGroupDelay(groupName);
    if (epoch !== snapshotReqSeq) return;
    const snap = proxiesSnapshot();
    const members = snap?.groups.find((g) => g.name === groupName)?.all ?? [];
    const nodesSnapshot = snap?.nodes ?? {};

    const isNestedPolicyGroup = (name: string) =>
      (nodesSnapshot[name]?.all.length ?? 0) > 0;

    const patches = new Map<string, DelayPatch>();
    for (const member of members) {
      if (isBuiltinNode(member) || isNestedPolicyGroup(member)) {
        continue;
      }
      const d = delays[member];
      const valid = d && d > 0 ? d : undefined;
      patches.set(member, { delay: valid, timedOut: valid === undefined });
    }
    for (const [name, d] of Object.entries(delays)) {
      if (d > 0) {
        patches.set(name, { delay: d, timedOut: false });
      }
    }
    delayBatcher.enqueueMany(patches);
  } catch (e) {
    if (generation === coreStatus()?.generation) flashProxyError(e);
  } finally {
    if (generation === coreStatus()?.generation) setTestingGroups(groupName, false);
  }
}

export async function handleUpdateProvider(name: string) {
  if (updatingProviderId()) return;
  setUpdatingProviderId(name);
  const generation = coreStatus()?.generation;
  try {
    const fresh = await updateProxyProvider(name);
    if (coreStatus()?.generation !== generation) return;
    snapshotReqSeq++;
    setLoadingProxies(false);
    setProxiesError(null);
    applyFreshSnapshot(fresh);
    flashProxyNotice(
      true,
      () => `${maskSubscriptionName(name)} · ${t("proxies.sub.updateDone")}`
    );
  } catch (e) {
    if (generation === coreStatus()?.generation) flashProxyError(e);
  } finally {
    if (generation === coreStatus()?.generation) setUpdatingProviderId(null);
  }
}

export {
  favoritesOnly,
  loadingProxies,
  nodeDelays,
  proxiesError,
  proxiesSnapshot,
  proxyNotice,
  proxySearch,
  setSwitchCheckOpen,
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
