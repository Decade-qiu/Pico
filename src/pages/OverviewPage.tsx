import {
  createEffect,
  createMemo,
  createResource,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
  untrack,
} from "solid-js";
import { TimeSeriesChart } from "../components/charts/TimeSeriesChart";
import { AppIcon } from "../components/common/AppIcon";
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  BanIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  CloseIcon,
  CopyIcon,
  FilterIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  WarningIcon,
} from "../components/common/Icons";
import { TimeRangePicker } from "../components/common/TimeRangePicker";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { BucketInspectionBar } from "../components/overview/BucketInspectionBar";
import { CoverageDetailsPopover } from "../components/overview/CoverageDetailsPopover";
import { locale, t, type I18nKey } from "../i18n";
import {
  getAppProcesses,
  getDomainChildren,
  getHistoryDimensionPage,
  getHistoryOverview,
  getOverviewSnapshot,
  inspectTimeBucket,
} from "../ipc/commands";
import type {
  BucketCoverageState,
  BucketInspectionDto,
  DeltaRankItem,
  DimensionKind,
  HistoryOverviewSnapshot,
  MetricDeltaDto,
  OverviewSnapshot,
  ProxyShareDeltaDto,
  RankItem,
  RankSortMode,
  RankedDimensionPage,
  TrafficFilter,
  TrafficScope,
} from "../ipc/types";
import {
  activePage,
  appSettings,
  inspectInConnections,
  latestTick,
  windowVisible,
} from "../stores/appStore";
import {
  activeDimensionFilter,
  activeLiveTrafficFilter,
  addExcludeChip,
  bumpRefresh,
  canCompare,
  chartScale,
  chips,
  clearAllChips,
  compareConfig,
  compareMode,
  disableCompare,
  frozenAnchorTs,
  isFixedHistoryRange,
  isLiveRingMode,
  isOpenCalendarRange,
  livePaused,
  manualRefresh,
  overviewOrigin,
  proxyMode,
  rangeIntent,
  refreshTick,
  removeChip,
  resetZoom,
  returnFromOverviewOrigin,
  rollingPreset,
  selectZoomRange,
  setChartScale,
  setProxyMode,
  setShowCompareOverlay,
  setTrafficScope,
  showCompareOverlay,
  toggleChip,
  toggleCompare,
  toggleLivePaused,
  trafficScope,
  zoomRange,
  type FilterChip,
} from "../stores/filterStore";
import {
  formatBytes,
  formatCompactBytes,
  formatCoverageDuration,
  formatLocalDateInput,
  formatRangeDisplay,
  formatShortDateTime,
  formatSignedBytes,
  formatSignedCompactBytes,
  formatSignedCount,
  formatSignedPct,
  formatSignedPp,
} from "../utils/format";

const ITEM_PALETTE = [
  "#0A84FF",
  "#30B0C7",
  "#34C759",
  "#FF9F0A",
  "#AF52DE",
  "#FF375F",
  "#5856D6",
  "#32ADE6",
  "#FF6B35",
  "#00C7BE",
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

interface DimensionListState {
  sort: RankSortMode;
  items: DeltaRankItem[];
  totalCount: number;
  hasMore: boolean;
  other?: RankedDimensionPage["other"];
  loading: boolean;
  serverFiltered: boolean;
}

function emptyDimState(sort: RankSortMode = "total"): DimensionListState {
  return {
    sort,
    items: [],
    totalCount: 0,
    hasMore: false,
    other: undefined,
    loading: false,
    serverFiltered: false,
  };
}

function pageToDimState(page: RankedDimensionPage, sort: RankSortMode, serverFiltered = false): DimensionListState {
  return {
    sort,
    items: page.items,
    totalCount: page.totalCount,
    hasMore: page.hasMore,
    other: page.other,
    loading: false,
    serverFiltered,
  };
}

function liveItemsToDelta(items: RankItem[]): DeltaRankItem[] {
  return items.map((item) => ({
    ...item,
    stableKey: item.key,
    deltaStatus: "off",
  }));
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

function compareLabelText(kind?: string): string {
  if (!kind) return t("overview.compareLabel.previous_period");
  const key = `overview.compareLabel.${kind}` as I18nKey;
  const text = t(key);
  return text === (key as string) ? t("overview.compareLabel.previous_period") : text;
}

function suspendReasonText(reason?: string): string | null {
  if (!reason) return null;
  if (reason.startsWith("unsupported_filter_for_tier:")) {
    return formatQueryError(reason);
  }
  const key = `overview.compareSuspend.${reason}` as I18nKey;
  const text = t(key);
  return text === (key as string) ? reason : text;
}

function formatQueryError(err: string): string {
  if (err.includes("unsupported_filter_for_tier:process_day")) {
    return t("overview.tierError.process_day");
  }
  if (err.includes("unsupported_filter_for_tier:subdomain_archived")) {
    return t("overview.tierError.subdomain_archived");
  }
  return err;
}

function DeltaPill(props: {
  delta?: number;
  pct?: number;
  status: DeltaRankItem["deltaStatus"];
  compact?: boolean;
}) {
  const text = () => {
    if (props.status === "off" || props.status === "uncomparable") return null;
    if (props.status === "unchanged") return t("delta.unchanged");
    if (props.status === "new") {
      if (props.delta != null && props.delta > 0) {
        return `${props.compact ? formatSignedCompactBytes(props.delta) : formatSignedBytes(props.delta)} · ${t("delta.new")}`;
      }
      return t("delta.new");
    }
    if (props.delta == null) return null;
    return props.compact ? formatSignedCompactBytes(props.delta) : formatSignedBytes(props.delta);
  };

  const color = () => {
    if (props.status === "new") return "var(--accent)";
    if (props.status === "unchanged") return "var(--label-tertiary)";
    if ((props.delta ?? 0) > 0) return "var(--status-warn)";
    if ((props.delta ?? 0) < 0) return "var(--status-ok)";
    return "var(--label-tertiary)";
  };

  return (
    <Show when={text()}>
      {(label) => (
        <span
          class="tabular-nums text-[10.5px] font-medium whitespace-nowrap"
          style={{ color: color() }}
          title={
            props.status === "limited"
              ? t("delta.limited")
              : props.pct != null
              ? formatSignedPct(props.pct)
              : undefined
          }
        >
          {label()}
        </span>
      )}
    </Show>
  );
}

function KpiDeltaRow(props: {
  delta?: MetricDeltaDto;
  isCount?: boolean;
  throughNote?: string | null;
}) {
  return (
    <Show when={props.delta && props.delta.status !== "off" ? props.delta : undefined}>
      {(d) => {
        const val = () => d().delta;
        const color = () => {
          if (d().status === "uncomparable" || d().status === "unchanged") {
            return "var(--label-tertiary)";
          }
          if (d().status === "new") return "var(--accent)";
          if ((val() ?? 0) > 0) return "var(--status-warn)";
          if ((val() ?? 0) < 0) return "var(--status-ok)";
          return "var(--label-tertiary)";
        };
        const mainText = () => {
          if (d().status === "uncomparable") return t("delta.uncomparable");
          if (d().status === "unchanged") return t("delta.unchanged");
          if (val() == null) return t("delta.uncomparable");
          return props.isCount ? formatSignedCount(val()!) : formatSignedBytes(val()!);
        };
        const suffixText = () => {
          if (d().status === "new") return t("delta.new");
          if (d().status === "limited") return t("delta.limited");
          if (d().deltaPct != null) return formatSignedPct(d().deltaPct!);
          return null;
        };

        return (
          <div class="mt-1 flex flex-wrap items-center gap-1.5 text-[10.5px] tabular-nums">
            <span class="font-semibold" style={{ color: color() }}>
              {mainText()}
            </span>
            <Show when={suffixText()}>
              {(suf) => (
                <span
                  class="px-1 rounded text-[9.5px] font-medium"
                  style={{
                    background:
                      d().status === "limited"
                        ? "var(--status-warn-soft)"
                        : d().status === "new"
                        ? "var(--accent-soft)"
                        : "var(--surface-control)",
                    color:
                      d().status === "limited"
                        ? "var(--status-warn)"
                        : d().status === "new"
                        ? "var(--accent)"
                        : "var(--label-secondary)",
                  }}
                >
                  {suf()}
                </span>
              )}
            </Show>
            <Show when={props.throughNote}>
              {(note) => (
                <span class="text-[9.5px] truncate" style={{ color: "var(--label-tertiary)" }}>
                  {note()}
                </span>
              )}
            </Show>
          </div>
        );
      }}
    </Show>
  );
}

function ProxyShareDeltaRow(props: { delta?: ProxyShareDeltaDto }) {
  return (
    <Show when={props.delta && props.delta.status !== "off" ? props.delta : undefined}>
      {(d) => (
        <div class="mt-1 flex items-center gap-1.5 text-[10.5px] tabular-nums">
          <Show
            when={d().status === "comparable" && d().deltaPp != null}
            fallback={
              <span
                class="text-[10px] font-medium"
                style={{
                  color:
                    d().status === "limited" ? "var(--status-warn)" : "var(--label-tertiary)",
                }}
              >
                {d().status === "limited"
                  ? t("delta.limited")
                  : d().status === "unchanged"
                  ? t("delta.unchanged")
                  : t("delta.uncomparable")}
              </span>
            }
          >
            <span
              class="font-semibold"
              style={{
                color:
                  (d().deltaPp ?? 0) > 0
                    ? "var(--accent)"
                    : (d().deltaPp ?? 0) < 0
                    ? "var(--label-secondary)"
                    : "var(--label-tertiary)",
              }}
            >
              {formatSignedPp(d().deltaPp!, locale())}
            </span>
          </Show>
        </div>
      )}
    </Show>
  );
}

function SortToggle(props: {
  sort: RankSortMode;
  onChange: (next: RankSortMode) => void;
}) {
  const isDelta = () => props.sort === "delta_desc" || props.sort === "delta_asc";
  return (
    <div class="macos-segmented shrink-0">
      <button
        type="button"
        data-active={props.sort === "total"}
        onClick={() => props.onChange("total")}
        class="macos-segmented-btn !py-0.5 !px-1.5 !text-[10.5px]"
      >
        {t("rank.sortTraffic")}
      </button>
      <button
        type="button"
        data-active={isDelta()}
        onClick={() =>
          props.onChange(props.sort === "delta_desc" ? "delta_asc" : "delta_desc")
        }
        title={
          props.sort === "delta_asc" ? t("rank.sortDeltaAsc") : t("rank.sortDeltaDesc")
        }
        class="macos-segmented-btn !py-0.5 !px-1.5 !text-[10.5px]"
      >
        {t("rank.sortDelta")}
        <Show when={isDelta()}>
          <span class="ml-0.5">{props.sort === "delta_asc" ? "↑" : "↓"}</span>
        </Show>
      </button>
    </div>
  );
}

export function OverviewPage() {
  let rootRef: HTMLDivElement | undefined;

  const [contentWidth, setContentWidth] = createSignal(900);
  const [isAutoTicking, setIsAutoTicking] = createSignal(false);
  const [datePopoverOpen, setDatePopoverOpen] = createSignal(false);
  const [coverageOpen, setCoverageOpen] = createSignal(false);
  const [moreChipsOpen, setMoreChipsOpen] = createSignal(false);

  // Per-card quick search
  const [appSearch, setAppSearch] = createSignal("");
  const [domainSearch, setDomainSearch] = createSignal("");
  const [ruleSearch, setRuleSearch] = createSignal("");

  // Per-dimension sort & paginated lists (history mode)
  const [appSort, setAppSort] = createSignal<RankSortMode>("total");
  const [domainSort, setDomainSort] = createSignal<RankSortMode>("total");
  const [proxySort, setProxySort] = createSignal<RankSortMode>("total");
  const [ruleSort, setRuleSort] = createSignal<RankSortMode>("total");

  const [appDim, setAppDim] = createSignal<DimensionListState>(emptyDimState());
  const [domainDim, setDomainDim] = createSignal<DimensionListState>(emptyDimState());
  const [proxyDim, setProxyDim] = createSignal<DimensionListState>(emptyDimState());
  const [ruleDim, setRuleDim] = createSignal<DimensionListState>(emptyDimState());

  // Decoupled drill-down state
  const [expandedAppId, setExpandedAppId] = createSignal<number | null>(null);
  const [expandedRootDomain, setExpandedRootDomain] = createSignal<string | null>(null);

  // Right-click macOS context menu
  const [ctxMenu, setCtxMenu] = createSignal<ContextMenuState | null>(null);

  // Snapshot state with stale-response protection
  const [liveSnap, setLiveSnap] = createSignal<OverviewSnapshot | undefined>(undefined);
  const [historySnap, setHistorySnap] = createSignal<HistoryOverviewSnapshot | undefined>(undefined);
  const [loading, setLoading] = createSignal(false);
  const [queryError, setQueryError] = createSignal<string | null>(null);

  // Locked chart bucket inspection state
  const [lockedIndex, setLockedIndex] = createSignal<number | null>(null);
  const [bucketDetail, setBucketDetail] = createSignal<BucketInspectionDto | null>(null);
  const [bucketLoading, setBucketLoading] = createSignal(false);
  const [bucketError, setBucketError] = createSignal<string | null>(null);

  let mainReqSeq = 0;
  let inspectReqSeq = 0;
  let pendingRefreshOnShow = false;
  const dimReqSeq: Record<DimensionKind, number> = { app: 0, domain: 0, proxy: 0, rule: 0 };
  const searchTimers: Partial<Record<DimensionKind, number>> = {};

  const compactToolbar = createMemo(
    () => contentWidth() < (locale() === "en" ? 820 : 760)
  );
  const compactChips = createMemo(() => contentWidth() < 740);

  onMount(() => {
    const closeMenu = () => {
      setCtxMenu(null);
      setMoreChipsOpen(false);
    };
    window.addEventListener("click", closeMenu);
    window.addEventListener("scroll", closeMenu, true);

    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w) setContentWidth(Math.floor(w));
    });
    if (rootRef) ro.observe(rootRef);

    // Unified Esc priority hierarchy: popover -> locked bucket -> zoom -> dimension chips
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || activePage() !== "overview") return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      const editingInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
      if (editingInput) {
        if (datePopoverOpen()) {
          e.preventDefault();
          setDatePopoverOpen(false);
        }
        return;
      }

      if (ctxMenu() || datePopoverOpen() || coverageOpen() || moreChipsOpen()) {
        e.preventDefault();
        setCtxMenu(null);
        setDatePopoverOpen(false);
        setCoverageOpen(false);
        setMoreChipsOpen(false);
        return;
      }
      if (lockedIndex() !== null) {
        e.preventDefault();
        setLockedIndex(null);
        return;
      }
      if (zoomRange() !== null) {
        e.preventDefault();
        resetZoom();
        return;
      }
      if (chips().length > 0 || trafficScope() === "proxy_and_direct") {
        e.preventDefault();
        clearAllChips();
      }
    };
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      window.removeEventListener("click", closeMenu);
      window.removeEventListener("scroll", closeMenu, true);
      window.removeEventListener("keydown", onKeyDown);
      ro.disconnect();
      Object.values(searchTimers).forEach((id) => {
        if (id !== undefined) window.clearTimeout(id);
      });
    });
  });

  // Reset locked point & delta sorts when switching out of comparison or changing range
  createEffect(() => {
    void rangeIntent();
    void zoomRange();
    setLockedIndex(null);
    setBucketDetail(null);
    setBucketError(null);
  });

  createEffect(() => {
    if (compareMode() === "off") {
      if (appSort() !== "total") setAppSort("total");
      if (domainSort() !== "total") setDomainSort("total");
      if (proxySort() !== "total") setProxySort("total");
      if (ruleSort() !== "total") setRuleSort("total");
    }
  });

  // If a main response was dropped while hidden on a fixed/paused view, refresh once when visible again.
  createEffect(() => {
    if (windowVisible() && activePage() === "overview" && pendingRefreshOnShow) {
      pendingRefreshOnShow = false;
      if (isFixedHistoryRange() || livePaused()) {
        bumpRefresh();
      }
    }
  });

  // Primary data fetch effect (strictly discards stale or hidden-window responses)
  createEffect(() => {
    const liveMode = isLiveRingMode();
    const pMode = proxyMode();
    const tick = refreshTick();
    void tick;

    if (liveMode) {
      const filter = activeLiveTrafficFilter();
      const seq = ++mainReqSeq;
      setLoading(true);
      setQueryError(null);

      void getOverviewSnapshot(filter, "root", pMode)
        .then((snap) => {
          if (seq !== mainReqSeq) return;
          if (!windowVisible() || activePage() !== "overview") {
            setLoading(false);
            setIsAutoTicking(false);
            pendingRefreshOnShow = true;
            return;
          }
          pendingRefreshOnShow = false;
          setLiveSnap(snap);
          setQueryError(null);
          setLoading(false);
          setIsAutoTicking(false);
        })
        .catch((err) => {
          if (seq !== mainReqSeq) return;
          setQueryError(String(err));
          setLoading(false);
          setIsAutoTicking(false);
        });
      return;
    }

    const intent = rangeIntent();
    const zoom = zoomRange();
    const cmp = compareConfig();
    const anchor = frozenAnchorTs();
    const filter = activeDimensionFilter();
    const aSort = untrack(appSort);
    const dSort = untrack(domainSort);
    const prSort = untrack(proxySort);
    const rSort = untrack(ruleSort);

    const seq = ++mainReqSeq;
    setLoading(true);
    setQueryError(null);

    void getHistoryOverview({
      intent,
      zoom,
      compare: cmp,
      anchorTs: anchor,
      filter,
      domainMode: "root",
      proxyMode: pMode,
      pageSize: 100,
      appSort: aSort,
      domainSort: dSort,
      proxySort: prSort,
      ruleSort: rSort,
    })
      .then((snap) => {
        if (seq !== mainReqSeq) return;
        if (!windowVisible() || activePage() !== "overview") {
          setLoading(false);
          setIsAutoTicking(false);
          pendingRefreshOnShow = true;
          return;
        }
        pendingRefreshOnShow = false;
        const wasAutoTick = untrack(isAutoTicking);
        setHistorySnap(snap);

        const syncDim = (
          dim: "app" | "domain" | "rule",
          page: RankedDimensionPage,
          sentSort: RankSortMode,
          curSort: RankSortMode,
          searchVal: string,
          setDim: typeof setAppDim
        ) => {
          const q = searchVal.trim();
          if ((q && page.hasMore) || curSort !== sentSort) {
            fetchDimensionPage(dim, {
              sort: curSort,
              search: q,
              offset: 0,
              append: false,
              anchorTs: snap.range.cutoffTs,
              silent: wasAutoTick,
            });
          } else {
            setDim(pageToDimState(page, curSort, false));
          }
        };

        syncDim("app", snap.apps, aSort, untrack(appSort), untrack(appSearch), setAppDim);
        syncDim(
          "domain",
          snap.domains,
          dSort,
          untrack(domainSort),
          untrack(domainSearch),
          setDomainDim
        );
        const curProxySort = untrack(proxySort);
        if (curProxySort !== prSort) {
          fetchDimensionPage("proxy", {
            sort: curProxySort,
            offset: 0,
            append: false,
            anchorTs: snap.range.cutoffTs,
            silent: wasAutoTick,
          });
        } else {
          setProxyDim(pageToDimState(snap.proxies, curProxySort, false));
        }
        syncDim("rule", snap.rules, rSort, untrack(ruleSort), untrack(ruleSearch), setRuleDim);

        setQueryError(null);
        setLoading(false);
        setIsAutoTicking(false);
      })
      .catch((err) => {
        if (seq !== mainReqSeq) return;
        setQueryError(formatQueryError(String(err)));
        setLoading(false);
        setIsAutoTicking(false);
      });
  });

  // Fetch single dimension page (for Load More pagination, server-side search, or sort change)
  const fetchDimensionPage = (
    dim: DimensionKind,
    opts: {
      sort: RankSortMode;
      search?: string;
      offset: number;
      append?: boolean;
      anchorTs?: number | null;
      silent?: boolean;
    }
  ) => {
    if (isLiveRingMode()) return;
    if (searchTimers[dim] !== undefined) {
      window.clearTimeout(searchTimers[dim]);
      searchTimers[dim] = undefined;
    }
    const snap = historySnap();
    const seq = ++dimReqSeq[dim];
    const setDim =
      dim === "app"
        ? setAppDim
        : dim === "domain"
        ? setDomainDim
        : dim === "proxy"
        ? setProxyDim
        : setRuleDim;

    if (!opts.silent) {
      setDim((prev) => ({ ...prev, loading: true, sort: opts.sort }));
    }

    void getHistoryDimensionPage({
      intent: rangeIntent(),
      zoom: zoomRange(),
      compare: compareConfig(),
      anchorTs: opts.anchorTs ?? snap?.range.cutoffTs ?? frozenAnchorTs(),
      filter: activeDimensionFilter(),
      dimension: dim,
      domainMode: "root",
      proxyMode: proxyMode(),
      sort: opts.sort,
      search: opts.search?.trim() || undefined,
      offset: opts.offset,
      limit: 100,
    })
      .then((page) => {
        if (seq !== dimReqSeq[dim]) return;
        if (!windowVisible() || activePage() !== "overview") {
          setDim((prev) => ({ ...prev, loading: false }));
          return;
        }
        setDim((prev) => ({
          sort: opts.sort,
          items: opts.append ? [...prev.items, ...page.items] : page.items,
          totalCount: page.totalCount,
          hasMore: page.hasMore,
          other: page.other,
          loading: false,
          serverFiltered: Boolean(opts.search?.trim()),
        }));
      })
      .catch(() => {
        if (seq !== dimReqSeq[dim]) return;
        setDim((prev) => ({ ...prev, loading: false }));
      });
  };

  const handleDimensionSortChange = (dim: DimensionKind, next: RankSortMode) => {
    if (dim === "app") setAppSort(next);
    else if (dim === "domain") setDomainSort(next);
    else if (dim === "proxy") setProxySort(next);
    else setRuleSort(next);

    const search =
      dim === "app" ? appSearch() : dim === "domain" ? domainSearch() : dim === "rule" ? ruleSearch() : "";
    fetchDimensionPage(dim, { sort: next, search, offset: 0, append: false });
  };

  const handleDimensionSearchInput = (dim: "app" | "domain" | "rule", value: string) => {
    if (dim === "app") setAppSearch(value);
    else if (dim === "domain") setDomainSearch(value);
    else setRuleSearch(value);

    if (isLiveRingMode()) return;
    const state = dim === "app" ? appDim() : dim === "domain" ? domainDim() : ruleDim();
    // Local instant filter when entire dimension is already loaded; server-side search when paginated!
    if (!state.hasMore && !state.serverFiltered && state.totalCount <= 100) return;

    if (searchTimers[dim] !== undefined) {
      window.clearTimeout(searchTimers[dim]);
    }
    searchTimers[dim] = window.setTimeout(() => {
      const sort = dim === "app" ? appSort() : dim === "domain" ? domainSort() : ruleSort();
      fetchDimensionPage(dim, { sort, search: value, offset: 0, append: false });
    }, 200);
  };

  // Resolved TrafficFilter for child drill-downs (uses exact active snapshot bounds, never re-clocks!)
  const drilldownContext = createMemo<{ filter: TrafficFilter; halfOpen: boolean }>(() => {
    if (isLiveRingMode()) {
      return { filter: activeLiveTrafficFilter(), halfOpen: false };
    }
    const snap = historySnap();
    const dimFilter = activeDimensionFilter();
    const startTs = snap?.range.effectiveStartTs ?? Math.floor(Date.now() / 1000) - 3600;
    const endTs = snap
      ? snap.range.isFixedHistory
        ? snap.range.effectiveEndTs
        : snap.range.cutoffTs + 1
      : Math.floor(Date.now() / 1000) + 1;
    return {
      filter: { startTs, endTs, ...dimFilter },
      halfOpen: true,
    };
  });

  const [appProcesses] = createResource(
    () => {
      const id = expandedAppId();
      if (id === null) return null;
      const ctx = drilldownContext();
      return { filter: ctx.filter, halfOpen: ctx.halfOpen, appId: id };
    },
    ({ filter, halfOpen, appId }) => getAppProcesses(filter, appId, halfOpen)
  );

  const [domainChildren] = createResource(
    () => {
      const root = expandedRootDomain();
      if (!root) return null;
      const ctx = drilldownContext();
      return { filter: ctx.filter, halfOpen: ctx.halfOpen, root };
    },
    ({ filter, halfOpen, root }) => getDomainChildren(filter, root, halfOpen)
  );

  // Single-source auto-refresh (0% background CPU when hidden; fixed history never auto-refreshes;
  // open ranges with compare ON refresh on minute boundaries; midnight rollover re-resolves open calendar ranges)
  createEffect(() => {
    const fixed =
      isFixedHistoryRange() || (!isLiveRingMode() && Boolean(historySnap()?.range.isFixedHistory));
    if (livePaused() || !windowVisible() || fixed) return;

    const prefSec = appSettings().overviewRefreshSec;
    const live1m = isLiveRingMode() && rollingPreset() === "1m";
    let effectiveSec = live1m ? 1 : prefSec;
    if (!effectiveSec || effectiveSec <= 0) return;

    // Heavy comparison on open ranges updates at minute boundary rather than every 1s
    if (!isLiveRingMode() && compareMode() !== "off") {
      effectiveSec = Math.max(effectiveSec, 60);
    }

    let lastDateStr = formatLocalDateInput(new Date());
    const timer = window.setInterval(() => {
      if (document.hidden || !windowVisible() || loading()) return;
      const todayStr = formatLocalDateInput(new Date());
      if (isOpenCalendarRange() && todayStr !== lastDateStr) {
        lastDateStr = todayStr;
      }
      setIsAutoTicking(true);
      bumpRefresh();
    }, effectiveSec * 1000);

    onCleanup(() => window.clearInterval(timer));
  });

  // Active unified view projections
  const activeSeries = createMemo<[number[], number[], number[]]>(() => {
    if (isLiveRingMode()) {
      return (
        liveSnap()?.series ?? [
          [Math.floor(Date.now() / 1000) - 59, Math.floor(Date.now() / 1000)],
          [0, 0],
          [0, 0],
        ]
      );
    }
    return (
      historySnap()?.series ?? [
        [Math.floor(Date.now() / 1000) - 3600, Math.floor(Date.now() / 1000)],
        [0, 0],
        [0, 0],
      ]
    );
  });

  const activeBucketSec = createMemo(() => {
    if (isLiveRingMode()) return liveSnap()?.bucketSec ?? 1;
    return historySnap()?.range.bucketSec ?? 900;
  });

  const activeBucketEnds = createMemo<number[] | undefined>(() =>
    isLiveRingMode() ? undefined : historySnap()?.bucketEnds
  );

  const activeBucketStates = createMemo<BucketCoverageState[] | undefined>(() =>
    isLiveRingMode() ? undefined : historySnap()?.bucketStates
  );

  const activeBucketReasons = createMemo<(string | null)[] | undefined>(() =>
    isLiveRingMode() ? undefined : historySnap()?.bucketReasons
  );

  const chartCoveredFrom = createMemo(() => {
    if (!isLiveRingMode()) return undefined;
    const d = liveSnap();
    if (d?.bucketSec !== 1 && d?.bucketSec !== 5) return undefined;
    return d.coverage[0]?.startTs ?? null;
  });

  // Bucket inspection effect: fires at most ONE IPC when a valid bucket is locked
  const lockedBucketPreview = createMemo(() => {
    const idx = lockedIndex();
    if (idx === null) return null;
    const series = activeSeries();
    if (idx < 0 || idx >= series[0].length) return null;
    const startTs = series[0][idx];
    const ends = activeBucketEnds();
    const endTs = ends?.[idx] ?? startTs + Math.max(1, activeBucketSec());
    const down = series[1][idx] ?? 0;
    const up = series[2][idx] ?? 0;
    const state: BucketCoverageState =
      activeBucketStates()?.[idx] ??
      (chartCoveredFrom() === null ||
      (chartCoveredFrom() != null && startTs < chartCoveredFrom()!)
        ? "unknown"
        : "collected");
    const reason = activeBucketReasons()?.[idx] ?? null;
    return { idx, startTs, endTs, down, up, state, reason };
  });

  createEffect(() => {
    const preview = lockedBucketPreview();
    if (!preview) {
      setBucketDetail(null);
      setBucketLoading(false);
      setBucketError(null);
      return;
    }

    // Gap with 0 bytes -> show gap reason locally, zero IPC requests!
    if (
      (preview.state === "uncollected" || preview.state === "unknown") &&
      preview.down + preview.up === 0
    ) {
      setBucketDetail(null);
      setBucketLoading(false);
      setBucketError(null);
      return;
    }

    const seq = ++inspectReqSeq;
    setBucketLoading(true);
    setBucketError(null);
    setBucketDetail(null);

    const hSnap = historySnap();
    const lSnap = liveSnap();
    const parentStart = isLiveRingMode()
      ? lSnap?.series[0][0]
      : hSnap?.range.effectiveStartTs;
    const parentEnd = isLiveRingMode()
      ? (lSnap?.series[0][lSnap.series[0].length - 1] ?? preview.endTs) + activeBucketSec()
      : hSnap?.range.effectiveEndTs;

    void inspectTimeBucket({
      startTs: preview.startTs,
      endTs: preview.endTs,
      parentStartTs: parentStart,
      parentEndTs: parentEnd,
      filter: activeDimensionFilter(),
      domainMode: "root",
      proxyMode: proxyMode(),
      preferLiveRing: isLiveRingMode(),
      anchorTs: isLiveRingMode() ? null : hSnap?.range.cutoffTs ?? frozenAnchorTs(),
    })
      .then((detail) => {
        if (seq !== inspectReqSeq) return;
        if (!windowVisible() || activePage() !== "overview") {
          setBucketLoading(false);
          return;
        }
        setBucketDetail(detail);
        setBucketLoading(false);
      })
      .catch((err) => {
        if (seq !== inspectReqSeq) return;
        setBucketError(formatQueryError(String(err)));
        setBucketLoading(false);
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

  const showUserLoading = () => loading() && !isAutoTicking();

  // Scope-aware KPI totals
  const proxyDown = () =>
    isLiveRingMode() ? liveSnap()?.proxyDown ?? 0 : historySnap()?.totals.proxyDown ?? 0;
  const proxyUp = () =>
    isLiveRingMode() ? liveSnap()?.proxyUp ?? 0 : historySnap()?.totals.proxyUp ?? 0;
  const proxyTotal = () => proxyDown() + proxyUp();

  const directDown = () =>
    isLiveRingMode() ? liveSnap()?.directDown ?? 0 : historySnap()?.totals.directDown ?? 0;
  const directUp = () =>
    isLiveRingMode() ? liveSnap()?.directUp ?? 0 : historySnap()?.totals.directUp ?? 0;
  const directTotal = () => directDown() + directUp();

  const rejectTotal = () =>
    isLiveRingMode()
      ? 0
      : (historySnap()?.totals.rejectUp ?? 0) + (historySnap()?.totals.rejectDown ?? 0);

  const grandTotal = () => proxyTotal() + directTotal();
  const totalConns = () =>
    isLiveRingMode() ? liveSnap()?.totalConns ?? 0 : historySnap()?.totals.totalConns ?? 0;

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

  const compareData = createMemo(() => (isLiveRingMode() ? undefined : historySnap()?.compare));
  const compareActiveComparable = createMemo(
    () => Boolean(compareData()?.meta.enabled && compareData()?.meta.comparable)
  );
  const compareThroughNote = createMemo(() => {
    const c = compareData();
    if (!c || !c.meta.comparable) return null;
    if (!c.meta.currentHasPartialTail && !c.meta.shortCompareMonth && !c.meta.boundaryTrimmed) {
      return null;
    }
    const endTs = c.meta.currentComparableEndTs;
    const d = new Date(endTs * 1000);
    const timeStr =
      c.meta.shortCompareMonth
        ? locale() === "zh"
          ? `${d.getMonth() + 1}月${Math.max(1, d.getDate() - 1)}日`
          : `${d.getMonth() + 1}/${Math.max(1, d.getDate() - 1)}`
        : `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
    return `${t("overview.comparedThrough")} ${timeStr}`;
  });

  // Focus active span detection
  const earliestTs = () =>
    isLiveRingMode() ? liveSnap()?.earliestTs : historySnap()?.earliestTs;
  const canFocusActive = createMemo(() => {
    const e = earliestTs();
    const series = activeSeries();
    if (!e || !series[0].length) return false;
    const first = series[0][0];
    const last = series[0][series[0].length - 1];
    const span = last - first;
    if (span < 600) return false;
    return (e - first) / span > 0.45 && last - e >= 60;
  });

  const handleFocusActive = () => {
    const e = earliestTs();
    const series = activeSeries();
    if (!e || !series[0].length) return;
    const last = series[0][series[0].length - 1];
    const pad = Math.max(activeBucketSec(), Math.floor((last - e) * 0.04));
    selectZoomRange(Math.max(series[0][0], e - pad), last + activeBucketSec());
  };

  // Filtered lists for all 4 leaderboards
  const visibleApps = createMemo<DeltaRankItem[]>(() => {
    const list = isLiveRingMode() ? liveItemsToDelta(liveSnap()?.topApps ?? []) : appDim().items;
    if (!isLiveRingMode() && appDim().serverFiltered) return list;
    const q = appSearch().trim().toLowerCase();
    return q ? list.filter((i) => i.name.toLowerCase().includes(q)) : list;
  });

  const visibleDomains = createMemo<DeltaRankItem[]>(() => {
    const list = isLiveRingMode()
      ? liveItemsToDelta(liveSnap()?.topDomains ?? [])
      : domainDim().items;
    if (!isLiveRingMode() && domainDim().serverFiltered) return list;
    const q = domainSearch().trim().toLowerCase();
    return q ? list.filter((i) => i.name.toLowerCase().includes(q)) : list;
  });

  const visibleProxies = createMemo<DeltaRankItem[]>(() =>
    isLiveRingMode() ? liveItemsToDelta(liveSnap()?.topProxies ?? []) : proxyDim().items
  );

  const visibleRules = createMemo<DeltaRankItem[]>(() => {
    const list = isLiveRingMode() ? liveItemsToDelta(liveSnap()?.topRules ?? []) : ruleDim().items;
    if (!isLiveRingMode() && ruleDim().serverFiltered) return list;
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

  const isFixedMode = createMemo(
    () => isFixedHistoryRange() || (!isLiveRingMode() && Boolean(historySnap()?.range.isFixedHistory))
  );

  const isLiveActive = () =>
    !isFixedMode() &&
    !livePaused() &&
    latestTick().connected &&
    (appSettings().overviewRefreshSec > 0 || (isLiveRingMode() && rollingPreset() === "1m"));

  const scopeBadgeText = () => {
    const s = trafficScope();
    if (s === "proxy") return t("scope.proxy");
    if (s === "direct") return t("scope.direct");
    if (s === "proxy_and_direct") return t("scope.proxyAndDirect");
    return t("scope.all");
  };

  // Show unified second strip only when natural/custom range, zoom, compare, filters, billing origin, or coverage notice exist
  const hasCoverageNotice = createMemo(() => {
    if (isLiveRingMode()) return false;
    const cov = historySnap()?.coverage;
    if (!cov) return false;
    return (
      cov.missingSec > 0 ||
      cov.unknownSec > 0 ||
      cov.quality === "estimated" ||
      cov.archivedPrecision !== "exact"
    );
  });

  const showContextStrip = createMemo(
    () =>
      rangeIntent().kind !== "rolling" ||
      zoomRange() !== null ||
      compareMode() !== "off" ||
      chips().length > 0 ||
      trafficScope() === "proxy_and_direct" ||
      overviewOrigin() !== null ||
      hasCoverageNotice()
  );

  const coverageTriggerText = createMemo(() => {
    const cov = historySnap()?.coverage;
    if (!cov) return null;
    if (compactChips()) return t("cov.details");
    const collected = cov.activeSec + cov.estimatedSec + cov.partialSec;
    if (cov.totalSec > 0 && collected < cov.totalSec) {
      return `${t("cov.collectedApprox")} ${formatCoverageDuration(collected, locale())} / ${formatCoverageDuration(cov.totalSec, locale())}`;
    }
    return t("cov.details");
  });

  const displayedChips = createMemo(() => {
    const all = chips();
    if (compactChips() && all.length > 2) return all.slice(0, 2);
    return all;
  });

  const overflowChips = createMemo(() => {
    const all = chips();
    if (compactChips() && all.length > 2) return all.slice(2);
    return [];
  });

  return (
    <div ref={rootRef} class="h-full flex flex-col overflow-hidden">
      {/* Pinned 52px Unified macOS Toolbar */}
      <UnifiedToolbar
        title={t("overview.title")}
        leftExtra={
          <Show
            when={!isFixedMode()}
            fallback={
              <span
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10.5px] font-medium"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-secondary)",
                }}
              >
                {t("time.historyBadge")}
              </span>
            }
          >
            <button
              type="button"
              onClick={() => toggleLivePaused(historySnap()?.range.cutoffTs)}
              title={
                isLiveActive()
                  ? `${t("filter.liveTooltip")} (${
                      isLiveRingMode() && rollingPreset() === "1m"
                        ? "1s"
                        : compareMode() !== "off"
                        ? "60s"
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
              <span>
                {isLiveActive()
                  ? isLiveRingMode()
                    ? "LIVE"
                    : t("time.autoUpdate")
                  : t("conn.paused")}
              </span>
            </button>
          </Show>
        }
        right={
          <>
            <TimeRangePicker
              compact={compactToolbar()}
              open={datePopoverOpen()}
              onOpenChange={setDatePopoverOpen}
            />

            {/* 3-Way Scope Selector: All | Proxy | Direct */}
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
                    data-active={
                      trafficScope() === opt.id ||
                      (opt.id === "all" && trafficScope() === "proxy_and_direct")
                    }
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
              onClick={manualRefresh}
              title={t("filter.refresh")}
              class="macos-icon-btn"
            >
              <RefreshIcon class={`w-3.5 h-3.5 ${showUserLoading() ? "animate-spin" : ""}`} />
            </button>
          </>
        }
      />

      {/* Merged Second-Line Context, Compare, Coverage & Filter Strip */}
      <Show when={showContextStrip()}>
        <div
          class="shrink-0 flex flex-wrap items-center justify-between gap-x-2.5 gap-y-1.5 px-5 py-2 border-b text-[11px]"
          style={{
            background: "var(--surface-subtle)",
            "border-color": "var(--separator)",
          }}
        >
          <div class="flex flex-wrap items-center gap-1.5 min-w-0">
            {/* Return to Billing origin button (Phase 2B shared contract) */}
            <Show when={overviewOrigin()}>
              <button
                type="button"
                onClick={returnFromOverviewOrigin}
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium cursor-pointer transition-colors"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-primary)",
                }}
              >
                <ArrowLeftIcon class="w-3 h-3" />
                <span>{overviewOrigin()?.label ?? t("overview.backToBilling")}</span>
              </button>
            </Show>

            {/* Resolved Date/Time Span Label */}
            <Show when={!isLiveRingMode() && historySnap()}>
              {(snap) => (
                <span
                  class="font-medium tabular-nums mr-0.5"
                  style={{ color: "var(--label-primary)" }}
                >
                  {formatRangeDisplay(
                    snap().range.effectiveStartTs,
                    snap().range.effectiveEndTs,
                    locale()
                  )}
                </span>
              )}
            </Show>

            {/* Clipped-to-now hint */}
            <Show when={!isLiveRingMode() && historySnap()?.range.isClippedToNow}>
              <span
                class="px-1.5 py-0.2 rounded text-[10px]"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-secondary)",
                }}
              >
                {t("time.clippedToNow")}
              </span>
            </Show>

            {/* Zoom Range Tag (Separate from Base Range!) */}
            <Show when={zoomRange()}>
              {(z) => (
                <span
                  class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md tabular-nums font-medium"
                  style={{
                    background: "var(--accent-soft)",
                    color: "var(--accent)",
                  }}
                >
                  <span>
                    {t("filter.zoomRange")}: {formatShortDateTime(z().startTs, locale())} –{" "}
                    {formatShortDateTime(z().endTs, locale())}
                  </span>
                  <button
                    type="button"
                    onClick={resetZoom}
                    title={t("filter.resetZoom")}
                    class="opacity-75 hover:opacity-100 cursor-pointer"
                  >
                    <CloseIcon class="w-2.5 h-2.5" />
                  </button>
                </span>
              )}
            </Show>

            {/* Compare Toggle / Active Compare Pill */}
            <Show when={canCompare()}>
              <Show
                when={compareMode() !== "off"}
                fallback={
                  <button
                    type="button"
                    onClick={() => toggleCompare(true)}
                    class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium cursor-pointer transition-colors hover:opacity-90"
                    style={{
                      background: "var(--surface-control)",
                      color: "var(--label-secondary)",
                    }}
                  >
                    <PlusIcon class="w-2.5 h-2.5" />
                    <span>{t("overview.compareAdd")}</span>
                  </button>
                }
              >
                <span
                  class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md font-medium"
                  style={{
                    background: compareActiveComparable()
                      ? "var(--accent-soft)"
                      : "var(--status-warn-soft)",
                    color: compareActiveComparable()
                      ? "var(--accent)"
                      : "var(--status-warn)",
                  }}
                >
                  <span>
                    {t("time.compare")}{" "}
                    {compareLabelText(compareData()?.meta.compareLabelKind)}
                    <Show
                      when={
                        compareData()?.meta.currentCalendarDays &&
                        compareData()?.meta.compareCalendarDays &&
                        compareData()!.meta.currentCalendarDays !==
                          compareData()!.meta.compareCalendarDays
                      }
                    >
                      {" "}
                      ({compareData()!.meta.currentCalendarDays}
                      {t("overview.daysUnit")} vs {compareData()!.meta.compareCalendarDays}
                      {t("overview.daysUnit")})
                    </Show>
                  </span>
                  <button
                    type="button"
                    onClick={disableCompare}
                    class="opacity-75 hover:opacity-100 cursor-pointer"
                  >
                    <CloseIcon class="w-2.5 h-2.5" />
                  </button>
                </span>
              </Show>
            </Show>

            {/* Compare Suspend Reason */}
            <Show when={compareData() && !compareData()!.meta.comparable && !compareData()!.error}>
              <span class="text-[10.5px]" style={{ color: "var(--status-warn)" }}>
                {suspendReasonText(compareData()!.meta.suspendReason)}
              </span>
            </Show>

            {/* Explicit Proxy+Direct Scope Chip (from 2B billing drill-in) */}
            <Show when={trafficScope() === "proxy_and_direct"}>
              <span
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium"
                style={{
                  background: "var(--accent-soft)",
                  color: "var(--accent)",
                }}
              >
                <span>{t("scope.proxyAndDirect")}</span>
                <button
                  type="button"
                  onClick={() => setTrafficScope("all")}
                  class="opacity-75 hover:opacity-100 cursor-pointer"
                >
                  <CloseIcon class="w-2.5 h-2.5" />
                </button>
              </span>
            </Show>

            {/* Dimension Filter Chips */}
            <For each={displayedChips()}>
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

            {/* Narrow-Window Overflow Chips Menu */}
            <Show when={overflowChips().length > 0}>
              <div class="relative">
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    setMoreChipsOpen(!moreChipsOpen());
                  }}
                  class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium cursor-pointer"
                  style={{
                    background: "var(--surface-control)",
                    color: "var(--label-secondary)",
                  }}
                >
                  <span>
                    {t("overview.moreChips").replace("{n}", String(overflowChips().length))}
                  </span>
                  <ChevronDownIcon class="w-2.5 h-2.5" />
                </button>
                <Show when={moreChipsOpen()}>
                  <div
                    class="macos-context-menu absolute left-0 top-full mt-1 z-40 space-y-1 !p-2"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <For each={overflowChips()}>
                      {(chip) => (
                        <div class="flex items-center justify-between gap-2 px-1.5 py-0.5 text-[11px]">
                          <span class="truncate">{formatChipText(chip)}</span>
                          <button
                            type="button"
                            onClick={() => removeChip(chip)}
                            class="opacity-70 hover:opacity-100 cursor-pointer shrink-0"
                          >
                            <CloseIcon class="w-2.5 h-2.5" />
                          </button>
                        </div>
                      )}
                    </For>
                  </div>
                </Show>
              </div>
            </Show>

            <Show when={chips().length > 0}>
              <button
                type="button"
                onClick={clearAllChips}
                class="text-[11px] font-medium cursor-pointer hover:underline ml-0.5"
                style={{ color: "var(--label-secondary)" }}
              >
                {t("filter.clearAll")}
              </button>
            </Show>
          </div>

          {/* Right: Coverage Summary Trigger */}
          <Show when={!isLiveRingMode() && coverageTriggerText()}>
            {(label) => {
              const cov = () => historySnap()?.coverage;
              const dotColor = () => {
                const c = cov();
                if (!c) return "var(--label-tertiary)";
                if (c.quality === "complete") return "var(--status-ok)";
                if (c.missingSec > 0) return "var(--status-danger)";
                return "var(--status-warn)";
              };
              return (
                <button
                  type="button"
                  onClick={() => setCoverageOpen(!coverageOpen())}
                  class="inline-flex items-center gap-1.5 text-[11px] font-medium cursor-pointer hover:opacity-85 shrink-0 tabular-nums"
                  style={{ color: "var(--label-secondary)" }}
                >
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: dotColor() }}
                  />
                  <span>{label()}</span>
                  <ChevronRightIcon
                    class={`w-2.5 h-2.5 transition-transform duration-150 ${
                      coverageOpen() ? "rotate-90" : ""
                    }`}
                  />
                </button>
              );
            }}
          </Show>
        </div>
      </Show>

      {/* Main Scrollable Content */}
      <div class="flex-1 overflow-y-auto px-5 py-4 space-y-4">
        {/* Expandable Coverage Details Panel */}
        <Show when={coverageOpen() && !isLiveRingMode() && historySnap()}>
          {(snap) => (
            <CoverageDetailsPopover
              current={snap().coverage}
              compare={snap().compare?.coverage}
              compareLabel={compareLabelText(snap().compare?.meta.compareLabelKind)}
              onClose={() => setCoverageOpen(false)}
            />
          )}
        </Show>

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

        <Show when={!isLiveRingMode() && historySnap()?.staleFlushTimeout}>
          <div
            class="flex items-center gap-2 px-3.5 py-2 rounded-lg text-xs border"
            style={{
              background: "var(--status-warn-soft)",
              "border-color": "rgba(199, 119, 0, 0.25)",
              color: "var(--status-warn)",
            }}
          >
            <WarningIcon class="w-3.5 h-3.5 shrink-0" />
            <span>{t("overview.staleFlushWarn")}</span>
          </div>
        </Show>

        <Show when={compareData()?.error}>
          <div
            class="flex items-center justify-between gap-3 px-3.5 py-2 rounded-lg text-xs border"
            style={{
              background: "var(--status-warn-soft)",
              "border-color": "rgba(199, 119, 0, 0.25)",
              color: "var(--status-warn)",
            }}
          >
            <span>
              {t("overview.compareFailed")}: {formatQueryError(compareData()!.error!)}
            </span>
            <button
              type="button"
              onClick={manualRefresh}
              class="px-2.5 py-0.5 rounded-md font-medium cursor-pointer shrink-0"
              style={{ background: "rgba(199, 119, 0, 0.16)" }}
            >
              {t("overview.compareRetry")}
            </button>
          </div>
        </Show>

        <Show when={queryError()}>
          {(err) => (
            <div
              class="flex items-center justify-between gap-3 px-3.5 py-2 rounded-lg text-xs border"
              style={{
                background: "var(--status-danger-soft)",
                "border-color": "rgba(217, 48, 37, 0.25)",
                color: "var(--status-danger)",
              }}
            >
              <span>
                {t("overview.queryFailed")}: {err()}
              </span>
              <button
                type="button"
                onClick={manualRefresh}
                class="px-2.5 py-0.5 rounded-md font-medium cursor-pointer shrink-0"
                style={{ background: "rgba(217, 48, 37, 0.14)" }}
              >
                {t("overview.retry")}
              </button>
            </div>
          )}
        </Show>

        {/* TOP 4 INTERACTIVE KPI CARDS */}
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
            <KpiDeltaRow
              delta={compareData()?.proxyDelta}
              throughNote={compareThroughNote()}
            />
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
            <KpiDeltaRow
              delta={compareData()?.directDelta}
              throughNote={compareThroughNote()}
            />
          </button>

          {/* Card 3: Proxy Share & Grand Total */}
          <button
            type="button"
            onClick={() => setTrafficScope("all")}
            style={{
              "box-shadow":
                trafficScope() === "all" || trafficScope() === "proxy_and_direct"
                  ? "inset 0 0 0 1.5px var(--accent)"
                  : undefined,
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
            <ProxyShareDeltaRow delta={compareData()?.proxyShareDelta} />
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
              {totalConns().toLocaleString()}
            </div>
            <div class="text-[11px] mt-1 flex items-center gap-2 font-medium truncate">
              <span style={{ color: "var(--list-down)" }}>↓ {formatBytes(activeDown())}</span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span style={{ color: "var(--list-up)" }}>↑ {formatBytes(activeUp())}</span>
              <Show when={trafficScope() === "all" && rejectTotal() > 0}>
                <span class="text-[10px]" style={{ color: "var(--label-tertiary)" }}>
                  ({t("overview.inclReject")} {formatCompactBytes(rejectTotal())})
                </span>
              </Show>
            </div>
            <KpiDeltaRow delta={compareData()?.connsDelta} isCount />
          </div>
        </div>

        {/* SMOOTH CURVE TREND CHART CARD WITH GAPS, COVERAGE STRIP & BUCKET INSPECTION */}
        <section
          class={`macos-card px-4 py-3.5 transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          <TimeSeriesChart
            data={activeSeries()}
            bucketEnds={activeBucketEnds()}
            bucketSec={activeBucketSec()}
            coveredFrom={chartCoveredFrom()}
            bucketStates={activeBucketStates()}
            bucketReasons={activeBucketReasons()}
            coverageSummary={isLiveRingMode() ? null : historySnap()?.coverage ?? null}
            compareSeries={compareActiveComparable() ? compareData()?.series ?? null : null}
            compareLabel={compareLabelText(compareData()?.meta.compareLabelKind)}
            showCompareOverlay={showCompareOverlay()}
            canOverlayCompare={Boolean(compareActiveComparable() && compareData()?.series)}
            onToggleCompareOverlay={() => setShowCompareOverlay(!showCompareOverlay())}
            showQuickCompareButton={canCompare() && compareMode() === "off" && !showContextStrip()}
            onQuickCompare={() => toggleCompare(true)}
            coarsenedForBucketCap={
              !isLiveRingMode() && Boolean(historySnap()?.range.coarsenedForBucketCap)
            }
            scaleMode={chartScale()}
            onScaleModeChange={setChartScale}
            isZoomed={zoomRange() !== null}
            canFocusActive={canFocusActive()}
            lockedIndex={lockedIndex()}
            onLockIndex={setLockedIndex}
            onSelectRange={selectZoomRange}
            onResetZoom={resetZoom}
            onFocusActive={handleFocusActive}
            onViewGaps={() => setCoverageOpen(true)}
          />

          <Show when={lockedBucketPreview()}>
            {(preview) => (
              <BucketInspectionBar
                startTs={preview().startTs}
                endTs={preview().endTs}
                previewDown={preview().down}
                previewUp={preview().up}
                previewState={preview().state}
                previewReason={preview().reason}
                loading={bucketLoading()}
                detail={bucketDetail()}
                error={bucketError()}
                onAnalyzeRange={(s, e) => {
                  setLockedIndex(null);
                  selectZoomRange(s, e);
                }}
                onFilterChip={(chip) => toggleChip(chip)}
                onClose={() => setLockedIndex(null)}
              />
            )}
          </Show>
        </section>

        {/* ROW 1: Fixed-Height Scrollable 2-Column Workbench — Applications | Root Domains */}
        <div
          class={`grid grid-cols-1 lg:grid-cols-2 gap-4 transition-opacity duration-150 ${
            showUserLoading() ? "opacity-75" : "opacity-100"
          }`}
        >
          {/* Applications Card */}
          <section class="macos-card overflow-hidden flex flex-col">
            <div
              class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
              style={{ "border-color": "var(--separator)" }}
            >
              <div class="flex items-center gap-2 min-w-0">
                <h2 class="text-[13px] font-semibold tracking-tight truncate">
                  {t("overview.dim.app")}
                </h2>
                <span
                  class="text-[11px] tabular-nums"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {isLiveRingMode() ? visibleApps().length : appDim().totalCount}
                </span>
              </div>
              <div class="flex items-center gap-1.5 shrink-0">
                <Show when={compareActiveComparable()}>
                  <SortToggle
                    sort={appSort()}
                    onChange={(next) => handleDimensionSortChange("app", next)}
                  />
                </Show>
                <div class="relative w-28 sm:w-32">
                  <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
                  <input
                    type="text"
                    value={appSearch()}
                    onInput={(e) => handleDimensionSearchInput("app", e.currentTarget.value)}
                    placeholder={t("overview.searchPlaceholder")}
                    class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
                  />
                </div>
              </div>
            </div>

            <div class="h-[380px] overflow-y-auto no-scrollbar">
              <Show
                when={visibleApps().length > 0}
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
                  <For each={visibleApps()}>
                    {(item, idx) => {
                      const expanded = () => expandedAppId() === item.id;
                      const state = () => chipState("app", item.key);
                      const pct = () =>
                        item.totalBytes > 0 ? Math.min(100, Math.max(1.2, item.share * 100)) : 0;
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
                                <div class="flex items-center justify-between gap-2 text-xs">
                                  <span
                                    class={`font-medium truncate ${
                                      state() === "exclude" ? "line-through opacity-65" : ""
                                    }`}
                                  >
                                    {item.name}
                                  </span>
                                  <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                    <span class="font-semibold text-right min-w-[62px]">
                                      {formatBytes(item.totalBytes)}
                                    </span>
                                    <Show
                                      when={compareActiveComparable()}
                                      fallback={
                                        <span
                                          class="text-[11px] w-[38px] text-right"
                                          style={{ color: "var(--label-tertiary)" }}
                                        >
                                          {(item.share * 100).toFixed(1)}%
                                        </span>
                                      }
                                    >
                                      <div class="min-w-[64px] text-right">
                                        <DeltaPill
                                          delta={item.deltaBytes}
                                          pct={item.deltaPct}
                                          status={item.deltaStatus}
                                          compact
                                        />
                                      </div>
                                    </Show>
                                  </div>
                                </div>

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

                          {/* Decoupled Inline Process Breakdown */}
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

                  {/* Paginated "Other" summary & Load More */}
                  <Show when={!isLiveRingMode() && appDim().other}>
                    {(other) => (
                      <div
                        class="px-3.5 py-2.5 flex items-center justify-between gap-2 text-[11px] tabular-nums"
                        style={{ background: "var(--surface-subtle)" }}
                      >
                        <div class="flex items-center gap-2 min-w-0">
                          <span style={{ color: "var(--label-secondary)" }}>
                            {t("rank.otherItems").replace("{n}", String(other().itemCount))}
                          </span>
                          <span class="font-semibold">{formatBytes(other().totalBytes)}</span>
                          <Show when={other().deltaBytes != null}>
                            <span
                              class="font-medium"
                              style={{
                                color:
                                  other().deltaBytes! > 0
                                    ? "var(--status-warn)"
                                    : other().deltaBytes! < 0
                                    ? "var(--status-ok)"
                                    : "var(--label-tertiary)",
                              }}
                            >
                              {formatSignedCompactBytes(other().deltaBytes!)}
                            </span>
                          </Show>
                        </div>
                        <Show when={appDim().hasMore}>
                          <button
                            type="button"
                            disabled={appDim().loading}
                            onClick={() =>
                              fetchDimensionPage("app", {
                                sort: appSort(),
                                search: appSearch(),
                                offset: appDim().items.length,
                                append: true,
                              })
                            }
                            class="px-2 py-0.5 rounded-md font-medium cursor-pointer shrink-0 disabled:opacity-60"
                            style={{
                              background: "var(--surface-control)",
                              color: "var(--accent)",
                            }}
                          >
                            {appDim().loading ? t("rank.loadingMore") : t("rank.loadMore")}
                          </button>
                        </Show>
                      </div>
                    )}
                  </Show>
                </div>
              </Show>
            </div>
          </section>

          {/* Root Domains Card */}
          <section class="macos-card overflow-hidden flex flex-col">
            <div
              class="px-4 py-2.5 border-b flex items-center justify-between gap-2 shrink-0"
              style={{ "border-color": "var(--separator)" }}
            >
              <div class="flex items-center gap-2 min-w-0">
                <h2 class="text-[13px] font-semibold tracking-tight truncate">
                  {t("overview.dim.domain")}
                </h2>
                <span
                  class="text-[11px] tabular-nums"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {isLiveRingMode() ? visibleDomains().length : domainDim().totalCount}
                </span>
              </div>
              <div class="flex items-center gap-1.5 shrink-0">
                <Show when={compareActiveComparable()}>
                  <SortToggle
                    sort={domainSort()}
                    onChange={(next) => handleDimensionSortChange("domain", next)}
                  />
                </Show>
                <div class="relative w-28 sm:w-32">
                  <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
                  <input
                    type="text"
                    value={domainSearch()}
                    onInput={(e) => handleDimensionSearchInput("domain", e.currentTarget.value)}
                    placeholder={t("overview.searchPlaceholder")}
                    class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
                  />
                </div>
              </div>
            </div>

            <div class="h-[380px] overflow-y-auto no-scrollbar">
              <Show
                when={visibleDomains().length > 0}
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
                  <For each={visibleDomains()}>
                    {(item, idx) => {
                      const expanded = () => expandedRootDomain() === item.key;
                      const state = () => chipState("domain", item.key);
                      const pct = () =>
                        item.totalBytes > 0 ? Math.min(100, Math.max(1.2, item.share * 100)) : 0;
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
                              <div class="flex items-center justify-between gap-2 text-xs">
                                <span
                                  class={`font-medium font-mono text-[11.5px] truncate ${
                                    state() === "exclude" ? "line-through opacity-65" : ""
                                  }`}
                                >
                                  {item.name}
                                </span>
                                <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                  <span class="font-semibold text-right min-w-[62px]">
                                    {formatBytes(item.totalBytes)}
                                  </span>
                                  <Show
                                    when={compareActiveComparable()}
                                    fallback={
                                      <span
                                        class="text-[11px] w-[38px] text-right"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {(item.share * 100).toFixed(1)}%
                                      </span>
                                    }
                                  >
                                    <div class="min-w-[64px] text-right">
                                      <DeltaPill
                                        delta={item.deltaBytes}
                                        pct={item.deltaPct}
                                        status={item.deltaStatus}
                                        compact
                                      />
                                    </div>
                                  </Show>
                                </div>
                              </div>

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

                  {/* Paginated "Other" summary & Load More */}
                  <Show when={!isLiveRingMode() && domainDim().other}>
                    {(other) => (
                      <div
                        class="px-3.5 py-2.5 flex items-center justify-between gap-2 text-[11px] tabular-nums"
                        style={{ background: "var(--surface-subtle)" }}
                      >
                        <div class="flex items-center gap-2 min-w-0">
                          <span style={{ color: "var(--label-secondary)" }}>
                            {t("rank.otherItems").replace("{n}", String(other().itemCount))}
                          </span>
                          <span class="font-semibold">{formatBytes(other().totalBytes)}</span>
                          <Show when={other().deltaBytes != null}>
                            <span
                              class="font-medium"
                              style={{
                                color:
                                  other().deltaBytes! > 0
                                    ? "var(--status-warn)"
                                    : other().deltaBytes! < 0
                                    ? "var(--status-ok)"
                                    : "var(--label-tertiary)",
                              }}
                            >
                              {formatSignedCompactBytes(other().deltaBytes!)}
                            </span>
                          </Show>
                        </div>
                        <Show when={domainDim().hasMore}>
                          <button
                            type="button"
                            disabled={domainDim().loading}
                            onClick={() =>
                              fetchDimensionPage("domain", {
                                sort: domainSort(),
                                search: domainSearch(),
                                offset: domainDim().items.length,
                                append: true,
                              })
                            }
                            class="px-2 py-0.5 rounded-md font-medium cursor-pointer shrink-0 disabled:opacity-60"
                            style={{
                              background: "var(--surface-control)",
                              color: "var(--accent)",
                            }}
                          >
                            {domainDim().loading ? t("rank.loadingMore") : t("rank.loadMore")}
                          </button>
                        </Show>
                      </div>
                    )}
                  </Show>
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
                {isLiveRingMode() ? visibleRules().length : ruleDim().totalCount}
              </span>
            </div>

            <div class="flex items-center gap-2">
              <Show when={compareActiveComparable()}>
                <SortToggle
                  sort={ruleSort()}
                  onChange={(next) => handleDimensionSortChange("rule", next)}
                />
              </Show>
              <div class="relative w-36 sm:w-44">
                <SearchIcon class="w-3 h-3 absolute left-2 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
                <input
                  type="text"
                  value={ruleSearch()}
                  onInput={(e) => handleDimensionSearchInput("rule", e.currentTarget.value)}
                  placeholder={t("overview.searchPlaceholder")}
                  class="macos-input w-full pl-6.5 pr-2 py-1 text-[11px]"
                />
              </div>
            </div>
          </div>

          <div class="h-[310px] flex flex-col overflow-hidden">
            <Show
              when={visibleRules().length > 0}
              fallback={
                <div
                  class="flex-1 flex items-center justify-center text-xs"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("overview.empty")}
                </div>
              }
            >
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

              <div
                class="flex-1 overflow-y-auto no-scrollbar divide-y"
                style={{ "border-color": "var(--separator-subtle)" }}
              >
                <For each={visibleRules()}>
                  {(item, idx) => {
                    const state = () => chipState("rule", item.key);
                    const matchRule = () => isMatchRule(item);
                    const pct = () =>
                      item.totalBytes > 0 ? Math.min(100, Math.max(1.2, item.share * 100)) : 0;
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

                          <div class="col-span-2 flex items-center justify-end gap-1.5 tabular-nums text-[10.5px] font-medium truncate">
                            <span style={{ color: "var(--list-down)" }}>
                              ↓{formatCompactBytes(item.downBytes)}
                            </span>
                            <span style={{ color: "var(--list-up)" }}>
                              ↑{formatCompactBytes(item.upBytes)}
                            </span>
                          </div>

                          <div class="col-span-2 flex items-center justify-end gap-2 tabular-nums">
                            <span class="font-semibold">{formatBytes(item.totalBytes)}</span>
                            <Show
                              when={compareActiveComparable()}
                              fallback={
                                <span
                                  class="text-[11px] w-[38px] text-right"
                                  style={{ color: "var(--label-tertiary)" }}
                                >
                                  {(item.share * 100).toFixed(1)}%
                                </span>
                              }
                            >
                              <DeltaPill
                                delta={item.deltaBytes}
                                pct={item.deltaPct}
                                status={item.deltaStatus}
                                compact
                              />
                            </Show>
                          </div>
                        </div>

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

                <Show when={!isLiveRingMode() && ruleDim().other}>
                  {(other) => (
                    <div
                      class="px-4 py-2 flex items-center justify-between gap-2 text-[11px] tabular-nums"
                      style={{ background: "var(--surface-subtle)" }}
                    >
                      <div class="flex items-center gap-2">
                        <span style={{ color: "var(--label-secondary)" }}>
                          {t("rank.otherItems").replace("{n}", String(other().itemCount))}
                        </span>
                        <span class="font-semibold">{formatBytes(other().totalBytes)}</span>
                        <Show when={other().deltaBytes != null}>
                          <span
                            class="font-medium"
                            style={{
                              color:
                                other().deltaBytes! > 0
                                  ? "var(--status-warn)"
                                  : other().deltaBytes! < 0
                                  ? "var(--status-ok)"
                                  : "var(--label-tertiary)",
                            }}
                          >
                            {formatSignedCompactBytes(other().deltaBytes!)}
                          </span>
                        </Show>
                      </div>
                      <Show when={ruleDim().hasMore}>
                        <button
                          type="button"
                          disabled={ruleDim().loading}
                          onClick={() =>
                            fetchDimensionPage("rule", {
                              sort: ruleSort(),
                              search: ruleSearch(),
                              offset: ruleDim().items.length,
                              append: true,
                            })
                          }
                          class="px-2 py-0.5 rounded-md font-medium cursor-pointer"
                          style={{
                            background: "var(--surface-control)",
                            color: "var(--accent)",
                          }}
                        >
                          {ruleDim().loading ? t("rank.loadingMore") : t("rank.loadMore")}
                        </button>
                      </Show>
                    </div>
                  )}
                </Show>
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
                {isLiveRingMode() ? visibleProxies().length : proxyDim().totalCount}
              </span>
            </div>

            <div class="flex items-center gap-2">
              <Show when={compareActiveComparable()}>
                <SortToggle
                  sort={proxySort()}
                  onChange={(next) => handleDimensionSortChange("proxy", next)}
                />
              </Show>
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
          </div>

          <div class="h-[172px] flex flex-col overflow-hidden">
            <Show
              when={visibleProxies().length > 0}
              fallback={
                <div
                  class="flex-1 flex items-center justify-center text-xs"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("overview.empty")}
                </div>
              }
            >
              <div class="px-3.5 pt-3 pb-2 shrink-0">
                <div
                  class="w-full h-2.5 rounded-full overflow-hidden flex gap-[2px]"
                  style={{ background: "var(--rank-track)" }}
                >
                  <For each={visibleProxies().filter((p) => p.totalBytes > 0)}>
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

              <div class="flex-1 overflow-y-auto no-scrollbar px-3.5 pb-3">
                <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2">
                  <For each={visibleProxies()}>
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
                            <Show
                              when={compareActiveComparable()}
                              fallback={
                                <span
                                  class="text-[11px] tabular-nums shrink-0"
                                  style={{ color: "var(--label-tertiary)" }}
                                >
                                  {(item.share * 100).toFixed(1)}%
                                </span>
                              }
                            >
                              <DeltaPill
                                delta={item.deltaBytes}
                                pct={item.deltaPct}
                                status={item.deltaStatus}
                                compact
                              />
                            </Show>
                          </div>
                          <div class="flex items-center justify-between gap-2 text-[10.5px] tabular-nums">
                            <span class="font-semibold">{formatBytes(item.totalBytes)}</span>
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
                                width: `${
                                  item.totalBytes > 0
                                    ? Math.min(100, Math.max(1.5, item.share * 100))
                                    : 0
                                }%`,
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
