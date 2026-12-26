import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import {
  BoltIcon,
  CheckIcon,
  ChevronRightIcon,
  ClockIcon,
  CloseIcon,
  ExternalLinkIcon,
  RefreshIcon,
  SearchIcon,
  StarIcon,
  SubscriptionIcon,
} from "../components/common/Icons";
import { TrafficSearchInput } from "../components/common/TrafficSearchInput";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { SwitchCheckPanel } from "../components/proxies/SwitchCheckPanel";
import { locale, t, type I18nKey } from "../i18n";
import type {
  ProxyNodeDto,
  ProxySortMode,
  SubscriptionCardDto,
} from "../ipc/types";
import {
  activePage,
  appSettings,
  latestTick,
  openSettings,
  updateAppSettingsPatch,
  windowVisible,
} from "../stores/appStore";
import {
  maskProxyGroup,
  maskProxyNode,
  maskSubscriptionName,
  privacyMode,
} from "../stores/privacyStore";
import {
  favoritesOnly,
  handleInspectSwitchConnections,
  handleOpenClashClient,
  handleRefreshProfileQuota,
  handleSelectProxyNode,
  handleTestGroupDelay,
  handleTestSingleNode,
  handleToggleFavoriteNode,
  handleUpdateProvider,
  isGroupExpanded,
  loadingProxies,
  loadProxiesSnapshot,
  proxiesError,
  proxiesSnapshot,
  proxyNotice,
  proxySearch,
  refreshingProfileId,
  setAllGroupsExpanded,
  setFavoritesOnly,
  setGroupExpanded,
  setProxySearch,
  setShowAllSubs,
  showAllSubs,
  switchCheckSummary,
  switchingGroups,
  testingGroups,
  testingNodes,
  timedOutNodes,
  toggleGroupCollapsed,
  updatingProviderId,
} from "../stores/proxiesStore";
import { formatBytes } from "../utils/format";

const SORT_OPTIONS: { id: ProxySortMode; labelKey: I18nKey }[] = [
  { id: "default", labelKey: "proxies.sort.default" },
  { id: "delay_asc", labelKey: "proxies.sort.delay" },
  { id: "name_asc", labelKey: "proxies.sort.name" },
];

const BUILTIN_NODES = new Set(["DIRECT", "REJECT", "REJECT-DROP", "PASS", "COMPATIBLE"]);

interface VisibleGroupEntry {
  group: ProxyNodeDto;
  originalIndex: number;
  members: string[];
  totalCount: number;
}

function sameStringArray(a: string[] | undefined, b: string[]): boolean {
  if (!a || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function isBuiltinNode(name: string): boolean {
  return BUILTIN_NODES.has(name.toUpperCase());
}

function isNestedGroup(name: string, nodes: Record<string, ProxyNodeDto>): boolean {
  return (nodes[name]?.all.length ?? 0) > 0;
}

function resolveNodeDelay(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  depth = 0
): number | undefined {
  const entry = nodes[name];
  if (!entry) return undefined;
  // For nested policy groups whose active target exists in `nodes`, always delegate to
  // the active leaf so latency and timeout state stay in sync without stale group cache.
  if (depth < 4 && entry.all.length > 0 && entry.now && entry.now !== name && nodes[entry.now]) {
    return resolveNodeDelay(entry.now, nodes, depth + 1);
  }
  if (entry.delay && entry.delay > 0) return entry.delay;
  return undefined;
}

function resolveFinalNodeName(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  depth = 0
): string | undefined {
  const entry = nodes[name];
  if (!entry?.now || entry.now === name) return undefined;
  if (depth < 4 && isNestedGroup(entry.now, nodes)) {
    return resolveFinalNodeName(entry.now, nodes, depth + 1) ?? entry.now;
  }
  return entry.now;
}

function cardMapKey(groupName: string, memberName: string): string {
  return `${groupName}\u0000${memberName}`;
}

function delayColor(delay?: number): string {
  if (!delay || delay <= 0) return "var(--label-tertiary)";
  if (delay < 150) return "var(--status-ok)";
  if (delay <= 400) return "var(--status-warn)";
  return "var(--status-danger)";
}

function formatDateYmd(unixSec: number): string {
  const d = new Date(unixSec * 1000);
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  return `${y}-${m}-${day}`;
}

function formatRelativeUpdated(unixSec?: number): string | null {
  if (!unixSec || unixSec <= 0) return null;
  const diffSec = Math.max(0, Math.floor(Date.now() / 1000) - unixSec);
  const isEn = locale() === "en";
  if (diffSec < 60) return t("proxies.sub.updatedJustNow");
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) {
    return isEn
      ? `${mins}${t("proxies.sub.updatedMinsAgo")}`
      : `${mins} ${t("proxies.sub.updatedMinsAgo")}`;
  }
  const hours = Math.floor(mins / 60);
  if (hours < 24) {
    return isEn
      ? `${hours}${t("proxies.sub.updatedHoursAgo")}`
      : `${hours} ${t("proxies.sub.updatedHoursAgo")}`;
  }
  const days = Math.floor(hours / 24);
  return isEn
    ? `${days}${t("proxies.sub.updatedDaysAgo")}`
    : `${days} ${t("proxies.sub.updatedDaysAgo")}`;
}

function formatExpireSummary(expire?: number): { text: string; expired: boolean } {
  if (!expire || expire <= 0) {
    return { text: t("proxies.sub.unlimited"), expired: false };
  }
  const dateStr = formatDateYmd(expire);
  const nowSec = Math.floor(Date.now() / 1000);
  const diffDays = Math.ceil((expire - nowSec) / 86400);
  if (diffDays < 0) {
    return { text: `${dateStr} · ${t("proxies.sub.expired")}`, expired: true };
  }
  const prefix = t("proxies.sub.daysLeftPrefix");
  const suffix = t("proxies.sub.daysLeft");
  const countdown = prefix ? `${prefix} ${diffDays} ${suffix}` : `${diffDays}${suffix}`;
  return { text: `${dateStr} (${countdown})`, expired: false };
}

export function ProxiesPage() {
  const [showSkeleton, setShowSkeleton] = createSignal(false);
  const [locatedCardKey, setLocatedCardKey] = createSignal<string | null>(null);
  const cardRefs = new Map<string, HTMLElement>();
  let locateTimer: number | undefined;

  onMount(() => {
    void loadProxiesSnapshot();
    if (switchCheckSummary()) {
      void handleInspectSwitchConnections();
    }
  });

  // Hide-on-Close preserves mounted WebView; refresh snapshot when window reopens on this page.
  let prevVisible = windowVisible();
  createEffect(() => {
    const visible = windowVisible();
    if (visible && !prevVisible && activePage() === "proxies") {
      void loadProxiesSnapshot();
      if (switchCheckSummary()) {
        void handleInspectSwitchConnections();
      }
    }
    prevVisible = visible;
  });

  let wasConnected = latestTick().connected;
  createEffect(() => {
    const connected = latestTick().connected;
    if (wasConnected && !connected && switchCheckSummary()) {
      void handleInspectSwitchConnections();
    }
    wasConnected = connected;
  });

  // Delay skeleton reveal by 200ms so fast local fetches never flash.
  createEffect(() => {
    if (loadingProxies() && !proxiesSnapshot()) {
      const timer = window.setTimeout(() => setShowSkeleton(true), 200);
      onCleanup(() => window.clearTimeout(timer));
    } else {
      setShowSkeleton(false);
    }
  });

  onCleanup(() => {
    if (locateTimer) window.clearTimeout(locateTimer);
    cardRefs.clear();
  });

  const sortMode = () => appSettings().proxySortMode;
  const hideUnavailable = () => appSettings().hideUnavailableNodes;
  const favoriteNodesSet = createMemo(() => new Set(appSettings().favoriteNodes));
  const recentSwitchesList = createMemo(() => {
    const snap = proxiesSnapshot();
    const recents = appSettings().recentProxySwitches;
    if (!snap) return [];
    const groupByName = new Map(snap.groups.map((g) => [g.name, g]));
    return recents.filter((entry) => {
      const grp = groupByName.get(entry.group);
      return Boolean(grp && grp.all.includes(entry.node));
    });
  });

  const uniqueLeafNodeCount = createMemo(() => {
    const snap = proxiesSnapshot();
    if (!snap) return 0;
    const seen = new Set<string>();
    for (const g of snap.groups) {
      for (const m of g.all) {
        if (isBuiltinNode(m) || isNestedGroup(m, snap.nodes)) continue;
        seen.add(m);
      }
    }
    return seen.size;
  });

  const subscriptionById = createMemo<Record<string, SubscriptionCardDto>>(() => {
    const subs = proxiesSnapshot()?.subscriptions ?? [];
    const map: Record<string, SubscriptionCardDto> = {};
    for (const s of subs) {
      map[s.id] = s;
    }
    return map;
  });

  const primarySubscriptionIds = createMemo<string[]>((prev) => {
    const subs = proxiesSnapshot()?.subscriptions ?? [];
    if (subs.length === 0) return prev && prev.length === 0 ? prev : [];
    const active = subs.filter((s) => s.isActive);
    const next = (active.length > 0 ? active : [subs[0]]).map((s) => s.id);
    return sameStringArray(prev, next) ? prev! : next;
  });

  const extraSubscriptionIds = createMemo<string[]>((prev) => {
    const subs = proxiesSnapshot()?.subscriptions ?? [];
    const primarySet = new Set(primarySubscriptionIds());
    const next = subs.filter((s) => !primarySet.has(s.id)).map((s) => s.id);
    return sameStringArray(prev, next) ? prev! : next;
  });

  const hasClashVergeProfileSub = createMemo(() =>
    (proxiesSnapshot()?.subscriptions ?? []).some((s) => !s.canNativeUpdate)
  );

  const visibleGroupData = createMemo(() => {
    const snap = proxiesSnapshot();
    const names: string[] = [];
    const byName: Record<string, VisibleGroupEntry> = {};
    if (!snap) return { names, byName };

    const needle = proxySearch().trim().toLowerCase();
    const hideBad = hideUnavailable();
    const onlyFavs = favoritesOnly();
    const favSet = favoriteNodesSet();
    const sort = sortMode();
    const timedOut = timedOutNodes();

    snap.groups.forEach((group, index) => {
      const groupMatchesSearch =
        needle.length > 0 && group.name.toLowerCase().includes(needle);

      const groupHasAnyDelay = group.all.some((name) => {
        if (isBuiltinNode(name) || isNestedGroup(name, snap.nodes)) return false;
        return resolveNodeDelay(name, snap.nodes) !== undefined;
      });

      let members = group.all.filter((memberName) => {
        const info = snap.nodes[memberName];
        const nested = isNestedGroup(memberName, snap.nodes);
        if (onlyFavs && !favSet.has(memberName)) {
          return false;
        }
        if (needle.length > 0 && !groupMatchesSearch) {
          const matchName = memberName.toLowerCase().includes(needle);
          const matchType = (info?.nodeType ?? "").toLowerCase().includes(needle);
          const matchNow = nested
            ? (resolveFinalNodeName(memberName, snap.nodes) ?? "")
                .toLowerCase()
                .includes(needle)
            : false;
          if (!matchName && !matchType && !matchNow) return false;
        }
        if (
          hideBad &&
          memberName !== group.now &&
          !isBuiltinNode(memberName) &&
          !nested
        ) {
          const delay = resolveNodeDelay(memberName, snap.nodes);
          if (timedOut[memberName] || (groupHasAnyDelay && delay === undefined)) {
            return false;
          }
        }
        return true;
      });

      if (sort === "delay_asc") {
        const indexMap = new Map(members.map((m, i) => [m, i]));
        members = [...members].sort((a, b) => {
          const da = resolveNodeDelay(a, snap.nodes);
          const db = resolveNodeDelay(b, snap.nodes);
          const aValid = da !== undefined && da > 0;
          const bValid = db !== undefined && db > 0;
          if (aValid && bValid) return da - db;
          if (aValid) return -1;
          if (bValid) return 1;
          return (indexMap.get(a) ?? 0) - (indexMap.get(b) ?? 0);
        });
      } else if (sort === "name_asc") {
        members = [...members].sort((a, b) => a.localeCompare(b));
      }

      if ((needle.length === 0 && !onlyFavs) || members.length > 0) {
        names.push(group.name);
        byName[group.name] = {
          group,
          originalIndex: index,
          members,
          totalCount: group.all.length,
        };
      }
    });

    return { names, byName };
  });

  const visibleGroupNames = createMemo<string[]>((prev) => {
    const next = visibleGroupData().names;
    return sameStringArray(prev, next) ? prev! : next;
  });

  const locateActiveNode = (groupName: string, activeNodeName: string) => {
    const currentMembers = visibleGroupData().byName[groupName]?.members ?? [];
    if (!currentMembers.includes(activeNodeName) && proxySearch().trim().length > 0) {
      setProxySearch("");
    }
    setGroupExpanded(groupName, true);
    const key = cardMapKey(groupName, activeNodeName);
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        const el = cardRefs.get(key);
        if (el) {
          el.scrollIntoView({ behavior: "smooth", block: "center" });
          setLocatedCardKey(key);
          if (locateTimer) window.clearTimeout(locateTimer);
          locateTimer = window.setTimeout(() => setLocatedCardKey(null), 1200);
        }
      });
    });
  };

  const allExpanded = createMemo(() => {
    const snap = proxiesSnapshot();
    const data = visibleGroupData();
    if (!snap || data.names.length === 0) return false;
    return data.names.every((name) => {
      const e = data.byName[name];
      return e ? isGroupExpanded(name, e.originalIndex, snap.mode) : false;
    });
  });

  const renderSubscriptionCard = (subId: string) => {
    const sub = () => subscriptionById()[subId];
    const info = () => sub()?.subscriptionInfo;
    const used = () => {
      const i = info();
      return i ? i.upload + i.download : 0;
    };
    const total = () => info()?.total ?? 0;
    const hasQuotaBar = () => Boolean(info() && total() > 0);
    const remaining = () => Math.max(0, total() - used());
    const usedPct = () => (total() > 0 ? Math.min(100, (used() / total()) * 100) : 0);
    const remPct = () => Math.max(0, 100 - usedPct());
    const barColor = () => {
      const pct = usedPct();
      if (pct >= 95) return "var(--status-danger)";
      if (pct >= 80) return "var(--status-warn)";
      return "var(--accent)";
    };
    const expireMeta = () => {
      const i = info();
      return i ? formatExpireSummary(i.expire) : null;
    };
    const updatedLabel = () => formatRelativeUpdated(sub()?.updatedAt);
    const isUpdating = () => updatingProviderId() === subId;
    const isRefreshing = () => refreshingProfileId() === subId;

    return (
      <Show when={sub()}>
        {(card) => (
          <div class="macos-card p-4 space-y-2.5">
            <div class="flex flex-wrap items-center justify-between gap-2">
              <div class="flex items-center gap-2 min-w-0">
                <span
                  class="w-7 h-7 rounded-lg inline-flex items-center justify-center shrink-0"
                  style={{
                    background: card().canNativeUpdate
                      ? "var(--accent-soft)"
                      : "var(--surface-control)",
                    color: card().canNativeUpdate ? "var(--accent)" : "var(--label-secondary)",
                  }}
                >
                  <SubscriptionIcon class="w-4 h-4" />
                </span>
                <div class="min-w-0">
                  <div class="flex items-center gap-1.5 flex-wrap">
                    <span class="text-[13.5px] font-semibold truncate">
                      {maskSubscriptionName(card().name)}
                    </span>
                    <span
                      class="px-1.5 py-0.2 rounded text-[10px] font-medium shrink-0"
                      style={{
                        background: card().canNativeUpdate
                          ? "var(--accent-soft)"
                          : "var(--surface-control)",
                        color: card().canNativeUpdate
                          ? "var(--accent)"
                          : "var(--label-secondary)",
                      }}
                    >
                      {card().canNativeUpdate
                        ? t("proxies.sub.providerBadge")
                        : t("proxies.sub.vergeBadge")}
                    </span>
                    <Show when={card().isActive && !card().canNativeUpdate}>
                      <span
                        class="px-1.5 py-0.2 rounded text-[10px] font-medium shrink-0"
                        style={{
                          background: "var(--status-ok-soft)",
                          color: "var(--status-ok)",
                        }}
                      >
                        {t("proxies.sub.active")}
                      </span>
                    </Show>
                    <Show when={typeof card().nodeCount === "number"}>
                      <span
                        class="text-[11px] tabular-nums shrink-0"
                        style={{ color: "var(--label-tertiary)" }}
                      >
                        {card().nodeCount} {t("proxies.nodesCount")}
                      </span>
                    </Show>
                  </div>
                </div>
              </div>

              {/* Per-card primary action only (Open in Client is deduplicated in section header) */}
              <div class="flex items-center gap-1.5 shrink-0">
                <Show
                  when={card().canNativeUpdate}
                  fallback={
                    <button
                      type="button"
                      disabled={isRefreshing()}
                      onClick={() => void handleRefreshProfileQuota(subId)}
                      class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer disabled:opacity-50 transition-colors"
                      style={{
                        background: "var(--surface-control)",
                        color: "var(--label-primary)",
                      }}
                    >
                      <RefreshIcon
                        class={`w-3 h-3 ${isRefreshing() ? "animate-spin" : ""}`}
                      />
                      <span>
                        {isRefreshing()
                          ? t("proxies.sub.refreshingQuota")
                          : t("proxies.sub.refreshQuota")}
                      </span>
                    </button>
                  }
                >
                  <button
                    type="button"
                    disabled={isUpdating()}
                    onClick={() => void handleUpdateProvider(subId)}
                    class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer disabled:opacity-50 transition-colors"
                    style={{
                      background: "var(--accent-soft)",
                      color: "var(--accent)",
                    }}
                  >
                    <RefreshIcon class={`w-3 h-3 ${isUpdating() ? "animate-spin" : ""}`} />
                    <span>
                      {isUpdating()
                        ? t("proxies.sub.updating")
                        : t("proxies.sub.updateNow")}
                    </span>
                  </button>
                </Show>
              </div>
            </div>

            {/* Traffic Quota Progress Bar */}
            <Show
              when={hasQuotaBar()}
              fallback={
                <div
                  class="flex flex-wrap items-center justify-between gap-2 text-[11.5px] tabular-nums"
                  style={{ color: "var(--label-secondary)" }}
                >
                  <span>
                    {expireMeta()
                      ? `${t("proxies.sub.expire")}: ${expireMeta()!.text}`
                      : t("proxies.sub.noQuotaInfo")}
                  </span>
                  <Show when={updatedLabel()}>
                    <span style={{ color: "var(--label-tertiary)" }}>{updatedLabel()}</span>
                  </Show>
                </div>
              }
            >
              <div class="space-y-1.5 tabular-nums">
                <div class="flex flex-wrap items-baseline justify-between gap-2 text-[12px]">
                  <div>
                    <span style={{ color: "var(--label-secondary)" }}>
                      {t("proxies.sub.used")}{" "}
                    </span>
                    <span class="font-semibold">{formatBytes(used())}</span>
                    <span style={{ color: "var(--label-tertiary)" }}>
                      {" "}
                      / {formatBytes(total())}
                    </span>
                  </div>
                  <div class="text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
                    {t("proxies.sub.remaining")}{" "}
                    <strong style={{ color: "var(--label-primary)" }}>
                      {formatBytes(remaining())}
                    </strong>{" "}
                    <span style={{ color: barColor() }}>({remPct().toFixed(1)}%)</span>
                  </div>
                </div>

                <div
                  class="w-full h-1.5 rounded-full overflow-hidden"
                  style={{ background: "var(--rank-track)" }}
                >
                  <div
                    class="h-full rounded-full transition-all duration-300"
                    style={{
                      width: `${Math.max(usedPct() > 0 ? 1.5 : 0, usedPct())}%`,
                      background: barColor(),
                    }}
                  />
                </div>

                <div
                  class="flex flex-wrap items-center justify-between gap-2 text-[11px]"
                  style={{ color: "var(--label-secondary)" }}
                >
                  <div class="flex items-center gap-2.5 flex-wrap">
                    <Show when={expireMeta()}>
                      {(em) => (
                        <span
                          style={{
                            color: em().expired
                              ? "var(--status-danger)"
                              : "var(--label-secondary)",
                          }}
                        >
                          {t("proxies.sub.expire")}: {em().text}
                        </span>
                      )}
                    </Show>
                    <Show when={info()}>
                      {(i) => (
                        <span style={{ color: "var(--label-tertiary)" }}>
                          ↓ {formatBytes(i().download)} · ↑ {formatBytes(i().upload)}
                        </span>
                      )}
                    </Show>
                  </div>
                  <Show when={updatedLabel()}>
                    <span style={{ color: "var(--label-tertiary)" }}>{updatedLabel()}</span>
                  </Show>
                </div>
              </div>
            </Show>
          </div>
        )}
      </Show>
    );
  };

  return (
    <div class="h-full flex flex-col overflow-hidden">
      {/* Pinned 52px Unified Toolbar */}
      <UnifiedToolbar
        title={t("proxies.title")}
        leftExtra={
          <Show when={proxiesSnapshot()}>
            {(snap) => (
              <span
                class="px-2 py-0.5 rounded-full text-[11px] font-medium tabular-nums"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-secondary)",
                }}
              >
                {snap().groups.length} {t("proxies.groupsCount")} ·{" "}
                {uniqueLeafNodeCount()} {t("proxies.nodesCount")}
              </span>
            )}
          </Show>
        }
        right={
          <button
            type="button"
            disabled={loadingProxies()}
            onClick={() => void loadProxiesSnapshot(true)}
            title={t("filter.refresh")}
            class="macos-icon-btn"
          >
            <RefreshIcon class={`w-3.5 h-3.5 ${loadingProxies() ? "animate-spin" : ""}`} />
          </button>
        }
      />

      {/* Main Scrollable Content */}
      <div class="flex-1 overflow-y-auto px-5 py-4 space-y-4">
        {/* Action Toast Banner */}
        <Show when={proxyNotice()}>
          {(notice) => (
            <div
              class="px-3.5 py-2 rounded-xl text-xs font-medium flex items-center justify-between gap-3"
              style={{
                background: notice().ok
                  ? "var(--status-ok-soft)"
                  : "var(--status-danger-soft)",
                color: notice().ok ? "var(--status-ok)" : "var(--status-danger)",
              }}
            >
              <span class="truncate">{notice().msg()}</span>
            </div>
          )}
        </Show>

        {/* Post-Switch Stale & New Connection Inspector (A6) */}
        <SwitchCheckPanel />

        {/* Connection Error Card */}
        <Show when={proxiesError()}>
          {(err) => (
            <div class="macos-card p-5 flex flex-wrap items-center justify-between gap-3">
              <div class="min-w-0 space-y-1">
                <div class="text-[13px] font-semibold" style={{ color: "var(--status-danger)" }}>
                  {t("proxies.loadFailed")}
                </div>
                <div
                  class="text-xs font-mono truncate"
                  style={{ color: "var(--label-secondary)" }}
                >
                  {privacyMode() ? t("privacy.error") : err()}
                </div>
              </div>
              <div class="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  onClick={() => openSettings("connection")}
                  class="px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer"
                  style={{
                    background: "var(--surface-control)",
                    color: "var(--label-primary)",
                  }}
                >
                  {t("proxies.openSettings")}
                </button>
                <button
                  type="button"
                  onClick={() => void loadProxiesSnapshot(true)}
                  class="px-3 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer"
                  style={{ background: "var(--accent)" }}
                >
                  {t("overview.retry")}
                </button>
              </div>
            </div>
          )}
        </Show>

        {/* Minimal Delayed Initial Loading Skeleton (>200ms) */}
        <Show when={showSkeleton() && !proxiesSnapshot() && !proxiesError()}>
          <div class="space-y-4 animate-pulse">
            <div class="macos-card p-4 space-y-3">
              <div class="flex items-center justify-between">
                <div
                  class="h-4 w-44 rounded-md"
                  style={{ background: "var(--surface-control)" }}
                />
                <div
                  class="h-6 w-20 rounded-lg"
                  style={{ background: "var(--surface-control)" }}
                />
              </div>
              <div
                class="h-1.5 w-full rounded-full"
                style={{ background: "var(--surface-control)" }}
              />
              <div class="flex items-center justify-between">
                <div
                  class="h-3 w-52 rounded"
                  style={{ background: "var(--surface-control)" }}
                />
                <div
                  class="h-3 w-20 rounded"
                  style={{ background: "var(--surface-control)" }}
                />
              </div>
            </div>

            <div class="macos-card p-4 space-y-3">
              <div class="flex items-center justify-between">
                <div
                  class="h-4 w-32 rounded-md"
                  style={{ background: "var(--surface-control)" }}
                />
                <div
                  class="h-6 w-16 rounded-lg"
                  style={{ background: "var(--surface-control)" }}
                />
              </div>
              <div
                class="grid gap-2"
                style={{ "grid-template-columns": "repeat(auto-fill, minmax(228px, 1fr))" }}
              >
                <For each={[0, 1, 2, 3, 4, 5]}>
                  {() => (
                    <div
                      class="h-[66px] rounded-[10px]"
                      style={{ background: "var(--surface-elevated)" }}
                    />
                  )}
                </For>
              </div>
            </div>
          </div>
        </Show>

        {/* Subscription Overview Strip */}
        <Show when={primarySubscriptionIds().length > 0}>
          <section class="space-y-2">
            <div class="flex flex-wrap items-center justify-between gap-2 px-1">
              <span
                class="text-[11px] font-semibold uppercase tracking-wider"
                style={{ color: "var(--label-tertiary)" }}
              >
                {t("proxies.sub.section")}
              </span>
              <div class="flex items-center gap-2.5">
                <Show
                  when={hasClashVergeProfileSub() && proxiesSnapshot()?.clientAppDetected}
                >
                  {(client) => (
                    <button
                      type="button"
                      onClick={() => void handleOpenClashClient(client())}
                      class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[11px] font-medium cursor-pointer transition-colors"
                      style={{
                        background: "var(--accent-soft)",
                        color: "var(--accent)",
                      }}
                    >
                      <ExternalLinkIcon class="w-3 h-3" />
                      <span>
                        {t("proxies.sub.openInClient").replace("{client}", client())}
                      </span>
                    </button>
                  )}
                </Show>
                <Show when={extraSubscriptionIds().length > 0}>
                  <button
                    type="button"
                    onClick={() => setShowAllSubs(!showAllSubs())}
                    class="inline-flex items-center gap-1 text-[11px] font-medium cursor-pointer"
                    style={{ color: "var(--label-secondary)" }}
                  >
                    <span>
                      {t("proxies.sub.otherSubs")} ({extraSubscriptionIds().length})
                    </span>
                    <ChevronRightIcon
                      class={`w-3 h-3 transition-transform duration-150 ${
                        showAllSubs() ? "rotate-90" : ""
                      }`}
                    />
                  </button>
                </Show>
              </div>
            </div>

            <div
              class={`grid gap-3 ${
                primarySubscriptionIds().length > 1 ? "grid-cols-1 lg:grid-cols-2" : "grid-cols-1"
              }`}
            >
              <For each={primarySubscriptionIds()}>{(subId) => renderSubscriptionCard(subId)}</For>
            </div>

            <Show when={showAllSubs() && extraSubscriptionIds().length > 0}>
              <div class="grid grid-cols-1 lg:grid-cols-2 gap-3 pt-1">
                <For each={extraSubscriptionIds()}>{(subId) => renderSubscriptionCard(subId)}</For>
              </div>
            </Show>
          </section>
        </Show>

        {/* Recent Switches Compact Strip */}
        <Show when={recentSwitchesList().length > 0}>
          <section class="macos-card px-3.5 py-2.5 flex flex-wrap items-center gap-2 text-xs">
            <div
              class="inline-flex items-center gap-1.5 text-[10.5px] font-semibold uppercase tracking-wider shrink-0"
              style={{ color: "var(--label-tertiary)" }}
            >
              <ClockIcon class="w-3 h-3" />
              <span>{t("proxies.recent.section")}</span>
            </div>
            <div class="flex flex-wrap gap-1.5 min-w-0">
              <For each={recentSwitchesList().slice(0, 6)}>
                {(rec) => {
                  const snap = () => proxiesSnapshot();
                  const grp = () => snap()?.groups.find((g) => g.name === rec.group);
                  const isActive = () => grp()?.now === rec.node;
                  const isSel = () => (grp()?.nodeType ?? "").toLowerCase() === "selector";
                  const rel = () => formatRelativeUpdated(rec.switchedAt);
                  return (
                    <button
                      type="button"
                      onClick={() => {
                        if (isSel() && !isActive()) {
                          void handleSelectProxyNode(rec.group, rec.node);
                        } else {
                          locateActiveNode(rec.group, rec.node);
                        }
                      }}
                      title={`${maskProxyGroup(rec.group)} → ${maskProxyNode(rec.node)}`}
                      class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-lg text-[11px] cursor-pointer transition-colors border"
                      style={{
                        background: isActive()
                          ? "var(--accent-soft)"
                          : "var(--surface-control)",
                        "border-color": isActive()
                          ? "var(--accent-border)"
                          : "transparent",
                        color: isActive() ? "var(--accent)" : "var(--label-primary)",
                      }}
                    >
                      <span
                        class="text-[10px] truncate max-w-[90px]"
                        style={{ color: "var(--label-tertiary)" }}
                      >
                        {maskProxyGroup(rec.group)}
                      </span>
                      <span class="truncate max-w-[140px] font-medium">
                        {maskProxyNode(rec.node)}
                      </span>
                      <Show when={rel()}>
                        {(r) => (
                          <span
                            class="text-[10px] shrink-0"
                            style={{ color: "var(--label-tertiary)" }}
                          >
                            {r()}
                          </span>
                        )}
                      </Show>
                    </button>
                  );
                }}
              </For>
            </div>
          </section>
        </Show>

        {/* Filter, Sort & Group Controls Bar */}
        <Show when={(proxiesSnapshot()?.groups.length ?? 0) > 0}>
          <div class="flex flex-wrap items-center justify-between gap-2.5">
            {/* Search Box */}
            <div class="relative w-52 sm:w-64">
              <SearchIcon class="w-3.5 h-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
              <TrafficSearchInput
                value={proxySearch()}
                onInput={setProxySearch}
                placeholder={t("proxies.searchPlaceholder")}
                class="macos-input w-full pl-7 pr-6 py-1.5 text-xs"
              />
              <Show when={proxySearch().length > 0}>
                <button
                  type="button"
                  onClick={() => setProxySearch("")}
                  class="absolute right-1.5 top-1/2 -translate-y-1/2 p-0.5 opacity-60 hover:opacity-100 cursor-pointer"
                >
                  <CloseIcon class="w-2.5 h-2.5" />
                </button>
              </Show>
            </div>

            {/* Right controls: Sort + Hide Timeout + Expand/Collapse */}
            <div class="flex items-center gap-2 flex-wrap">
              <div class="macos-segmented">
                <For each={SORT_OPTIONS}>
                  {(opt) => (
                    <button
                      type="button"
                      data-active={sortMode() === opt.id}
                      onClick={() => void updateAppSettingsPatch({ proxySortMode: opt.id })}
                      class="macos-segmented-btn"
                    >
                      {t(opt.labelKey)}
                    </button>
                  )}
                </For>
              </div>

              <button
                type="button"
                onClick={() => setFavoritesOnly(!favoritesOnly())}
                class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11.5px] font-medium border transition-colors cursor-pointer"
                style={{
                  background: favoritesOnly()
                    ? "var(--accent-soft)"
                    : "var(--surface-control)",
                  "border-color": favoritesOnly()
                    ? "var(--accent-border)"
                    : "var(--separator)",
                  color: favoritesOnly() ? "var(--accent)" : "var(--label-secondary)",
                }}
              >
                <StarIcon class="w-3 h-3" filled={favoritesOnly()} />
                <span>{t("proxies.favorites.only")}</span>
              </button>

              <button
                type="button"
                onClick={() =>
                  void updateAppSettingsPatch((prev) => ({
                    hideUnavailableNodes: !prev.hideUnavailableNodes,
                  }))
                }
                class="px-2.5 py-1 rounded-lg text-[11.5px] font-medium border transition-colors cursor-pointer"
                style={{
                  background: hideUnavailable()
                    ? "var(--accent-soft)"
                    : "var(--surface-control)",
                  "border-color": hideUnavailable()
                    ? "var(--accent-border)"
                    : "var(--separator)",
                  color: hideUnavailable() ? "var(--accent)" : "var(--label-secondary)",
                }}
              >
                {t("proxies.hideUnavailable")}
              </button>

              <Show when={visibleGroupNames().length > 0 && (proxiesSnapshot()?.groups.length ?? 0) > 1}>
                <button
                  type="button"
                  onClick={() => setAllGroupsExpanded(!allExpanded(), visibleGroupNames())}
                  class="px-2.5 py-1 rounded-lg text-[11.5px] font-medium transition-colors cursor-pointer"
                  style={{
                    background: "var(--surface-control)",
                    color: "var(--label-secondary)",
                  }}
                >
                  {allExpanded() ? t("proxies.collapseAll") : t("proxies.expandAll")}
                </button>
              </Show>
            </div>
          </div>
        </Show>

        {/* Policy Groups List (keyed by stable groupName string for zero DOM remounts) */}
        <Show
          when={visibleGroupNames().length > 0}
          fallback={
            <Show when={!loadingProxies() && !proxiesError()}>
              <div
                class="macos-card py-12 text-center text-xs"
                style={{ color: "var(--label-tertiary)" }}
              >
                {proxySearch().trim().length > 0 || hideUnavailable() || favoritesOnly()
                  ? t("proxies.emptyFiltered")
                  : t("proxies.emptyGroups")}
              </div>
            </Show>
          }
        >
          <div class="space-y-3 pb-2">
            <For each={visibleGroupNames()}>
              {(groupName) => {
                const entry = () => visibleGroupData().byName[groupName];
                const group = () => entry()?.group;
                const members = createMemo<string[]>((prev) => {
                  const next = entry()?.members ?? [];
                  return sameStringArray(prev, next) ? prev! : next;
                });
                const isSelectable = () =>
                  (group()?.nodeType ?? "").toLowerCase() === "selector";
                const expanded = () => {
                  const e = entry();
                  const snap = proxiesSnapshot();
                  if (!e || !snap) return false;
                  return isGroupExpanded(groupName, e.originalIndex, snap.mode);
                };
                const isTestingGroup = () => Boolean(testingGroups()[groupName]);
                const nowName = () => group()?.now;
                const nowDelay = () => {
                  const now = nowName();
                  const snap = proxiesSnapshot();
                  return now && snap ? resolveNodeDelay(now, snap.nodes) : undefined;
                };

                return (
                  <Show when={group()}>
                    {(g) => (
                      <section class="macos-card overflow-hidden">
                        {/* Policy Group Header */}
                        <div
                          role="button"
                          tabIndex={0}
                          onClick={() => toggleGroupCollapsed(groupName, expanded())}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault();
                              toggleGroupCollapsed(groupName, expanded());
                            }
                          }}
                          class="w-full px-4 py-3 flex items-center justify-between gap-3 cursor-pointer select-none hover:bg-black/[0.02] dark:hover:bg-white/[0.02] transition-colors"
                        >
                          <div class="flex items-center gap-2 min-w-0">
                            <ChevronRightIcon
                              class={`w-3.5 h-3.5 shrink-0 transition-transform duration-150 opacity-65 ${
                                expanded() ? "rotate-90" : ""
                              }`}
                            />
                            <span class="text-[13.5px] font-semibold truncate">
                              {maskProxyGroup(groupName)}
                            </span>
                            <span
                              class="px-1.5 py-0.2 rounded text-[10px] font-medium shrink-0"
                              style={{
                                background: isSelectable()
                                  ? "var(--accent-soft)"
                                  : "var(--surface-control)",
                                color: isSelectable()
                                  ? "var(--accent)"
                                  : "var(--label-secondary)",
                              }}
                            >
                              {g().nodeType}
                            </span>
                            <span
                              class="text-[11px] tabular-nums shrink-0"
                              style={{ color: "var(--label-tertiary)" }}
                            >
                              {members().length === (entry()?.totalCount ?? 0)
                                ? entry()?.totalCount ?? 0
                                : `${members().length}/${entry()?.totalCount ?? 0}`}
                            </span>
                          </div>

                          <div class="flex items-center gap-2.5 shrink-0">
                            <Show when={nowName()}>
                              {(activeName) => (
                                <button
                                  type="button"
                                  title={`${maskProxyNode(activeName())} · ${t("proxies.locateActive")}`}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    locateActiveNode(groupName, activeName());
                                  }}
                                  class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11.5px] max-w-[180px] sm:max-w-[260px] cursor-pointer hover:ring-1 transition-shadow"
                                  style={{
                                    background: "var(--surface-elevated)",
                                    "--tw-ring-color": "var(--accent-border)",
                                  }}
                                >
                                  <span
                                    class="truncate font-medium"
                                    style={{ color: "var(--label-primary)" }}
                                  >
                                    {maskProxyNode(activeName())}
                                  </span>
                                  <Show when={nowDelay()}>
                                    {(d) => (
                                      <span
                                        class="text-[11px] font-medium tabular-nums shrink-0"
                                        style={{ color: delayColor(d()) }}
                                      >
                                        {d()} ms
                                      </span>
                                    )}
                                  </Show>
                                </button>
                              )}
                            </Show>

                            <button
                              type="button"
                              disabled={isTestingGroup()}
                              onClick={(e) => {
                                e.stopPropagation();
                                void handleTestGroupDelay(groupName);
                              }}
                              class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer disabled:opacity-55 transition-colors"
                              style={{
                                background: "var(--surface-control)",
                                color: "var(--label-primary)",
                              }}
                            >
                              <Show
                                when={isTestingGroup()}
                                fallback={<BoltIcon class="w-3 h-3" />}
                              >
                                <RefreshIcon class="w-3 h-3 animate-spin" />
                              </Show>
                              <span>
                                {isTestingGroup()
                                  ? t("proxies.testing")
                                  : t("proxies.testGroup")}
                              </span>
                            </button>
                          </div>
                        </div>

                        {/* Expanded Responsive Node Grid */}
                        <Show when={expanded()}>
                          <div
                            class="px-3.5 pb-3.5 pt-2.5 border-t"
                            style={{ "border-color": "var(--separator)" }}
                          >
                            <Show
                              when={members().length > 0}
                              fallback={
                                <div
                                  class="py-5 text-center text-xs"
                                  style={{ color: "var(--label-tertiary)" }}
                                >
                                  {t("proxies.emptyFiltered")}
                                </div>
                              }
                            >
                              <div
                                class="grid gap-2"
                                style={{
                                  "grid-template-columns":
                                    "repeat(auto-fill, minmax(228px, 1fr))",
                                }}
                              >
                                <For each={members()}>
                                  {(memberName) => {
                                    const nodesMap = () => proxiesSnapshot()?.nodes ?? {};
                                    const nodeInfo = () => nodesMap()[memberName];
                                    const nested = () =>
                                      isNestedGroup(memberName, nodesMap());
                                    const resolvedLeaf = () =>
                                      nested()
                                        ? resolveFinalNodeName(memberName, nodesMap())
                                        : undefined;
                                    const delayTestTarget = () =>
                                      nested()
                                        ? resolvedLeaf() ?? memberName
                                        : memberName;
                                    const isSelected = () => nowName() === memberName;
                                    const isTesting = () =>
                                      Boolean(testingNodes()[delayTestTarget()]);
                                    const isTimedOut = () =>
                                      Boolean(timedOutNodes()[delayTestTarget()]);
                                    const delay = () =>
                                      resolveNodeDelay(memberName, nodesMap());
                                    const canSelect = () =>
                                      isSelectable() && !switchingGroups()[groupName];
                                    const refKey = cardMapKey(groupName, memberName);
                                    const isLocated = () => locatedCardKey() === refKey;
                                    const isFav = () => favoriteNodesSet().has(memberName);
                                    const canFavorite = () => !isBuiltinNode(memberName);
                                    const memberDisplay = () =>
                                      nested()
                                        ? maskProxyGroup(memberName)
                                        : maskProxyNode(memberName);
                                    const leafDisplay = () =>
                                      resolvedLeaf() ? maskProxyNode(resolvedLeaf()!) : undefined;

                                    return (
                                      <div
                                        ref={(el) => {
                                          cardRefs.set(refKey, el);
                                          onCleanup(() => {
                                            if (cardRefs.get(refKey) === el) {
                                              cardRefs.delete(refKey);
                                            }
                                          });
                                        }}
                                        role={isSelectable() ? "button" : undefined}
                                        tabIndex={isSelectable() ? 0 : undefined}
                                        title={
                                          isSelectable()
                                            ? leafDisplay()
                                              ? `${memberDisplay()} → ${leafDisplay()}`
                                              : memberDisplay()
                                            : `${memberDisplay()} · ${t("proxies.readonlyGroup")}`
                                        }
                                        onClick={() => {
                                          if (canSelect()) {
                                            void handleSelectProxyNode(
                                              groupName,
                                              memberName
                                            );
                                          }
                                        }}
                                        onKeyDown={(e) => {
                                          if (e.target !== e.currentTarget) return;
                                          if (
                                            canSelect() &&
                                            (e.key === "Enter" || e.key === " ")
                                          ) {
                                            e.preventDefault();
                                            void handleSelectProxyNode(
                                              groupName,
                                              memberName
                                            );
                                          }
                                        }}
                                        class={`group/card relative overflow-hidden rounded-[10px] px-3 py-2.5 flex flex-col justify-between gap-2 transition-[background-color,border-color,box-shadow] border ${
                                          isSelectable()
                                            ? "cursor-pointer"
                                            : "cursor-default"
                                        }`}
                                        style={{
                                          background: isSelected()
                                            ? "var(--accent-soft)"
                                            : "var(--surface-elevated)",
                                          "border-color": isSelected()
                                            ? "var(--accent-border)"
                                            : "var(--separator)",
                                          "box-shadow": isLocated()
                                            ? "0 0 0 2px var(--accent)"
                                            : undefined,
                                        }}
                                      >
                                        {/* Left Accent Indicator Bar for Active Selection */}
                                        <Show when={isSelected()}>
                                          <span
                                            class="absolute left-0 top-2 bottom-2 w-[3px] rounded-r-full pointer-events-none"
                                            style={{ background: "var(--accent)" }}
                                          />
                                        </Show>

                                        {/* Row 1: Node Name (up to 2 lines for long airport names) + Favorite + Active Check */}
                                        <div class="flex items-start justify-between gap-1.5 min-w-0">
                                          <span
                                            class="text-[12.5px] font-medium line-clamp-2 break-words leading-snug"
                                            style={{
                                              color: isSelected()
                                                ? "var(--accent)"
                                                : "var(--label-primary)",
                                            }}
                                          >
                                            {memberDisplay()}
                                          </span>
                                          <div class="flex items-center gap-1 shrink-0 mt-0.5">
                                            <Show when={canFavorite()}>
                                              <button
                                                type="button"
                                                title={
                                                  isFav()
                                                    ? t("proxies.favorites.remove")
                                                    : t("proxies.favorites.add")
                                                }
                                                onClick={(e) => {
                                                  e.stopPropagation();
                                                  void handleToggleFavoriteNode(memberName);
                                                }}
                                                class={`p-0.5 rounded transition-opacity cursor-pointer ${
                                                  isFav()
                                                    ? "opacity-100"
                                                    : "opacity-0 group-hover/card:opacity-65 hover:!opacity-100"
                                                }`}
                                                style={{
                                                  color: isFav()
                                                    ? "var(--status-warn)"
                                                    : "var(--label-tertiary)",
                                                }}
                                              >
                                                <StarIcon class="w-3 h-3" filled={isFav()} />
                                              </button>
                                            </Show>
                                            <Show when={isSelected()}>
                                              <span style={{ color: "var(--accent)" }}>
                                                <CheckIcon class="w-3.5 h-3.5" />
                                              </span>
                                            </Show>
                                          </div>
                                        </div>

                                        {/* Row 2: Protocol / Nested Exit Node + Single-Node Delay Test Button */}
                                        <div class="flex items-center justify-between gap-2 text-[10.5px]">
                                          <div class="flex items-center gap-1 min-w-0">
                                            <span
                                              class="shrink-0"
                                              style={{ color: "var(--label-tertiary)" }}
                                            >
                                              {nodeInfo()?.nodeType || "Proxy"}
                                            </span>
                                            <Show
                                              when={nested() && leafDisplay()}
                                              fallback={
                                                <Show when={!nested() && nodeInfo()?.udp}>
                                                  <span
                                                    class="px-1 py-0.1 rounded text-[9.5px] font-medium shrink-0"
                                                    style={{
                                                      background: "var(--surface-control)",
                                                      color: "var(--label-tertiary)",
                                                    }}
                                                  >
                                                    UDP
                                                  </span>
                                                </Show>
                                              }
                                            >
                                              {(leaf) => (
                                                <span
                                                  class="truncate"
                                                  style={{ color: "var(--label-secondary)" }}
                                                  title={leaf()}
                                                >
                                                  · {leaf()}
                                                </span>
                                              )}
                                            </Show>
                                          </div>

                                          <Show
                                            when={!isBuiltinNode(delayTestTarget())}
                                            fallback={
                                              <span
                                                class="text-[10.5px] tabular-nums"
                                                style={{ color: "var(--label-tertiary)" }}
                                              >
                                                --
                                              </span>
                                            }
                                          >
                                            <button
                                              type="button"
                                              disabled={isTesting()}
                                              title={t("proxies.testSingleHint")}
                                              onClick={(e) => {
                                                e.stopPropagation();
                                                void handleTestSingleNode(delayTestTarget());
                                              }}
                                              class="min-w-[54px] text-right px-1.5 py-0.5 -mr-1.5 rounded-md font-medium tabular-nums cursor-pointer hover:bg-black/[0.05] dark:hover:bg-white/[0.07] transition-colors inline-flex items-center justify-end shrink-0"
                                              style={{ color: delayColor(delay()) }}
                                            >
                                              <Show
                                                when={!isTesting()}
                                                fallback={
                                                  <RefreshIcon class="w-3 h-3 animate-spin opacity-70" />
                                                }
                                              >
                                                {delay()
                                                  ? `${delay()} ms`
                                                  : isTimedOut()
                                                  ? t("proxies.timeout")
                                                  : t("proxies.untested")}
                                              </Show>
                                            </button>
                                          </Show>
                                        </div>
                                      </div>
                                    );
                                  }}
                                </For>
                              </div>
                            </Show>
                          </div>
                        </Show>
                      </section>
                    )}
                  </Show>
                );
              }}
            </For>
          </div>
        </Show>
      </div>
    </div>
  );
}
