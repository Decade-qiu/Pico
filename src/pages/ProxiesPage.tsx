import { coreStatus, canControlCore } from "../stores/appStore";
import { batch, createEffect, createMemo, createSignal, For, onCleanup, onMount, Show, untrack } from "solid-js";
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
  nodeDelays,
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
import {
  filterAndSortGroupMembers,
  GROUP_PAGE_SIZE,
  groupMatchesFilter,
  isBuiltinNode,
  isNestedGroup,
  normalizeRoutingMode,
  pageLimitForIndex,
  resolveFinalNodeName,
  resolveNodeDelay as resolveNodeDelayWith,
} from "../utils/proxies";

const SORT_OPTIONS: { id: ProxySortMode; labelKey: I18nKey }[] = [
  { id: "default", labelKey: "proxies.sort.default" },
  { id: "delay_asc", labelKey: "proxies.sort.delay" },
  { id: "name_asc", labelKey: "proxies.sort.name" },
];

interface GroupIndexEntry {
  group: ProxyNodeDto;
  originalIndex: number;
}

interface LocateRequest {
  group: string;
  node: string;
  seq: number;
}

function sameStringArray(a: string[] | undefined, b: string[]): boolean {
  if (!a || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

function readNodeDelay(name: string): number | undefined {
  return nodeDelays[name];
}

function readNodeTimedOut(name: string): boolean {
  return Boolean(timedOutNodes[name]);
}

function resolveNodeDelay(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  depth = 0
): number | undefined {
  return resolveNodeDelayWith(name, nodes, readNodeDelay, depth);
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

interface ProxyGroupSectionProps {
  groupName: string;
  entry: () => GroupIndexEntry | undefined;
  nodes: () => Record<string, ProxyNodeDto>;
  mode: () => string;
  needle: () => string;
  sortMode: () => ProxySortMode;
  hideUnavailable: () => boolean;
  favoritesOnly: () => boolean;
  favoriteNodesSet: () => ReadonlySet<string>;
  locatedCardKey: () => string | null;
  locateRequest: () => LocateRequest | null;
  onLocateActive: (groupName: string, activeNodeName: string) => void;
  onClearLocateRequest: (seq: number) => void;
  onHighlightCard: (key: string) => void;
}

function ProxyGroupSection(props: ProxyGroupSectionProps) {
  const cardRefs = new Map<string, HTMLElement>();
  const [visibleLimit, setVisibleLimit] = createSignal(GROUP_PAGE_SIZE);
  let lastHandledLocateSeq = 0;
  let locateRaf1 = 0;
  let locateRaf2 = 0;

  const cancelLocateFrames = () => {
    if (locateRaf1) {
      cancelAnimationFrame(locateRaf1);
      locateRaf1 = 0;
    }
    if (locateRaf2) {
      cancelAnimationFrame(locateRaf2);
      locateRaf2 = 0;
    }
  };

  onCleanup(() => {
    cancelLocateFrames();
    cardRefs.clear();
  });

  const group = () => props.entry()?.group;
  const isSelectable = () => (group()?.nodeType ?? "").toLowerCase() === "selector";
  const expanded = createMemo(() => {
    const e = props.entry();
    if (!e) return false;
    return isGroupExpanded(props.groupName, e.originalIndex, props.mode());
  });

  // Per-group filtering and sorting: collapsed unfiltered groups skip sorting,
  // and delay updates only invalidate groups whose sort/filter reads those nodes.
  const members = createMemo<string[]>((prev) => {
    const g = group();
    if (!g) return prev && prev.length === 0 ? prev : [];
    const needle = props.needle();
    const onlyFavs = props.favoritesOnly();
    const hideBad = props.hideUnavailable();
    if (!expanded() && needle.length === 0 && !onlyFavs && !hideBad) {
      return sameStringArray(prev, g.all) ? prev! : g.all;
    }
    const next = filterAndSortGroupMembers({
      group: g,
      nodes: props.nodes(),
      needle,
      hideUnavailable: hideBad,
      favoritesOnly: onlyFavs,
      favoriteNodesSet: props.favoriteNodesSet(),
      sortMode: props.sortMode(),
      getDelay: readNodeDelay,
      isTimedOut: readNodeTimedOut,
    });
    return sameStringArray(prev, next) ? prev! : next;
  });

  // Reset pagination when collapsed or when filter criteria change.
  createEffect(() => {
    if (!expanded()) {
      setVisibleLimit(GROUP_PAGE_SIZE);
    }
  });
  createEffect(() => {
    props.needle();
    props.favoritesOnly();
    props.hideUnavailable();
    setVisibleLimit(GROUP_PAGE_SIZE);
  });

  // Auto-expand pagination and scroll once per explicit locate request.
  createEffect(() => {
    const req = props.locateRequest();
    if (!req || req.group !== props.groupName || req.seq === lastHandledLocateSeq) return;
    lastHandledLocateSeq = req.seq;
    const currentMembers = untrack(members);
    const currentLimit = untrack(visibleLimit);
    const idx = currentMembers.indexOf(req.node);
    if (idx >= 0) {
      const needed = pageLimitForIndex(idx, currentLimit, GROUP_PAGE_SIZE);
      if (needed > currentLimit) {
        setVisibleLimit(needed);
      }
    }
    props.onClearLocateRequest(req.seq);
    const key = cardMapKey(props.groupName, req.node);
    cancelLocateFrames();
    locateRaf1 = requestAnimationFrame(() => {
      locateRaf1 = 0;
      locateRaf2 = requestAnimationFrame(() => {
        locateRaf2 = 0;
        const el = cardRefs.get(key);
        if (el) {
          el.scrollIntoView({ behavior: "smooth", block: "center" });
          props.onHighlightCard(key);
        }
      });
    });
  });

  const renderedMembers = createMemo<string[]>((prev) => {
    const next = members().slice(0, visibleLimit());
    return sameStringArray(prev, next) ? prev! : next;
  });
  const remainingCount = () => Math.max(0, members().length - renderedMembers().length);
  const nextBatchSize = () => Math.min(GROUP_PAGE_SIZE, remainingCount());

  const isTestingGroup = () => Boolean(testingGroups[props.groupName]);
  const nowName = () => group()?.now;
  const nowDelay = () => {
    const now = nowName();
    return now ? resolveNodeDelay(now, props.nodes()) : undefined;
  };
  const totalCount = () => group()?.all.length ?? 0;

  return (
    <Show when={group()}>
      {(g) => (
        <section class="macos-card overflow-hidden">
          {/* Policy Group Header */}
          <div
            role="button"
            tabIndex={0}
            onClick={() => toggleGroupCollapsed(props.groupName, expanded())}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                toggleGroupCollapsed(props.groupName, expanded());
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
                {maskProxyGroup(props.groupName)}
              </span>
              <span
                class="px-1.5 py-0.2 rounded text-[10px] font-medium shrink-0"
                style={{
                  background: isSelectable()
                    ? "var(--accent-soft)"
                    : "var(--surface-control)",
                  color: isSelectable() ? "var(--accent)" : "var(--label-secondary)",
                }}
              >
                {g().nodeType}
              </span>
              <span
                class="text-[11px] tabular-nums shrink-0"
                style={{ color: "var(--label-tertiary)" }}
              >
                {members().length === totalCount()
                  ? totalCount()
                  : `${members().length}/${totalCount()}`}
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
                      props.onLocateActive(props.groupName, activeName());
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
                  void handleTestGroupDelay(props.groupName);
                }}
                class="inline-flex items-center gap-1 px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer disabled:opacity-55 transition-colors"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-primary)",
                }}
              >
                <Show when={isTestingGroup()} fallback={<BoltIcon class="w-3 h-3" />}>
                  <RefreshIcon class="w-3 h-3 animate-spin" />
                </Show>
                <span>
                  {isTestingGroup() ? t("proxies.testing") : t("proxies.testGroup")}
                </span>
              </button>
            </div>
          </div>

          {/* Expanded Responsive Node Grid (paginated for large groups) */}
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
                    "grid-template-columns": "repeat(auto-fill, minmax(228px, 1fr))",
                  }}
                >
                  <For each={renderedMembers()}>
                    {(memberName) => {
                      const nodesMap = props.nodes;
                      const nodeInfo = () => nodesMap()[memberName];
                      const nested = () => isNestedGroup(memberName, nodesMap());
                      const resolvedLeaf = () =>
                        nested()
                          ? resolveFinalNodeName(memberName, nodesMap())
                          : undefined;
                      const delayTestTarget = () =>
                        nested() ? resolvedLeaf() ?? memberName : memberName;
                      const isSelected = () => nowName() === memberName;
                      const isTesting = () => Boolean(testingNodes[delayTestTarget()]);
                      const isTimedOut = () => Boolean(timedOutNodes[delayTestTarget()]);
                      const delay = () => resolveNodeDelay(memberName, nodesMap());
                      const canSelect = () =>
                        isSelectable() && !switchingGroups[props.groupName];
                      const refKey = cardMapKey(props.groupName, memberName);
                      const isLocated = () => props.locatedCardKey() === refKey;
                      const isFav = () => props.favoriteNodesSet().has(memberName);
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
                              void handleSelectProxyNode(props.groupName, memberName);
                            }
                          }}
                          onKeyDown={(e) => {
                            if (e.target !== e.currentTarget) return;
                            if (canSelect() && (e.key === "Enter" || e.key === " ")) {
                              e.preventDefault();
                              void handleSelectProxyNode(props.groupName, memberName);
                            }
                          }}
                          class={`group/card relative overflow-hidden rounded-[10px] px-3 py-2.5 flex flex-col justify-between gap-2 transition-[background-color,border-color,box-shadow] border ${
                            isSelectable() ? "cursor-pointer" : "cursor-default"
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

                <Show when={remainingCount() > 0}>
                  <div class="mt-2.5 pt-2 border-t flex items-center justify-between gap-2 text-[11.5px] tabular-nums"
                    style={{ "border-color": "var(--separator-subtle)" }}
                  >
                    <span style={{ color: "var(--label-tertiary)" }}>
                      {renderedMembers().length} / {members().length}
                    </span>
                    <div class="flex items-center gap-2">
                      <button
                        type="button"
                        onClick={() => setVisibleLimit((n) => n + GROUP_PAGE_SIZE)}
                        class="px-2.5 py-1 rounded-lg font-medium cursor-pointer transition-colors"
                        style={{
                          background: "var(--accent-soft)",
                          color: "var(--accent)",
                        }}
                      >
                        {t("rank.showMore").replace("{n}", String(nextBatchSize()))}
                      </button>
                      <button
                        type="button"
                        onClick={() => setVisibleLimit(members().length)}
                        class="px-2.5 py-1 rounded-lg font-medium cursor-pointer transition-colors"
                        style={{
                          background: "var(--surface-control)",
                          color: "var(--label-secondary)",
                        }}
                      >
                        {t("proxies.showAll")}
                      </button>
                    </div>
                  </div>
                </Show>
              </Show>
            </div>
          </Show>
        </section>
      )}
    </Show>
  );
}

export function ProxiesPage() {
  const [showSkeleton, setShowSkeleton] = createSignal(false);
  const [locatedCardKey, setLocatedCardKey] = createSignal<string | null>(null);
  const [locateRequest, setLocateRequest] = createSignal<LocateRequest | null>(null);
  let locateTimer: number | undefined;
  let locateSeq = 0;

  onMount(() => {
    if (coreStatus()?.source !== "unconfigured") void loadProxiesSnapshot();
    // A switch check outlives a released WebView by up to two minutes.
    void handleInspectSwitchConnections();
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

  // Reload policy groups when routing mode transitions (e.g. showing/hiding GLOBAL).
  const liveRoutingMode = createMemo(() => normalizeRoutingMode(latestTick().backendMode));
  const isBackendConnected = createMemo(canControlCore);
  createEffect(() => {
    const liveMode = liveRoutingMode();
    const connected = isBackendConnected();
    const visible = windowVisible();
    const onProxies = activePage() === "proxies";
    const snap = untrack(proxiesSnapshot);
    if (onProxies && visible && connected && snap && snap.mode !== liveMode) {
      void loadProxiesSnapshot(true);
    }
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
  });

  const highlightCard = (key: string) => {
    setLocatedCardKey(key);
    if (locateTimer) window.clearTimeout(locateTimer);
    locateTimer = window.setTimeout(() => setLocatedCardKey(null), 1200);
  };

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

  const searchNeedle = createMemo(() => proxySearch().trim().toLowerCase());
  const snapshotNodes = createMemo(() => proxiesSnapshot()?.nodes ?? {});
  const snapshotMode = () => proxiesSnapshot()?.mode ?? "rule";

  const groupIndexByName = createMemo<Record<string, GroupIndexEntry>>(() => {
    const snap = proxiesSnapshot();
    const map: Record<string, GroupIndexEntry> = {};
    if (!snap) return map;
    snap.groups.forEach((group, originalIndex) => {
      map[group.name] = { group, originalIndex };
    });
    return map;
  });

  // Only inspect members when an active search/favorite filter can hide whole groups.
  // Unfiltered views and delay updates never scan or re-sort all policy groups.
  const visibleGroupNames = createMemo<string[]>((prev) => {
    const snap = proxiesSnapshot();
    if (!snap) return prev && prev.length === 0 ? prev : [];
    const needle = searchNeedle();
    const onlyFavs = favoritesOnly();
    let next: string[];
    if (needle.length === 0 && !onlyFavs) {
      next = snap.groups.map((g) => g.name);
    } else {
      const hideBad = hideUnavailable();
      const favSet = favoriteNodesSet();
      next = snap.groups
        .filter((group) =>
          groupMatchesFilter({
            group,
            nodes: snap.nodes,
            needle,
            hideUnavailable: hideBad,
            favoritesOnly: onlyFavs,
            favoriteNodesSet: favSet,
            getDelay: readNodeDelay,
            isTimedOut: readNodeTimedOut,
          })
        )
        .map((g) => g.name);
    }
    return sameStringArray(prev, next) ? prev! : next;
  });

  const locateActiveNode = (groupName: string, activeNodeName: string) => {
    const needle = searchNeedle();
    const entry = groupIndexByName()[groupName];
    const clearSearch = Boolean(
      needle.length > 0 &&
        entry &&
        !filterAndSortGroupMembers({
          group: entry.group,
          nodes: snapshotNodes(),
          needle,
          hideUnavailable: hideUnavailable(),
          favoritesOnly: favoritesOnly(),
          favoriteNodesSet: favoriteNodesSet(),
          sortMode: sortMode(),
          getDelay: readNodeDelay,
          isTimedOut: readNodeTimedOut,
        }).includes(activeNodeName)
    );
    batch(() => {
      if (clearSearch) setProxySearch("");
      setGroupExpanded(groupName, true);
      setLocateRequest({ group: groupName, node: activeNodeName, seq: ++locateSeq });
    });
  };

  const clearLocateRequest = (seq: number) => {
    setLocateRequest((cur) => (cur?.seq === seq ? null : cur));
  };

  const allExpanded = createMemo(() => {
    const snap = proxiesSnapshot();
    const names = visibleGroupNames();
    const byName = groupIndexByName();
    if (!snap || names.length === 0) return false;
    return names.every((name) => {
      const e = byName[name];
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
        <Show when={coreStatus() && coreStatus()?.source !== "external"}>
          <div class="macos-card flex items-center justify-between gap-3 p-3 text-xs">
            <div class="tabular-nums">
              <strong>{t("core.title")} · {coreStatus()?.version}</strong>
              <span class="ml-3" style={{color:"var(--label-secondary)"}}>
                {coreStatus()?.port ? (privacyMode() ? t("core.active") : `127.0.0.1:${coreStatus()?.port}`) : t("core.inactive")}
              </span>
            </div>
            <button type="button" class="font-medium cursor-pointer" style={{color:"var(--accent)"}} onClick={() => openSettings("connection")}>
              {coreStatus()?.port ? t("proxies.openSettings") : t("core.import")}
            </button>
          </div>
        </Show>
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
              {(groupName) => (
                <ProxyGroupSection
                  groupName={groupName}
                  entry={() => groupIndexByName()[groupName]}
                  nodes={snapshotNodes}
                  mode={snapshotMode}
                  needle={searchNeedle}
                  sortMode={sortMode}
                  hideUnavailable={hideUnavailable}
                  favoritesOnly={favoritesOnly}
                  favoriteNodesSet={favoriteNodesSet}
                  locatedCardKey={locatedCardKey}
                  locateRequest={locateRequest}
                  onLocateActive={locateActiveNode}
                  onClearLocateRequest={clearLocateRequest}
                  onHighlightCard={highlightCard}
                />
              )}
            </For>
          </div>
        </Show>
      </div>
    </div>
  );
}
