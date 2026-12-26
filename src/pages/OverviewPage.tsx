import {
  createEffect,
  createMemo,
  createResource,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
} from "solid-js";
import { TimeSeriesChart } from "../components/charts/TimeSeriesChart";
import { AppIcon } from "../components/common/AppIcon";
import {
  ArrowRightIcon,
  BanIcon,
  ChevronRightIcon,
  CloseIcon,
  CopyIcon,
  FilterIcon,
  RefreshIcon,
  SearchIcon,
} from "../components/common/Icons";
import { TimeRangePicker } from "../components/common/TimeRangePicker";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { t, type I18nKey } from "../i18n";
import { getAppProcesses, getDomainChildren, getOverviewSnapshot } from "../ipc/commands";
import type { RankItem, TrafficScope } from "../ipc/types";
import {
  appSettings,
  inspectInConnections,
  latestTick,
  windowVisible,
} from "../stores/appStore";
import {
  activeTrafficFilter,
  addExcludeChip,
  bumpRefresh,
  chartScale,
  chips,
  clearAllChips,
  customRange,
  livePaused,
  preset,
  proxyMode,
  removeChip,
  selectPreset,
  selectZoomRange,
  setChartScale,
  setLivePaused,
  setProxyMode,
  setTrafficScope,
  toggleChip,
  trafficScope,
  type FilterChip,
} from "../stores/filterStore";
import { formatBytes, formatCompactBytes } from "../utils/format";

// Curated macOS harmonious palette for per-entry proportion bars
const ITEM_PALETTE = [
  "#0A84FF", // Blue
  "#30B0C7", // Teal
  "#34C759", // Green
  "#FF9F0A", // Amber
  "#AF52DE", // Purple
  "#FF375F", // Rose
  "#5856D6", // Indigo
  "#32ADE6", // Sky
  "#FF6B35", // Coral
  "#00C7BE", // Mint
];

function barColorFor(index: number): string {
  return ITEM_PALETTE[index % ITEM_PALETTE.length];
}

interface ContextMenuState {
  x: number;
  y: number;
  chip: Omit<FilterChip, "mode">;
  canExclude: boolean;
  copyText: string;
  liveSearch: string;
}

function isMatchRule(item: RankItem): boolean {
  return item.name.trim().toUpperCase() === "MATCH";
}

function formatChipText(chip: FilterChip): string {
  const prefixMap: Record<FilterChip["kind"], I18nKey> = {
    app: "overview.chip.app",
    process: "overview.chip.process",
    domain: "overview.chip.domain",
    exitNode: "overview.chip.exitNode",
    entryGroup: "overview.chip.entryGroup",
    rule: "overview.chip.rule",
  };
  const base = `${t(prefixMap[chip.kind])}: ${chip.label}`;
  return chip.mode === "exclude" ? `${t("filter.excludePrefix")} ${base}` : base;
}

export function OverviewPage() {
  const [isAutoTicking, setIsAutoTicking] = createSignal(false);

  // Per-card quick search (all cards use fixed scrollable containers — no "show all" buttons)
  const [appSearch, setAppSearch] = createSignal("");
  const [domainSearch, setDomainSearch] = createSignal("");
  const [ruleSearch, setRuleSearch] = createSignal("");

  // Decoupled drill-down state (expanded via child-count pill only, independent of cross-filter)
  const [expandedAppId, setExpandedAppId] = createSignal<number | null>(null);
  const [expandedRootDomain, setExpandedRootDomain] = createSignal<string | null>(null);

  // Right-click macOS context menu
  const [ctxMenu, setCtxMenu] = createSignal<ContextMenuState | null>(null);

  onMount(() => {
    const closeMenu = () => setCtxMenu(null);
    window.addEventListener("click", closeMenu);
    window.addEventListener("scroll", closeMenu, true);
    onCleanup(() => {
      window.removeEventListener("click", closeMenu);
      window.removeEventListener("scroll", closeMenu, true);
    });
  });

  const openContextMenu = (
    e: MouseEvent,
    chip: Omit<FilterChip, "mode">,
    canExclude: boolean,
    liveSearch: string
  ) => {
    e.preventDefault();
    e.stopPropagation();
    const x = Math.min(e.clientX, window.innerWidth - 196);
    const y = Math.min(e.clientY, window.innerHeight - 160);
    setCtxMenu({ x, y, chip, canExclude, copyText: chip.label, liveSearch });
  };

  const [snapshot, { refetch }] = createResource(
    () => ({
      filter: activeTrafficFilter(),
      pMode: proxyMode(),
    }),
    ({ filter, pMode }) => getOverviewSnapshot(filter, "root", pMode)
  );

  const [appProcesses] = createResource(
    () => {
      const id = expandedAppId();
      if (id === null) return null;
      return { filter: activeTrafficFilter(), appId: id };
    },
    ({ filter, appId }) => getAppProcesses(filter, appId)
  );

  const [domainChildren] = createResource(
    () => {
      const root = expandedRootDomain();
      if (!root) return null;
      return { filter: activeTrafficFilter(), root };
    },
    ({ filter, root }) => getDomainChildren(filter, root)
  );

  // Silent auto-refresh using single-source Settings cadence (completely paused when window is hidden)
  createEffect(() => {
    if (livePaused() || !windowVisible()) return;
    const prefSec = appSettings().overviewRefreshSec;
    const effectiveSec = preset() === "1m" && !customRange() ? 1 : prefSec;
    if (!effectiveSec || effectiveSec <= 0) return;

    const timer = window.setInterval(() => {
      if (document.hidden || !windowVisible() || snapshot.loading) return;
      setIsAutoTicking(true);
      bumpRefresh();
    }, effectiveSec * 1000);

    onCleanup(() => window.clearInterval(timer));
  });

  createEffect(() => {
    if (!snapshot.loading && isAutoTicking()) {
      setIsAutoTicking(false);
    }
  });

  const data = () => (snapshot.error ? undefined : snapshot.latest);
  const chartCoveredFrom = createMemo(() => {
    const d = data();
    if (d?.bucketSec !== 1 && d?.bucketSec !== 5) return undefined;
    return d.coverage[0]?.startTs ?? null;
  });
  const showUserLoading = () => snapshot.loading && !isAutoTicking();

  // Scope-aware totals
  const proxyDown = () => data()?.proxyDown ?? 0;
  const proxyUp = () => data()?.proxyUp ?? 0;
  const proxyTotal = () => proxyDown() + proxyUp();

  const directDown = () => data()?.directDown ?? 0;
  const directUp = () => data()?.directUp ?? 0;
  const directTotal = () => directDown() + directUp();

  const grandTotal = () => proxyTotal() + directTotal();

  const activeDown = () => {
    const s = trafficScope();
    if (s === "proxy") return proxyDown();
    if (s === "direct") return directDown();
    return proxyDown() + directDown();
  };

  const activeUp = () => {
    const s = trafficScope();
    if (s === "proxy") return proxyUp();
    if (s === "direct") return directUp();
    return proxyUp() + directUp();
  };

  const proxyPct = () => (grandTotal() > 0 ? (proxyTotal() / grandTotal()) * 100 : 0);

  // Detect large empty leading span before first recorded bucket so user can focus active data in 1 click
  const canFocusActive = createMemo(() => {
    const d = data();
    if (!d?.earliestTs || !d.series[0].length) return false;
    const first = d.series[0][0];
    const last = d.series[0][d.series[0].length - 1];
    const span = last - first;
    if (span < 600) return false;
    return (d.earliestTs - first) / span > 0.45 && last - d.earliestTs >= 60;
  });

  const handleFocusActive = () => {
    const d = data();
    if (!d?.earliestTs || !d.series[0].length) return;
    const last = d.series[0][d.series[0].length - 1];
    const pad = Math.max(d.bucketSec, Math.floor((last - d.earliestTs) * 0.04));
    selectZoomRange(Math.max(d.series[0][0], d.earliestTs - pad), last);
  };

  const filteredApps = createMemo(() => {
    const list = data()?.topApps ?? [];
    const q = appSearch().trim().toLowerCase();
    return q ? list.filter((i) => i.name.toLowerCase().includes(q)) : list;
  });

  const filteredDomains = createMemo(() => {
    const list = data()?.topDomains ?? [];
    const q = domainSearch().trim().toLowerCase();
    return q ? list.filter((i) => i.name.toLowerCase().includes(q)) : list;
  });

  const allProxies = createMemo(() => data()?.topProxies ?? []);

  const filteredRules = createMemo(() => {
    const list = data()?.topRules ?? [];
    const q = ruleSearch().trim().toLowerCase();
    return q
      ? list.filter(
          (i) =>
            i.name.toLowerCase().includes(q) ||
            (i.targetGroup ?? "").toLowerCase().includes(q)
        )
      : list;
  });

  const chipState = (kind: FilterChip["kind"], value: string): "include" | "exclude" | null => {
    const found = chips().find((c) => c.kind === kind && c.value === value);
    return found ? found.mode ?? "include" : null;
  };

  const formatTs = (ts: number) => {
    const d = new Date(ts * 1000);
    return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(
      d.getMinutes()
    ).padStart(2, "0")}`;
  };

  const isLiveActive = () =>
    !livePaused() &&
    latestTick().connected &&
    (appSettings().overviewRefreshSec > 0 || (preset() === "1m" && !customRange()));

  const scopeBadgeText = () => {
    const s = trafficScope();
    if (s === "proxy") return t("scope.proxy");
    if (s === "direct") return t("scope.direct");
    return t("scope.all");
  };

  return (
    <div class="h-full flex flex-col overflow-hidden">
      {/* Pinned 52px Unified macOS Toolbar */}
      <UnifiedToolbar
        title={t("overview.title")}
        leftExtra={
          <button
            type="button"
            onClick={() => setLivePaused(!livePaused())}
            title={
              isLiveActive()
                ? `${t("filter.liveTooltip")} (${
                    preset() === "1m" && !customRange()
                      ? "1s"
                      : `${appSettings().overviewRefreshSec}s`
                  })`
                : t("filter.pausedTooltip")
            }
            class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[10.5px] font-medium cursor-pointer transition-colors"
            style={{
              background: isLiveActive()
                ? "var(--status-ok-soft)"
                : "var(--surface-control)",
              color: isLiveActive() ? "var(--status-ok)" : "var(--label-secondary)",
            }}
          >
            <span
              class={`w-1.5 h-1.5 rounded-full ${isLiveActive() ? "animate-pulse" : ""}`}
              style={{
                background: isLiveActive() ? "var(--status-ok)" : "var(--label-tertiary)",
              }}
            />
            <span>{isLiveActive() ? "LIVE" : t("conn.paused")}</span>
          </button>
        }
        right={
          <>
            <TimeRangePicker />

            {/* 3-Way Strict Scope Selector: All | Proxy | Direct */}
            <div class="macos-segmented">
              <For
                each={[
                  { id: "all" as TrafficScope, key: "scope.all" as I18nKey },
                  { id: "proxy" as TrafficScope, key: "scope.proxy" as I18nKey },
                  { id: "direct" as TrafficScope, key: "scope.direct" as I18nKey },
                ]}
              >
                {(opt) => (
                  <button
                    type="button"
                    data-active={trafficScope() === opt.id}
                    onClick={() => setTrafficScope(opt.id)}
                    class="macos-segmented-btn"
                  >
                    {t(opt.key)}
                  </button>
                )}
              </For>
            </div>

            <button
              type="button"
              onClick={bumpRefresh}
              title={t("filter.refresh")}
              class="macos-icon-btn"
            >
              <RefreshIcon class={`w-3.5 h-3.5 ${showUserLoading() ? "animate-spin" : ""}`} />
            </button>
          </>
        }
      />

      {/* Compact Active Filter Strip (only visible when cross-filtering or zoomed) */}
      <Show when={chips().length > 0 || customRange() !== null}>
        <div
          class="shrink-0 flex flex-wrap items-center gap-1.5 px-5 py-2 border-b text-[11px]"
          style={{
            background: "var(--surface-subtle)",
            "border-color": "var(--separator)",
          }}
        >
          <span class="font-medium mr-0.5" style={{ color: "var(--label-secondary)" }}>
            {t("filter.activeFilters")}:
          </span>

          <Show when={customRange()}>
            {(range) => (
              <span
                class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md tabular-nums font-medium"
                style={{
                  background: "var(--accent-soft)",
                  color: "var(--accent)",
                }}
              >
                <span>
                  {t("filter.zoomRange")}: {formatTs(range()[0])} – {formatTs(range()[1])}
                </span>
                <button
                  type="button"
                  onClick={() => selectPreset(preset())}
                  class="opacity-70 hover:opacity-100 cursor-pointer"
                >
                  <CloseIcon class="w-2.5 h-2.5" />
                </button>
              </span>
            )}
          </Show>

          <For each={chips()}>
            {(chip) => {
              const isEx = chip.mode === "exclude";
              return (
                <span
                  class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md font-medium"
                  style={{
                    background: isEx ? "var(--status-danger-soft)" : "var(--accent-soft)",
                    color: isEx ? "var(--status-danger)" : "var(--accent)",
                  }}
                >
                  <span>{formatChipText(chip)}</span>
                  <button
                    type="button"
                    onClick={() => removeChip(chip)}
                    class="opacity-70 hover:opacity-100 cursor-pointer"
                  >
                    <CloseIcon class="w-2.5 h-2.5" />
                  </button>
                </span>
              );
            }}
          </For>

          <button
            type="button"
            onClick={clearAllChips}
            class="ml-auto text-[11px] font-medium cursor-pointer hover:underline"
            style={{ color: "var(--label-secondary)" }}
          >
            {t("filter.clearAll")}
          </button>
        </div>
      </Show>

      {/* Main Scrollable Content */}
      <div class="flex-1 overflow-y-auto px-5 py-4 space-y-4">
        {/* Warning / Error Banners */}
        <Show when={latestTick().findProcessOff}>
          <div
            class="px-3.5 py-2 rounded-lg text-xs border"
            style={{
              background: "var(--status-warn-soft)",
              "border-color": "rgba(199, 119, 0, 0.25)",
              color: "var(--status-warn)",
            }}
          >
            {t("overview.findProcessWarn")}
          </div>
        </Show>

        <Show when={snapshot.error}>
          <div
            class="flex items-center justify-between gap-3 px-3.5 py-2 rounded-lg text-xs border"
            style={{
              background: "var(--status-danger-soft)",
              "border-color": "rgba(217, 48, 37, 0.25)",
              color: "var(--status-danger)",
            }}
          >
            <span>
              {t("overview.queryFailed")}: {String(snapshot.error)}
            </span>
            <button
              type="button"
              onClick={() => void refetch()}
              class="px-2.5 py-0.5 rounded-md font-medium cursor-pointer shrink-0"
              style={{ background: "rgba(217, 48, 37, 0.14)" }}
            >
              {t("overview.retry")}
            </button>
          </div>
        </Show>

        {/* TOP 4 INTERACTIVE KPI CARDS (Clicking cards 1/2/3 smoothly switches active scope) */}
        <div
          class={`grid grid-cols-2 lg:grid-cols-4 gap-3 tabular-nums transition-opacity duration-150 ${
            showUserLoading() ? "opacity-70" : "opacity-100"
          }`}
        >
          {/* Card 1: Proxy Traffic */}
          <button
            type="button"
            onClick={() => setTrafficScope("proxy")}
            style={{
              "box-shadow":
                trafficScope() === "proxy" ? "inset 0 0 0 1.5px var(--accent)" : undefined,
              opacity: trafficScope() === "direct" ? 0.72 : 1,
            }}
            class="macos-card text-left p-3.5 cursor-pointer transition-all hover:opacity-100"
          >
            <div class="flex items-center justify-between gap-2 text-[11px] font-medium">
              <span style={{ color: "var(--label-secondary)" }}>
                {t("overview.scopeTotal.proxy")}
              </span>
              <Show when={trafficScope() === "proxy"}>
                <span
                  class="w-1.5 h-1.5 rounded-full shrink-0"
                  style={{ background: "var(--accent)" }}
                />
              </Show>
            </div>
            <div
              class="text-xl font-bold mt-1 tracking-tight"
              style={{ color: "var(--list-down)" }}
            >
              {formatBytes(proxyTotal())}
            </div>
            <div class="text-[11px] mt-1 flex items-center gap-2 font-medium">
              <span style={{ color: "var(--list-down)" }}>↓ {formatBytes(proxyDown())}</span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span style={{ color: "var(--list-up)" }}>↑ {formatBytes(proxyUp())}</span>
            </div>
          </button>

          {/* Card 2: Direct Traffic */}
          <button
            type="button"
            onClick={() => setTrafficScope("direct")}
            style={{
              "box-shadow":
                trafficScope() === "direct" ? "inset 0 0 0 1.5px var(--accent)" : undefined,
              opacity: trafficScope() === "proxy" ? 0.72 : 1,
            }}
            class="macos-card text-left p-3.5 cursor-pointer transition-all hover:opacity-100"
          >
            <div class="flex items-center justify-between gap-2 text-[11px] font-medium">
              <span style={{ color: "var(--label-secondary)" }}>
                {t("overview.scopeTotal.direct")}
              </span>
              <Show when={trafficScope() === "direct"}>
                <span
                  class="w-1.5 h-1.5 rounded-full shrink-0"
                  style={{ background: "var(--accent)" }}
                />
              </Show>
            </div>
            <div
              class="text-xl font-bold mt-1 tracking-tight"
              style={{ color: "var(--label-primary)" }}
            >
              {formatBytes(directTotal())}
            </div>
            <div class="text-[11px] mt-1 flex items-center gap-2 font-medium">
              <span style={{ color: "var(--list-down)" }}>↓ {formatBytes(directDown())}</span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span style={{ color: "var(--list-up)" }}>↑ {formatBytes(directUp())}</span>
            </div>
          </button>

          {/* Card 3: Proxy Share & Grand Total */}
          <button
            type="button"
            onClick={() => setTrafficScope("all")}
            style={{
              "box-shadow":
                trafficScope() === "all" ? "inset 0 0 0 1.5px var(--accent)" : undefined,
            }}
            class="macos-card text-left p-3.5 cursor-pointer transition-all"
          >
            <div class="flex items-center justify-between gap-2 text-[11px] font-medium">
              <span style={{ color: "var(--label-secondary)" }}>
                {t("overview.kpi.proxyShare")}
              </span>
              <span style={{ color: "var(--label-tertiary)" }}>
                {t("overview.scopeTotal.all")} {formatBytes(grandTotal())}
              </span>
            </div>
            <div
              class="text-xl font-bold mt-1 tracking-tight"
              style={{ color: "var(--label-primary)" }}
            >
              {proxyPct().toFixed(1)}%
            </div>
            <div
              class="w-full h-1.5 rounded-full overflow-hidden mt-2"
              style={{ background: "var(--rank-track)" }}
            >
              <div
                class="h-full rounded-full transition-all duration-300"
                style={{
                  width: `${Math.min(100, proxyPct())}%`,
                  background: "var(--accent)",
                }}
              />
            </div>
          </button>

          {/* Card 4: Interval Connections (strictly matching active scope) */}
          <div class="macos-card p-3.5">
            <div class="flex items-center justify-between gap-2 text-[11px] font-medium">
              <span style={{ color: "var(--label-secondary)" }}>
                {t("overview.kpi.totalConns")}
              </span>
              <span
                class="px-1.5 py-0.2 rounded text-[10px]"
                style={{
                  background: "var(--accent-soft)",
                  color: "var(--accent)",
                }}
              >
                {scopeBadgeText()}
              </span>
            </div>
            <div
              class="text-xl font-bold mt-1 tracking-tight"
              style={{ color: "var(--label-primary)" }}
            >
              {(data()?.totalConns ?? 0).toLocaleString()}
            </div>
            <div class="text-[11px] mt-1 flex items-center gap-2 font-medium truncate">
              <span style={{ color: "var(--list-down)" }}>↓ {formatBytes(activeDown())}</span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span style={{ color: "var(--list-up)" }}>↑ {formatBytes(activeUp())}</span>
            </div>
          </div>
        </div>

        {/* SMOOTH CURVE TREND CHART CARD */}
        <section
          class={`macos-card px-4 py-3.5 transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          <TimeSeriesChart
            data={
              data()?.series ?? [
                [Math.floor(Date.now() / 1000) - 3600, Math.floor(Date.now() / 1000)],
                [0, 0],
                [0, 0],
              ]
            }
            bucketSec={data()?.bucketSec ?? 900}
            coveredFrom={chartCoveredFrom()}
            scaleMode={chartScale()}
            onScaleModeChange={setChartScale}
            isZoomed={customRange() !== null}
            canFocusActive={canFocusActive()}
            onSelectRange={selectZoomRange}
            onResetZoom={() => selectPreset(preset())}
            onFocusActive={handleFocusActive}
          />
        </section>

        {/* ROW 1: Fixed-Height Scrollable 2-Column Workbench — Applications | Root Domains */}
        <div
          class={`grid grid-cols-1 lg:grid-cols-2 gap-4 transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          {/* Applications Card (Fixed height + internal scroll) */}
          <section class="macos-card overflow-hidden flex flex-col">
            <div
              class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
              style={{ "border-color": "var(--separator)" }}
            >
              <div class="flex items-center gap-2 min-w-0">
                <h2 class="text-[13px] font-semibold tracking-tight">
                  {t("overview.dim.app")}
                </h2>
                <span
                  class="text-[11px] tabular-nums"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {filteredApps().length}
                </span>
              </div>
              <div class="relative w-32 sm:w-36">
                <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
                <input
                  type="text"
                  value={appSearch()}
                  onInput={(e) => setAppSearch(e.currentTarget.value)}
                  placeholder={t("overview.searchPlaceholder")}
                  class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
                />
              </div>
            </div>

            <div class="h-[380px] overflow-y-auto no-scrollbar">
              <Show
                when={filteredApps().length > 0}
                fallback={
                  <div
                    class="h-full flex items-center justify-center text-xs"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("overview.empty")}
                  </div>
                }
              >
                <div class="divide-y" style={{ "border-color": "var(--separator-subtle)" }}>
                  <For each={filteredApps()}>
                    {(item, idx) => {
                      const expanded = () => expandedAppId() === item.id;
                      const state = () => chipState("app", item.key);
                      const pct = () => Math.min(100, Math.max(1.2, item.share * 100));
                      const color = () => barColorFor(idx());

                      return (
                        <div style={{ "border-color": "var(--separator-subtle)" }}>
                          <div
                            onClick={() =>
                              toggleChip({
                                kind: "app",
                                id: item.id,
                                value: item.key,
                                label: item.name,
                              })
                            }
                            onContextMenu={(e) =>
                              openContextMenu(
                                e,
                                { kind: "app", id: item.id, value: item.key, label: item.name },
                                true,
                                item.name
                              )
                            }
                            style={{
                              background:
                                state() === "include"
                                  ? "var(--accent-soft)"
                                  : state() === "exclude"
                                  ? "var(--status-danger-soft)"
                                  : undefined,
                            }}
                            class="relative px-3.5 py-2.5 transition-colors cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.032]"
                          >
                            <Show when={state() !== null}>
                              <span
                                class="absolute left-0 top-1 bottom-1 w-[2.5px] rounded-r-full"
                                style={{
                                  background:
                                    state() === "exclude"
                                      ? "var(--status-danger)"
                                      : "var(--accent)",
                                }}
                              />
                            </Show>

                            <div class="flex items-center gap-2.5">
                              <AppIcon name={item.name} iconCache={item.iconCache} size={24} />

                              <div class="min-w-0 flex-1 space-y-1">
                                {/* Line 1: Full Name + Total + Share */}
                                <div class="flex items-center justify-between gap-2 text-xs">
                                  <span
                                    class={`font-medium truncate ${
                                      state() === "exclude" ? "line-through opacity-65" : ""
                                    }`}
                                  >
                                    {item.name}
                                  </span>
                                  <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                    <span class="font-semibold text-right min-w-[64px]">
                                      {formatBytes(item.totalBytes)}
                                    </span>
                                    <span
                                      class="text-[11px] w-[38px] text-right"
                                      style={{ color: "var(--label-tertiary)" }}
                                    >
                                      {(item.share * 100).toFixed(1)}%
                                    </span>
                                  </div>
                                </div>

                                {/* Line 2: Decoupled process pill + Blue ↓ / Green ↑ */}
                                <div class="flex items-center justify-between gap-2 text-[10.5px]">
                                  <Show
                                    when={item.childCount > 0}
                                    fallback={
                                      <span
                                        class="tabular-nums"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {item.connCount.toLocaleString()}{" "}
                                        {t("overview.connsCount")}
                                      </span>
                                    }
                                  >
                                    <button
                                      type="button"
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        setExpandedAppId(expanded() ? null : item.id);
                                      }}
                                      class="inline-flex items-center gap-1 px-1.5 py-0.2 -ml-1 rounded text-[10.5px] font-medium cursor-pointer transition-colors"
                                      style={{
                                        background: expanded()
                                          ? "var(--accent-soft)"
                                          : "var(--surface-control)",
                                        color: expanded()
                                          ? "var(--accent)"
                                          : "var(--label-secondary)",
                                      }}
                                    >
                                      <span class="tabular-nums">
                                        {item.childCount} {t("overview.processesCount")}
                                      </span>
                                      <ChevronRightIcon
                                        class={`w-2.5 h-2.5 transition-transform duration-150 ${
                                          expanded() ? "rotate-90" : ""
                                        }`}
                                      />
                                    </button>
                                  </Show>

                                  <div class="flex items-center gap-2 tabular-nums shrink-0 font-medium">
                                    <span style={{ color: "var(--list-down)" }}>
                                      ↓ {formatCompactBytes(item.downBytes)}
                                    </span>
                                    <span style={{ color: "var(--list-up)" }}>
                                      ↑ {formatCompactBytes(item.upBytes)}
                                    </span>
                                  </div>
                                </div>

                                {/* Per-entry colored proportion bar */}
                                <div
                                  class="w-full h-[3px] rounded-full overflow-hidden"
                                  style={{ background: "var(--rank-track)" }}
                                >
                                  <div
                                    class="h-full rounded-full transition-all duration-300"
                                    style={{
                                      width: `${pct()}%`,
                                      background: color(),
                                      opacity: state() === "include" ? 1 : 0.85,
                                    }}
                                  />
                                </div>
                              </div>
                            </div>
                          </div>

                          {/* Decoupled Inline Process Breakdown (NOW CLICKABLE TO CROSS-FILTER!) */}
                          <Show when={expanded()}>
                            <div
                              class="pl-11 pr-3.5 py-2 space-y-1 border-t"
                              style={{
                                background: "var(--surface-subtle)",
                                "border-color": "var(--separator-subtle)",
                              }}
                            >
                              <div
                                class="border-l-2 pl-2.5 space-y-1"
                                style={{ "border-color": "var(--separator)" }}
                              >
                                <Show
                                  when={!appProcesses.loading || appProcesses.latest}
                                  fallback={
                                    <div
                                      class="text-[11px] py-0.5"
                                      style={{ color: "var(--label-tertiary)" }}
                                    >
                                      {t("overview.loadingChildren")}
                                    </div>
                                  }
                                >
                                  <Show
                                    when={(appProcesses.latest ?? []).length > 0}
                                    fallback={
                                      <div
                                        class="text-[11px] py-0.5"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {t("overview.noProcesses")}
                                      </div>
                                    }
                                  >
                                    <For each={appProcesses.latest ?? []}>
                                      {(proc, pIdx) => {
                                        const procKey = () => String(proc.id);
                                        const procState = () =>
                                          chipState("process", procKey());
                                        const procLabel = () => `${item.name} · ${proc.name}`;
                                        return (
                                          <div
                                            onClick={() =>
                                              toggleChip({
                                                kind: "process",
                                                id: proc.id,
                                                value: procKey(),
                                                label: procLabel(),
                                              })
                                            }
                                            onContextMenu={(e) =>
                                              openContextMenu(
                                                e,
                                                {
                                                  kind: "process",
                                                  id: proc.id,
                                                  value: procKey(),
                                                  label: procLabel(),
                                                },
                                                true,
                                                proc.name
                                              )
                                            }
                                            style={{
                                              background:
                                                procState() === "include"
                                                  ? "var(--accent-soft)"
                                                  : procState() === "exclude"
                                                  ? "var(--status-danger-soft)"
                                                  : undefined,
                                            }}
                                            class="relative rounded-md px-2 py-1 text-[11px] space-y-1 cursor-pointer hover:bg-black/[0.03] dark:hover:bg-white/[0.045] transition-colors"
                                          >
                                            <Show when={procState() !== null}>
                                              <span
                                                class="absolute left-0 top-1 bottom-1 w-[2px] rounded-r-full"
                                                style={{
                                                  background:
                                                    procState() === "exclude"
                                                      ? "var(--status-danger)"
                                                      : "var(--accent)",
                                                }}
                                              />
                                            </Show>
                                            <div class="flex items-center justify-between gap-2">
                                              <span
                                                class={`font-mono truncate ${
                                                  procState() === "exclude"
                                                    ? "line-through opacity-65"
                                                    : ""
                                                }`}
                                                style={{ color: "var(--label-primary)" }}
                                              >
                                                {proc.name}
                                              </span>
                                              <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                                <span
                                                  class="text-[10px] font-medium"
                                                  style={{ color: "var(--list-down)" }}
                                                >
                                                  ↓{formatCompactBytes(proc.downBytes)}
                                                </span>
                                                <span
                                                  class="text-[10px] font-medium"
                                                  style={{ color: "var(--list-up)" }}
                                                >
                                                  ↑{formatCompactBytes(proc.upBytes)}
                                                </span>
                                                <span class="font-medium min-w-[56px] text-right">
                                                  {formatBytes(proc.totalBytes)}
                                                </span>
                                                <span
                                                  class="w-[36px] text-right text-[10.5px]"
                                                  style={{ color: "var(--label-tertiary)" }}
                                                >
                                                  {(proc.share * 100).toFixed(1)}%
                                                </span>
                                              </div>
                                            </div>
                                            <div
                                              class="w-full h-[2.5px] rounded-full overflow-hidden"
                                              style={{ background: "var(--rank-track)" }}
                                            >
                                              <div
                                                class="h-full rounded-full"
                                                style={{
                                                  width: `${Math.min(
                                                    100,
                                                    Math.max(1.5, proc.share * 100)
                                                  )}%`,
                                                  background: barColorFor(pIdx()),
                                                  opacity: procState() === "include" ? 1 : 0.8,
                                                }}
                                              />
                                            </div>
                                          </div>
                                        );
                                      }}
                                    </For>
                                  </Show>
                                </Show>
                              </div>
                            </div>
                          </Show>
                        </div>
                      );
                    }}
                  </For>
                </div>
              </Show>
            </div>
          </section>

          {/* Root Domains Card (Fixed height + internal scroll) */}
          <section class="macos-card overflow-hidden flex flex-col">
            <div
              class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
              style={{ "border-color": "var(--separator)" }}
            >
              <div class="flex items-center gap-2 min-w-0">
                <h2 class="text-[13px] font-semibold tracking-tight">
                  {t("overview.dim.domain")}
                </h2>
                <span
                  class="text-[11px] tabular-nums"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {filteredDomains().length}
                </span>
              </div>
              <div class="relative w-32 sm:w-36">
                <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
                <input
                  type="text"
                  value={domainSearch()}
                  onInput={(e) => setDomainSearch(e.currentTarget.value)}
                  placeholder={t("overview.searchPlaceholder")}
                  class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
                />
              </div>
            </div>

            <div class="h-[380px] overflow-y-auto no-scrollbar">
              <Show
                when={filteredDomains().length > 0}
                fallback={
                  <div
                    class="h-full flex items-center justify-center text-xs"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("overview.empty")}
                  </div>
                }
              >
                <div class="divide-y" style={{ "border-color": "var(--separator-subtle)" }}>
                  <For each={filteredDomains()}>
                    {(item, idx) => {
                      const expanded = () => expandedRootDomain() === item.key;
                      const state = () => chipState("domain", item.key);
                      const pct = () => Math.min(100, Math.max(1.2, item.share * 100));
                      const color = () => barColorFor(idx());

                      return (
                        <div style={{ "border-color": "var(--separator-subtle)" }}>
                          <div
                            onClick={() =>
                              toggleChip({
                                kind: "domain",
                                value: item.key,
                                label: item.name,
                              })
                            }
                            onContextMenu={(e) =>
                              openContextMenu(
                                e,
                                { kind: "domain", value: item.key, label: item.name },
                                true,
                                item.name
                              )
                            }
                            style={{
                              background:
                                state() === "include"
                                  ? "var(--accent-soft)"
                                  : state() === "exclude"
                                  ? "var(--status-danger-soft)"
                                  : undefined,
                            }}
                            class="relative px-3.5 py-2.5 transition-colors cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.032]"
                          >
                            <Show when={state() !== null}>
                              <span
                                class="absolute left-0 top-1 bottom-1 w-[2.5px] rounded-r-full"
                                style={{
                                  background:
                                    state() === "exclude"
                                      ? "var(--status-danger)"
                                      : "var(--accent)",
                                }}
                              />
                            </Show>

                            <div class="min-w-0 space-y-1">
                              {/* Line 1: Full Root Domain Name + Total + Share */}
                              <div class="flex items-center justify-between gap-2 text-xs">
                                <span
                                  class={`font-medium font-mono text-[11.5px] truncate ${
                                    state() === "exclude" ? "line-through opacity-65" : ""
                                  }`}
                                >
                                  {item.name}
                                </span>
                                <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                  <span class="font-semibold text-right min-w-[64px]">
                                    {formatBytes(item.totalBytes)}
                                  </span>
                                  <span
                                    class="text-[11px] w-[38px] text-right"
                                    style={{ color: "var(--label-tertiary)" }}
                                  >
                                    {(item.share * 100).toFixed(1)}%
                                  </span>
                                </div>
                              </div>

                              {/* Line 2: Decoupled subdomain pill + Blue ↓ / Green ↑ */}
                              <div class="flex items-center justify-between gap-2 text-[10.5px]">
                                <Show
                                  when={item.childCount > 0}
                                  fallback={
                                    <span
                                      class="tabular-nums"
                                      style={{ color: "var(--label-tertiary)" }}
                                    >
                                      {item.connCount.toLocaleString()}{" "}
                                      {t("overview.connsCount")}
                                    </span>
                                  }
                                >
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      setExpandedRootDomain(expanded() ? null : item.key);
                                    }}
                                    class="inline-flex items-center gap-1 px-1.5 py-0.2 -ml-1 rounded text-[10.5px] font-medium cursor-pointer transition-colors"
                                    style={{
                                      background: expanded()
                                        ? "var(--accent-soft)"
                                        : "var(--surface-control)",
                                      color: expanded()
                                        ? "var(--accent)"
                                        : "var(--label-secondary)",
                                    }}
                                  >
                                    <span class="tabular-nums">
                                      {item.childCount} {t("overview.subdomainsCount")}
                                    </span>
                                    <ChevronRightIcon
                                      class={`w-2.5 h-2.5 transition-transform duration-150 ${
                                        expanded() ? "rotate-90" : ""
                                      }`}
                                    />
                                  </button>
                                </Show>

                                <div class="flex items-center gap-2 tabular-nums shrink-0 font-medium">
                                  <span style={{ color: "var(--list-down)" }}>
                                    ↓ {formatCompactBytes(item.downBytes)}
                                  </span>
                                  <span style={{ color: "var(--list-up)" }}>
                                    ↑ {formatCompactBytes(item.upBytes)}
                                  </span>
                                </div>
                              </div>

                              {/* Per-entry colored proportion bar */}
                              <div
                                class="w-full h-[3px] rounded-full overflow-hidden"
                                style={{ background: "var(--rank-track)" }}
                              >
                                <div
                                  class="h-full rounded-full transition-all duration-300"
                                  style={{
                                    width: `${pct()}%`,
                                    background: color(),
                                    opacity: state() === "include" ? 1 : 0.85,
                                  }}
                                />
                              </div>
                            </div>
                          </div>

                          {/* Decoupled Inline Subdomains Breakdown */}
                          <Show when={expanded()}>
                            <div
                              class="pl-5 pr-3.5 py-2 space-y-1 border-t"
                              style={{
                                background: "var(--surface-subtle)",
                                "border-color": "var(--separator-subtle)",
                              }}
                            >
                              <div
                                class="border-l-2 pl-2.5 space-y-1"
                                style={{ "border-color": "var(--separator)" }}
                              >
                                <Show
                                  when={!domainChildren.loading || domainChildren.latest}
                                  fallback={
                                    <div
                                      class="text-[11px] py-0.5"
                                      style={{ color: "var(--label-tertiary)" }}
                                    >
                                      {t("overview.loadingChildren")}
                                    </div>
                                  }
                                >
                                  <Show
                                    when={(domainChildren.latest ?? []).length > 0}
                                    fallback={
                                      <div
                                        class="text-[11px] py-0.5"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {t("overview.noSubdomains")}
                                      </div>
                                    }
                                  >
                                    <For each={domainChildren.latest ?? []}>
                                      {(sub, sIdx) => {
                                        const subState = () => chipState("domain", sub.key);
                                        return (
                                          <div
                                            onClick={() =>
                                              toggleChip({
                                                kind: "domain",
                                                value: sub.key,
                                                label: sub.name,
                                              })
                                            }
                                            onContextMenu={(e) =>
                                              openContextMenu(
                                                e,
                                                { kind: "domain", value: sub.key, label: sub.name },
                                                true,
                                                sub.name
                                              )
                                            }
                                            style={{
                                              background:
                                                subState() === "include"
                                                  ? "var(--accent-soft)"
                                                  : subState() === "exclude"
                                                  ? "var(--status-danger-soft)"
                                                  : undefined,
                                            }}
                                            class="relative rounded-md px-2 py-1 text-[11px] space-y-1 cursor-pointer hover:bg-black/[0.03] dark:hover:bg-white/[0.045] transition-colors"
                                          >
                                            <Show when={subState() !== null}>
                                              <span
                                                class="absolute left-0 top-1 bottom-1 w-[2px] rounded-r-full"
                                                style={{
                                                  background:
                                                    subState() === "exclude"
                                                      ? "var(--status-danger)"
                                                      : "var(--accent)",
                                                }}
                                              />
                                            </Show>
                                            <div class="flex items-center justify-between gap-2">
                                              <span
                                                class={`font-mono truncate ${
                                                  subState() === "exclude"
                                                    ? "line-through opacity-65"
                                                    : ""
                                                }`}
                                                style={{ color: "var(--label-primary)" }}
                                              >
                                                {sub.name}
                                              </span>
                                              <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                                <span
                                                  class="text-[10px] font-medium"
                                                  style={{ color: "var(--list-down)" }}
                                                >
                                                  ↓{formatCompactBytes(sub.downBytes)}
                                                </span>
                                                <span
                                                  class="text-[10px] font-medium"
                                                  style={{ color: "var(--list-up)" }}
                                                >
                                                  ↑{formatCompactBytes(sub.upBytes)}
                                                </span>
                                                <span class="font-medium min-w-[56px] text-right">
                                                  {formatBytes(sub.totalBytes)}
                                                </span>
                                                <span
                                                  class="w-[36px] text-right text-[10.5px]"
                                                  style={{ color: "var(--label-tertiary)" }}
                                                >
                                                  {(sub.share * 100).toFixed(1)}%
                                                </span>
                                              </div>
                                            </div>
                                            <div
                                              class="w-full h-[2.5px] rounded-full overflow-hidden"
                                              style={{ background: "var(--rank-track)" }}
                                            >
                                              <div
                                                class="h-full rounded-full"
                                                style={{
                                                  width: `${Math.min(
                                                    100,
                                                    Math.max(1.5, sub.share * 100)
                                                  )}%`,
                                                  background: barColorFor(sIdx()),
                                                  opacity: subState() === "include" ? 1 : 0.8,
                                                }}
                                              />
                                            </div>
                                          </div>
                                        );
                                      }}
                                    </For>
                                  </Show>
                                </Show>
                              </div>
                            </div>
                          </Show>
                        </div>
                      );
                    }}
                  </For>
                </div>
              </Show>
            </div>
          </section>
        </div>

        {/* ROW 2: Fixed-Height Scrollable Full-Width Routing Rules Table */}
        <section
          class={`macos-card overflow-hidden flex flex-col transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          <div
            class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
            style={{ "border-color": "var(--separator)" }}
          >
            <div class="flex items-center gap-2">
              <h2 class="text-[13px] font-semibold tracking-tight">
                {t("overview.dim.rule")}
              </h2>
              <span
                class="text-[11px] tabular-nums"
                style={{ color: "var(--label-tertiary)" }}
              >
                {filteredRules().length}
              </span>
            </div>

            <div class="relative w-36 sm:w-44">
              <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
              <input
                type="text"
                value={ruleSearch()}
                onInput={(e) => setRuleSearch(e.currentTarget.value)}
                placeholder={t("overview.searchPlaceholder")}
                class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
              />
            </div>
          </div>

          <div class="h-[310px] flex flex-col overflow-hidden">
            <Show
              when={filteredRules().length > 0}
              fallback={
                <div
                  class="flex-1 flex items-center justify-center text-xs"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("overview.empty")}
                </div>
              }
            >
              {/* Pinned Column Header */}
              <div
                class="grid grid-cols-12 gap-3 px-4 py-1.5 text-[10.5px] font-medium border-b shrink-0"
                style={{
                  background: "var(--surface-subtle)",
                  "border-color": "var(--separator-subtle)",
                  color: "var(--label-tertiary)",
                }}
              >
                <div class="col-span-5">{t("overview.ruleCol.expr")}</div>
                <div class="col-span-3">{t("overview.ruleCol.target")}</div>
                <div class="col-span-2 text-right">{t("overview.ruleCol.split")}</div>
                <div class="col-span-2 text-right">{t("overview.ruleCol.total")}</div>
              </div>

              {/* Scrollable Rows (scrollbar hidden) */}
              <div
                class="flex-1 overflow-y-auto no-scrollbar divide-y"
                style={{ "border-color": "var(--separator-subtle)" }}
              >
                <For each={filteredRules()}>
                  {(item, idx) => {
                    const state = () => chipState("rule", item.key);
                    const matchRule = () => isMatchRule(item);
                    const pct = () => Math.min(100, Math.max(1.2, item.share * 100));
                    const color = () => barColorFor(idx());

                    return (
                      <div
                        title={matchRule() ? t("overview.matchTooltip") : item.name}
                        onClick={() =>
                          toggleChip({
                            kind: "rule",
                            id: item.id,
                            value: item.key,
                            label: item.name,
                          })
                        }
                        onContextMenu={(e) =>
                          openContextMenu(
                            e,
                            { kind: "rule", id: item.id, value: item.key, label: item.name },
                            false,
                            item.name
                          )
                        }
                        style={{
                          background:
                            state() === "include" ? "var(--accent-soft)" : undefined,
                          "border-color": "var(--separator-subtle)",
                        }}
                        class="relative px-4 py-2 transition-colors cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.032]"
                      >
                        <Show when={state() === "include"}>
                          <span
                            class="absolute left-0 top-1 bottom-1 w-[2.5px] rounded-r-full"
                            style={{ background: "var(--accent)" }}
                          />
                        </Show>

                        <div class="grid grid-cols-12 gap-3 items-center text-xs">
                          {/* Rule Name */}
                          <div class="col-span-5 flex items-center gap-1.5 min-w-0">
                            <span class="font-medium font-mono text-[11.5px] truncate">
                              {item.name}
                            </span>
                            <Show when={matchRule()}>
                              <span
                                class="text-[10px] px-1.5 py-0.2 rounded shrink-0"
                                style={{
                                  background: "var(--status-warn-soft)",
                                  color: "var(--status-warn)",
                                }}
                              >
                                {t("overview.matchFallback")}
                              </span>
                            </Show>
                          </div>

                          {/* Target Policy Group */}
                          <div class="col-span-3 min-w-0">
                            <Show when={item.targetGroup}>
                              {(grp) => (
                                <span
                                  class="inline-flex items-center gap-1 max-w-full px-1.5 py-0.5 rounded text-[11px] font-medium truncate"
                                  style={{
                                    background:
                                      grp().toUpperCase() === "DIRECT"
                                        ? "var(--surface-control)"
                                        : "var(--accent-soft)",
                                    color:
                                      grp().toUpperCase() === "DIRECT"
                                        ? "var(--label-secondary)"
                                        : "var(--accent)",
                                  }}
                                  title={grp()}
                                >
                                  <ArrowRightIcon class="w-2.5 h-2.5 shrink-0 opacity-75" />
                                  <span class="truncate">{grp()}</span>
                                </span>
                              )}
                            </Show>
                          </div>

                          {/* Colored ↓ Blue / ↑ Green breakdown */}
                          <div class="col-span-2 flex items-center justify-end gap-1.5 tabular-nums text-[10.5px] font-medium truncate">
                            <span style={{ color: "var(--list-down)" }}>
                              ↓{formatCompactBytes(item.downBytes)}
                            </span>
                            <span style={{ color: "var(--list-up)" }}>
                              ↑{formatCompactBytes(item.upBytes)}
                            </span>
                          </div>

                          {/* Total & Share */}
                          <div class="col-span-2 flex items-center justify-end gap-2 tabular-nums">
                            <span class="font-semibold">{formatBytes(item.totalBytes)}</span>
                            <span
                              class="text-[11px] w-[38px] text-right"
                              style={{ color: "var(--label-tertiary)" }}
                            >
                              {(item.share * 100).toFixed(1)}%
                            </span>
                          </div>
                        </div>

                        {/* Per-entry colored proportion bar */}
                        <div
                          class="w-full h-[3px] rounded-full overflow-hidden mt-1.5"
                          style={{ background: "var(--rank-track)" }}
                        >
                          <div
                            class="h-full rounded-full transition-all duration-300"
                            style={{
                              width: `${pct()}%`,
                              background: color(),
                              opacity: state() === "include" ? 1 : 0.85,
                            }}
                          />
                        </div>
                      </div>
                    );
                  }}
                </For>
              </div>
            </Show>
          </div>
        </section>

        {/* ROW 3 (Bottom): Fixed-Height Scrollable Proxies / Policy Groups Card */}
        <section
          class={`macos-card overflow-hidden flex flex-col transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          <div
            class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
            style={{ "border-color": "var(--separator)" }}
          >
            <div class="flex items-center gap-2">
              <h2 class="text-[13px] font-semibold tracking-tight">
                {t("overview.dim.proxy")}
              </h2>
              <span
                class="text-[11px] tabular-nums"
                style={{ color: "var(--label-tertiary)" }}
              >
                {allProxies().length}
              </span>
            </div>

            <div class="macos-segmented">
              <button
                type="button"
                data-active={proxyMode() === "exit"}
                onClick={() => setProxyMode("exit")}
                class="macos-segmented-btn !py-0.5 !px-2 !text-[11px]"
              >
                {t("overview.mode.exitNode")}
              </button>
              <button
                type="button"
                data-active={proxyMode() === "group"}
                onClick={() => setProxyMode("group")}
                class="macos-segmented-btn !py-0.5 !px-2 !text-[11px]"
              >
                {t("overview.mode.entryGroup")}
              </button>
            </div>
          </div>

          <div class="h-[172px] flex flex-col overflow-hidden">
            <Show
              when={allProxies().length > 0}
              fallback={
                <div
                  class="flex-1 flex items-center justify-center text-xs"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("overview.empty")}
                </div>
              }
            >
              {/* Pinned macOS Storage-style Multi-Color Segmented Bar */}
              <div class="px-3.5 pt-3 pb-2 shrink-0">
                <div
                  class="w-full h-2.5 rounded-full overflow-hidden flex gap-[2px]"
                  style={{ background: "var(--rank-track)" }}
                >
                  <For each={allProxies()}>
                    {(item, idx) => (
                      <button
                        type="button"
                        onClick={() => {
                          const kind = proxyMode() === "exit" ? "exitNode" : "entryGroup";
                          toggleChip({ kind, value: item.key, label: item.name });
                        }}
                        title={`${item.name}: ${formatBytes(item.totalBytes)} (${(
                          item.share * 100
                        ).toFixed(1)}%)`}
                        class="h-full first:rounded-l-full last:rounded-r-full transition-all duration-300 cursor-pointer hover:opacity-85"
                        style={{
                          width: `${Math.max(1.2, item.share * 100)}%`,
                          background: barColorFor(idx()),
                        }}
                      />
                    )}
                  </For>
                </div>
              </div>

              {/* Scrollable Card Grid (scrollbar hidden) */}
              <div class="flex-1 overflow-y-auto no-scrollbar px-3.5 pb-3">
                <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
                  <For each={allProxies()}>
                    {(item, idx) => {
                      const kind = () =>
                        proxyMode() === "exit" ? "exitNode" : ("entryGroup" as const);
                      const state = () => chipState(kind(), item.key);
                      const color = () => barColorFor(idx());
                      return (
                        <div
                          onClick={() =>
                            toggleChip({ kind: kind(), value: item.key, label: item.name })
                          }
                          onContextMenu={(e) =>
                            openContextMenu(
                              e,
                              { kind: kind(), value: item.key, label: item.name },
                              proxyMode() === "exit",
                              item.name
                            )
                          }
                          style={{
                            background:
                              state() === "include"
                                ? "var(--accent-soft)"
                                : state() === "exclude"
                                ? "var(--status-danger-soft)"
                                : "var(--surface-elevated)",
                            "box-shadow":
                              state() === "include"
                                ? "inset 0 0 0 1.5px var(--accent)"
                                : undefined,
                          }}
                          class="px-3 py-2 rounded-[10px] cursor-pointer transition-colors hover:opacity-95 space-y-1.5"
                        >
                          <div class="flex items-center justify-between gap-2 text-xs">
                            <div class="flex items-center gap-1.5 min-w-0">
                              <span
                                class="w-2 h-2 rounded-full shrink-0"
                                style={{ background: color() }}
                              />
                              <span
                                class={`font-medium truncate ${
                                  state() === "exclude" ? "line-through opacity-65" : ""
                                }`}
                              >
                                {item.name}
                              </span>
                              <Show when={item.subLabel}>
                                <span
                                  class="text-[9.5px] px-1 py-0.2 rounded shrink-0"
                                  style={{
                                    background: "var(--surface-control)",
                                    color: "var(--label-secondary)",
                                  }}
                                >
                                  {item.subLabel}
                                </span>
                              </Show>
                            </div>
                            <span
                              class="text-[11px] tabular-nums shrink-0"
                              style={{ color: "var(--label-tertiary)" }}
                            >
                              {(item.share * 100).toFixed(1)}%
                            </span>
                          </div>
                          <div class="flex items-center justify-between gap-2 text-[10.5px] tabular-nums">
                            <span class="font-semibold">
                              {formatBytes(item.totalBytes)}
                            </span>
                            <div class="flex items-center gap-1.5 font-medium">
                              <span style={{ color: "var(--list-down)" }}>
                                ↓{formatCompactBytes(item.downBytes)}
                              </span>
                              <span style={{ color: "var(--list-up)" }}>
                                ↑{formatCompactBytes(item.upBytes)}
                              </span>
                            </div>
                          </div>
                          <div
                            class="w-full h-[2.5px] rounded-full overflow-hidden"
                            style={{ background: "var(--rank-track)" }}
                          >
                            <div
                              class="h-full rounded-full transition-all duration-300"
                              style={{
                                width: `${Math.min(100, Math.max(1.5, item.share * 100))}%`,
                                background: color(),
                              }}
                            />
                          </div>
                        </div>
                      );
                    }}
                  </For>
                </div>
              </div>
            </Show>
          </div>
        </section>
      </div>

      {/* macOS Right-Click Context Menu */}
      <Show when={ctxMenu()}>
        {(menu) => (
          <div
            style={{
              position: "fixed",
              left: `${menu().x}px`,
              top: `${menu().y}px`,
              "z-index": 50,
            }}
            class="macos-context-menu text-xs"
            onClick={(e) => e.stopPropagation()}
          >
            <button
              type="button"
              onClick={() => {
                toggleChip({ ...menu().chip, mode: "include" });
                setCtxMenu(null);
              }}
              class="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-md text-left cursor-pointer hover:bg-blue-500 hover:text-white transition-colors"
            >
              <FilterIcon class="w-3.5 h-3.5 opacity-80" />
              <span>{t("ctx.filterOnly")}</span>
            </button>

            <Show when={menu().canExclude}>
              <button
                type="button"
                onClick={() => {
                  addExcludeChip(menu().chip);
                  setCtxMenu(null);
                }}
                class="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-md text-left cursor-pointer hover:bg-blue-500 hover:text-white transition-colors"
              >
                <BanIcon class="w-3.5 h-3.5 opacity-80" />
                <span>{t("ctx.exclude")}</span>
              </button>
            </Show>

            <div
              class="my-1 border-t"
              style={{ "border-color": "var(--separator)" }}
            />

            <button
              type="button"
              onClick={() => {
                void navigator.clipboard?.writeText(menu().copyText);
                setCtxMenu(null);
              }}
              class="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-md text-left cursor-pointer hover:bg-blue-500 hover:text-white transition-colors"
            >
              <CopyIcon class="w-3.5 h-3.5 opacity-80" />
              <span>{t("ctx.copy")}</span>
            </button>

            <button
              type="button"
              onClick={() => {
                inspectInConnections(menu().liveSearch);
                setCtxMenu(null);
              }}
              class="w-full flex items-center gap-2 px-2.5 py-1.5 rounded-md text-left cursor-pointer hover:bg-blue-500 hover:text-white transition-colors"
            >
              <ArrowRightIcon class="w-3.5 h-3.5 opacity-80" />
              <span>{t("ctx.inspectLive")}</span>
            </button>
          </div>
        )}
      </Show>
    </div>
  );
}
