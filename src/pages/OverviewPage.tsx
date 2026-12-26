import {
  createEffect,
  createMemo,
  createResource,
  createSignal,
  For,
  type JSX,
  onCleanup,
  onMount,
  Show,
  untrack,
} from "solid-js";
import { Portal } from "solid-js/web";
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
  ExportIcon,
  FilterIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  WarningIcon,
} from "../components/common/Icons";
import { TimeRangePicker } from "../components/common/TimeRangePicker";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { BucketInspectionBar } from "../components/overview/BucketInspectionBar";
import { CoverageDetailsPanel } from "../components/overview/CoverageDetailsPanel";
import { ExportPreviewModal, type ExportPreviewPayload } from "../components/overview/ExportPreviewModal";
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
  ProtocolFilter,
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
  commandPaletteOpen,
  exportPreviewOpen,
  inspectInConnections,
  latestTick,
  openCommandPalette,
  setExportPreviewOpen,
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
  protocolFilter,
  proxyMode,
  rangeIntent,
  refreshTick,
  removeChip,
  resetZoom,
  returnFromOverviewOrigin,
  rollingPreset,
  selectZoomRange,
  setChartScale,
  setProtocolFilter,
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
  maskAppName,
  maskChipDisplay,
  maskDomain,
  maskProcessName,
  maskProxyGroup,
  maskProxyNode,
  maskRule,
  maskTargetGroups,
} from "../stores/privacyStore";
import { formatCoveragePercent } from "../utils/coverage";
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
  liveSearch: string;
}

interface DimensionListState {
  sort: RankSortMode;
  items: DeltaRankItem[];
  totalCount: number;
  hasMore: boolean;
  other?: RankedDimensionPage["other"];
  loading: boolean;
}

function emptyDimState(sort: RankSortMode = "total"): DimensionListState {
  return {
    sort,
    items: [],
    totalCount: 0,
    hasMore: false,
    other: undefined,
    loading: false,
  };
}

function pageToDimState(page: RankedDimensionPage, sort: RankSortMode): DimensionListState {
  return {
    sort,
    items: page.items,
    totalCount: page.totalCount,
    hasMore: page.hasMore,
    other: page.other,
    loading: false,
  };
}

function liveItemsToDelta(items: RankItem[]): DeltaRankItem[] {
  return items.map((item) => ({
    ...item,
    stableKey: item.key,
    deltaStatus: "off",
  }));
}

function barPctForSort(item: { totalBytes: number; downBytes: number; upBytes: number; share: number }, sort: RankSortMode, metricMax: number): number {
  if (sort === "down") {
    return item.downBytes > 0 && metricMax > 0
      ? Math.min(100, Math.max(1.2, (item.downBytes / metricMax) * 100))
      : 0;
  }
  if (sort === "up") {
    return item.upBytes > 0 && metricMax > 0
      ? Math.min(100, Math.max(1.2, (item.upBytes / metricMax) * 100))
      : 0;
  }
  return item.totalBytes > 0 ? Math.min(100, Math.max(1.2, item.share * 100)) : 0;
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
  const base = `${t(prefixMap[chip.kind])}: ${maskChipDisplay(chip)}`;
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

function KpiDeltaLine(props: { children: JSX.Element; throughNote?: string | null }) {
  return (
    <div class="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-[10.5px] tabular-nums">
      {props.children}
      <Show when={props.throughNote}>
        {(note) => (
          <span class="text-[9.5px] truncate lg:max-xl:basis-full" style={{ color: "var(--label-tertiary)" }}>
            {note()}
          </span>
        )}
      </Show>
    </div>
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
          if (d().deltaPct != null) return formatSignedPct(d().deltaPct!);
          return null;
        };

        return (
          <KpiDeltaLine throughNote={props.throughNote}>
            <span class="font-semibold" style={{ color: color() }}>
              {mainText()}
            </span>
            <Show when={suffixText()}>
              {(suf) => (
                <span
                  class="px-1 rounded text-[9.5px] font-medium"
                  style={{
                    background: d().status === "new" ? "var(--accent-soft)" : "var(--surface-control)",
                    color: d().status === "new" ? "var(--accent)" : "var(--label-secondary)",
                  }}
                >
                  {suf()}
                </span>
              )}
            </Show>
          </KpiDeltaLine>
        );
      }}
    </Show>
  );
}

function ProxyShareDeltaRow(props: { delta?: ProxyShareDeltaDto; throughNote?: string | null }) {
  const pp = createMemo(() => {
    const d = props.delta;
    return d?.deltaPp ?? (d?.comparePct != null ? d.currentPct - d.comparePct : null);
  });
  return (
    <Show when={props.delta && props.delta.status !== "off"}>
      <KpiDeltaLine throughNote={props.throughNote}>
        <Show
          when={pp() != null}
          fallback={
            <span class="text-[10px] font-medium" style={{ color: "var(--label-tertiary)" }}>
              {props.delta?.status === "unchanged" ? t("delta.unchanged") : t("delta.uncomparable")}
            </span>
          }
        >
          <span
            class="font-semibold"
            style={{
              color: pp()! > 0 ? "var(--accent)" : pp()! < 0 ? "var(--label-secondary)" : "var(--label-tertiary)",
            }}
          >
            {formatSignedPp(pp()!, locale())}
          </span>
        </Show>
      </KpiDeltaLine>
    </Show>
  );
}

function SortToggle(props: {
  sort: RankSortMode;
  canDelta: boolean;
  onChange: (next: RankSortMode) => void;
}) {
  const isDelta = () => props.sort === "delta_desc" || props.sort === "delta_asc";
  return (
    <div class="macos-segmented shrink-0">
      <button
        type="button"
        data-active={props.sort === "total"}
        onClick={() => props.onChange("total")}
        title={t("rank.sortTotal")}
        class="macos-segmented-btn !py-0.5 !px-1.5 !text-[10.5px]"
      >
        {t("rank.sortTotalShort")}
      </button>
      <button
        type="button"
        data-active={props.sort === "down"}
        onClick={() => props.onChange("down")}
        title={t("rank.sortDown")}
        class="macos-segmented-btn !py-0.5 !px-1.5 !text-[10.5px]"
      >
        ↓
      </button>
      <button
        type="button"
        data-active={props.sort === "up"}
        onClick={() => props.onChange("up")}
        title={t("rank.sortUp")}
        class="macos-segmented-btn !py-0.5 !px-1.5 !text-[10.5px]"
      >
        ↑
      </button>
      <Show when={props.canDelta}>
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
      </Show>
    </div>
  );
}

export function OverviewPage() {
  let rootRef: HTMLDivElement | undefined;
  let mainScrollRef: HTMLDivElement | undefined;
  let filterTriggerRef: HTMLDivElement | undefined;
  let filterPopoverRef: HTMLDivElement | undefined;

  const [contentWidth, setContentWidth] = createSignal(900);
  const [isAutoTicking, setIsAutoTicking] = createSignal(false);
  const [timePopoverOpen, setTimePopoverOpen] = createSignal(false);
  const [filterPopoverOpen, setFilterPopoverOpen] = createSignal(false);
  const [filterPopoverPos, setFilterPopoverPos] = createSignal({ top: 58, left: 0 });

  const updateFilterPopoverPos = () => {
    const rect = filterTriggerRef?.getBoundingClientRect();
    if (!rect) return;
    const width = 252;
    const margin = 12;
    const left = Math.max(
      margin,
      Math.min(rect.right - width, window.innerWidth - width - margin)
    );
    setFilterPopoverPos({ top: rect.bottom + 6, left });
  };
  const [coverageOpen, setCoverageOpen] = createSignal(false);
  const [moreChipsOpen, setMoreChipsOpen] = createSignal(false);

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

  // Locked chart bucket inspection state (anchored by bucket startTs so cursor tracks live shifts)
  const [lockedStartTs, setLockedStartTs] = createSignal<number | null>(null);
  const [bucketDetail, setBucketDetail] = createSignal<BucketInspectionDto | null>(null);
  const [bucketLoading, setBucketLoading] = createSignal(false);
  const [bucketError, setBucketError] = createSignal<string | null>(null);

  let mainReqSeq = 0;
  let inspectReqSeq = 0;
  let lastInspectedIdentity = "";
  let lastInspectedBytes = "";
  let pendingRefreshOnShow = false;
  const dimReqSeq: Record<DimensionKind, number> = { app: 0, domain: 0, proxy: 0, rule: 0 };

  const compactTime = createMemo(
    () => contentWidth() < (locale() === "en" ? 820 : 860)
  );
  const compactControls = createMemo(
    () => contentWidth() < (locale() === "en" ? 620 : 640)
  );
  const compactChips = createMemo(() => contentWidth() < 740);

  onMount(() => {
    const closeMenu = () => {
      setCtxMenu(null);
      setMoreChipsOpen(false);
    };
    const onDocMouseDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        filterPopoverOpen() &&
        !filterTriggerRef?.contains(target) &&
        !filterPopoverRef?.contains(target)
      ) {
        setFilterPopoverOpen(false);
      }
    };
    window.addEventListener("click", closeMenu);
    window.addEventListener("mousedown", onDocMouseDown);
    window.addEventListener("scroll", closeMenu, true);

    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w) setContentWidth(Math.floor(w));
    });
    if (rootRef) ro.observe(rootRef);

    // Unified Esc priority hierarchy: modals -> popovers -> locked bucket -> zoom -> dimension chips
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || activePage() !== "overview") return;
      if (commandPaletteOpen() || exportPreviewOpen()) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      const editingInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
      if (editingInput) return;

      if (ctxMenu() || timePopoverOpen() || filterPopoverOpen() || moreChipsOpen()) {
        e.preventDefault();
        setCtxMenu(null);
        setTimePopoverOpen(false);
        setFilterPopoverOpen(false);
        setMoreChipsOpen(false);
        return;
      }
      if (coverageOpen()) {
        e.preventDefault();
        setCoverageOpen(false);
        return;
      }
      if (lockedStartTs() !== null) {
        e.preventDefault();
        setLockedStartTs(null);
        return;
      }
      if (zoomRange() !== null) {
        e.preventDefault();
        resetZoom();
        return;
      }
      if (
        chips().length > 0 ||
        protocolFilter() !== "all" ||
        trafficScope() === "proxy_and_direct"
      ) {
        e.preventDefault();
        clearAllChips();
      }
    };
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      window.removeEventListener("click", closeMenu);
      window.removeEventListener("mousedown", onDocMouseDown);
      window.removeEventListener("scroll", closeMenu, true);
      window.removeEventListener("keydown", onKeyDown);
      ro.disconnect();
    });
  });

  createEffect(() => {
    if (!filterPopoverOpen()) return;
    updateFilterPopoverPos();
    const onResize = () => updateFilterPopoverPos();
    window.addEventListener("resize", onResize);
    onCleanup(() => window.removeEventListener("resize", onResize));
  });

  // Reset locked point & coverage popover when changing range
  createEffect(() => {
    void rangeIntent();
    void zoomRange();
    lastInspectedIdentity = "";
    lastInspectedBytes = "";
    setLockedStartTs(null);
    setBucketDetail(null);
    setBucketError(null);
    setCoverageOpen(false);
  });

  createEffect(() => {
    if (compareMode() === "off") {
      if (appSort() === "delta_desc" || appSort() === "delta_asc") setAppSort("total");
      if (domainSort() === "delta_desc" || domainSort() === "delta_asc") setDomainSort("total");
      if (proxySort() === "delta_desc" || proxySort() === "delta_asc") setProxySort("total");
      if (ruleSort() === "delta_desc" || ruleSort() === "delta_asc") setRuleSort("total");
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
      const filter = {
        ...activeLiveTrafficFilter(),
        sorts: { app: appSort(), domain: domainSort(), proxy: proxySort(), rule: ruleSort() },
      };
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
          dim: DimensionKind,
          page: RankedDimensionPage,
          sentSort: RankSortMode,
          curSort: RankSortMode,
          setDim: typeof setAppDim
        ) => {
          // Even if the sort changed mid-flight, never keep rows from the previous filter.
          setDim(pageToDimState(page, sentSort));
          if (curSort !== sentSort) {
            fetchDimensionPage(dim, {
              sort: curSort,
              offset: 0,
              append: false,
              anchorTs: snap.range.cutoffTs,
              silent: wasAutoTick,
            });
          }
        };

        syncDim("app", snap.apps, aSort, untrack(appSort), setAppDim);
        syncDim("domain", snap.domains, dSort, untrack(domainSort), setDomainDim);
        syncDim("proxy", snap.proxies, prSort, untrack(proxySort), setProxyDim);
        syncDim("rule", snap.rules, rSort, untrack(ruleSort), setRuleDim);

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

  // Fetch single dimension page (for Load More pagination or sort change)
  const fetchDimensionPage = (
    dim: DimensionKind,
    opts: {
      sort: RankSortMode;
      offset: number;
      append?: boolean;
      anchorTs?: number | null;
      silent?: boolean;
    }
  ) => {
    if (isLiveRingMode() || (opts.append && loading())) return;
    const snap = historySnap();
    const parentSeq = mainReqSeq;
    const seq = ++dimReqSeq[dim];
    const isCurrent = () =>
      parentSeq === mainReqSeq && seq === dimReqSeq[dim] && snap === historySnap();
    const setDim =
      dim === "app"
        ? setAppDim
        : dim === "domain"
        ? setDomainDim
        : dim === "proxy"
        ? setProxyDim
        : setRuleDim;

    if (!opts.silent) {
      setDim((prev) => ({ ...prev, loading: true }));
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
      offset: opts.offset,
      limit: 100,
    })
      .then((page) => {
        if (!isCurrent()) return;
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
        }));
      })
      .catch((err) => {
        if (!isCurrent()) return;
        setDim((prev) => ({ ...prev, loading: false }));
        setQueryError(formatQueryError(String(err)));
      });
  };

  const handleDimensionSortChange = (dim: DimensionKind, next: RankSortMode) => {
    if (dim === "app") setAppSort(next);
    else if (dim === "domain") setDomainSort(next);
    else if (dim === "proxy") setProxySort(next);
    else setRuleSort(next);

    if (isLiveRingMode() || loading()) return;
    fetchDimensionPage(dim, { sort: next, offset: 0, append: false });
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
      if (id === null || (!isLiveRingMode() && historySnap()?.range.dataTier === "day")) return null;
      const ctx = drilldownContext();
      return { filter: { ...ctx.filter, sorts: { app: appSort() } }, halfOpen: ctx.halfOpen, appId: id };
    },
    ({ filter, halfOpen, appId }) => getAppProcesses(filter, appId, halfOpen)
  );

  const [domainChildren] = createResource(
    () => {
      const root = expandedRootDomain();
      if (!root) return null;
      const ctx = drilldownContext();
      return { filter: { ...ctx.filter, sorts: { domain: domainSort() } }, halfOpen: ctx.halfOpen, root };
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

  // Dynamically map locked timestamp -> current array index so the vertical bar tracks live curve shifts
  const lockedIndex = createMemo<number | null>(() => {
    const ts = lockedStartTs();
    if (ts === null) return null;
    const series = activeSeries();
    if (!series || series[0].length === 0) return null;
    const idx = series[0].indexOf(ts);
    return idx >= 0 ? idx : null;
  });

  // Automatically release lock when the locked bucket scrolls off the left edge of the active window
  createEffect(() => {
    const ts = lockedStartTs();
    if (ts === null) return;
    const series = activeSeries();
    if (series[0].length > 0 && series[0].indexOf(ts) === -1) {
      setLockedStartTs(null);
    }
  });

  const handleLockIndex = (idx: number | null) => {
    if (idx === null) {
      setLockedStartTs(null);
      return;
    }
    const series = activeSeries();
    const ts = series[0][idx];
    setLockedStartTs(ts !== undefined ? ts : null);
  };

  // Bucket inspection preview derived from dynamic lockedIndex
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

  // Inspect locked bucket without redundant IPCs or flickering across background live ticks
  createEffect(() => {
    const preview = lockedBucketPreview();
    const filter = activeDimensionFilter();
    const pMode = proxyMode();
    const live = isLiveRingMode();

    if (!preview) {
      lastInspectedIdentity = "";
      lastInspectedBytes = "";
      inspectReqSeq++;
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
      lastInspectedIdentity = "";
      lastInspectedBytes = "";
      inspectReqSeq++;
      setBucketDetail(null);
      setBucketLoading(false);
      setBucketError(null);
      return;
    }

    const identity = `${live ? "L" : "H"}|${preview.startTs}|${preview.endTs}|${pMode}|${JSON.stringify(filter)}`;
    const bytesSig = `${preview.down}|${preview.up}`;
    const sameBucket = identity === lastInspectedIdentity;

    // Historical bucket whose traffic did not change on background tick -> keep existing detail intact
    if (sameBucket && bytesSig === lastInspectedBytes) {
      return;
    }

    lastInspectedIdentity = identity;
    lastInspectedBytes = bytesSig;

    const seq = ++inspectReqSeq;
    if (!sameBucket) {
      setBucketLoading(true);
      setBucketError(null);
      setBucketDetail(null);
    }

    const hSnap = untrack(historySnap);
    const lSnap = untrack(liveSnap);
    const parentStart = live
      ? lSnap?.series[0][0]
      : hSnap?.range.effectiveStartTs;
    const parentEnd = live
      ? (lSnap?.series[0][lSnap.series[0].length - 1] ?? preview.endTs) + untrack(activeBucketSec)
      : hSnap?.range.effectiveEndTs;

    void inspectTimeBucket({
      startTs: preview.startTs,
      endTs: preview.endTs,
      parentStartTs: parentStart,
      parentEndTs: parentEnd,
      filter,
      domainMode: "root",
      proxyMode: pMode,
      preferLiveRing: live || hSnap?.range.dataTier === "second",
      anchorTs: live ? null : hSnap?.range.cutoffTs ?? untrack(frozenAnchorTs),
    })
      .then((detail) => {
        if (seq !== inspectReqSeq) return;
        if (!windowVisible() || activePage() !== "overview") {
          setBucketLoading(false);
          return;
        }
        setBucketDetail(detail);
        setBucketError(null);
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
    const x = Math.min(e.clientX, window.innerWidth - 208);
    const y = Math.min(e.clientY, window.innerHeight - 190);
    setCtxMenu({ x, y, chip, canExclude, liveSearch });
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

  // Sorted lists for all 4 leaderboards
  const visibleApps = createMemo<DeltaRankItem[]>(() =>
    isLiveRingMode()
      ? liveItemsToDelta(liveSnap()?.topApps ?? [])
      : appDim().items
  );

  const visibleDomains = createMemo<DeltaRankItem[]>(() =>
    isLiveRingMode()
      ? liveItemsToDelta(liveSnap()?.topDomains ?? [])
      : domainDim().items
  );

  const visibleProxies = createMemo<DeltaRankItem[]>(() =>
    isLiveRingMode()
      ? liveItemsToDelta(liveSnap()?.topProxies ?? [])
      : proxyDim().items
  );

  const visibleRules = createMemo<DeltaRankItem[]>(() =>
    isLiveRingMode()
      ? liveItemsToDelta(liveSnap()?.topRules ?? [])
      : ruleDim().items
  );

  const sortedAppProcesses = createMemo(() =>
    appProcesses.latest ?? []
  );
  const sortedDomainChildren = createMemo(() =>
    domainChildren.latest ?? []
  );

  const isDayTier = createMemo(
    () => !isLiveRingMode() && historySnap()?.range.dataTier === "day"
  );

  // Auto-collapse expanded app processes when entering Day tier (where process details are archived)
  createEffect(() => {
    if (isDayTier() && expandedAppId() !== null) {
      setExpandedAppId(null);
    }
  });

  const appMetricMax = createMemo(() => {
    const s = appSort();
    return visibleApps().reduce(
      (max, it) => Math.max(max, s === "down" ? it.downBytes : s === "up" ? it.upBytes : it.totalBytes),
      0
    );
  });
  const domainMetricMax = createMemo(() => {
    const s = domainSort();
    return visibleDomains().reduce(
      (max, it) => Math.max(max, s === "down" ? it.downBytes : s === "up" ? it.upBytes : it.totalBytes),
      0
    );
  });
  const ruleMetricMax = createMemo(() => {
    const s = ruleSort();
    return visibleRules().reduce(
      (max, it) => Math.max(max, s === "down" ? it.downBytes : s === "up" ? it.upBytes : it.totalBytes),
      0
    );
  });
  const proxyMetricMax = createMemo(() => {
    const s = proxySort();
    return visibleProxies().reduce(
      (max, it) => Math.max(max, s === "down" ? it.downBytes : s === "up" ? it.upBytes : it.totalBytes),
      0
    );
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

  const hasCustomFilter = createMemo(
    () => trafficScope() !== "proxy" || protocolFilter() !== "all"
  );

  const filterSummaryLabel = createMemo(() => {
    if (!hasCustomFilter()) return t("filter.activeFilters");
    const parts: string[] = [];
    if (trafficScope() !== "proxy" || protocolFilter() !== "all") {
      parts.push(scopeBadgeText());
    }
    if (protocolFilter() !== "all") {
      parts.push(protocolFilter().toUpperCase());
    }
    return parts.join(" · ");
  });

  // Show unified second strip only when non-rolling range, zoom, compare, filters, billing origin, or coverage notice exist
  const hasCoverageNotice = createMemo(() => {
    if (isLiveRingMode()) return false;
    const cov = historySnap()?.coverage;
    if (!cov) return false;
    return cov.missingSec + cov.unknownSec > 0 || cov.archivedPrecision !== "exact";
  });

  const showContextStrip = createMemo(
    () =>
      rangeIntent().kind !== "rolling" ||
      zoomRange() !== null ||
      compareMode() !== "off" ||
      chips().length > 0 ||
      protocolFilter() !== "all" ||
      trafficScope() === "proxy_and_direct" ||
      overviewOrigin() !== null ||
      hasCoverageNotice()
  );

  const exportRangeLabel = createMemo(() => {
    if (!isLiveRingMode() && historySnap()) {
      const r = historySnap()!.range;
      return formatRangeDisplay(r.effectiveStartTs, r.effectiveEndTs, locale());
    }
    const preset = rollingPreset();
    return preset ? t(`time.${preset}` as I18nKey) : t("overview.title");
  });

  const canExport = createMemo(() => {
    if (loading() || queryError() || pendingRefreshOnShow) return false;
    if (isLiveRingMode()) return !!liveSnap();
    return !!historySnap() && appDim().sort === appSort() && domainDim().sort === domainSort()
      && proxyDim().sort === proxySort() && ruleDim().sort === ruleSort();
  });

  // A command-palette request may arrive before the first snapshot. Freeze the
  // first matching result for the lifetime of this preview, including its filters.
  const exportPayload = createMemo<ExportPreviewPayload | null>((previous) => {
    if (!exportPreviewOpen()) return null;
    if (previous) return previous;
    if (!canExport()) return null;
    return {
      rangeLabel: exportRangeLabel(),
      scope: trafficScope(),
      protocol: protocolFilter(),
      chips: chips(),
      proxyDown: proxyDown(),
      proxyUp: proxyUp(),
      directDown: directDown(),
      directUp: directUp(),
      totalConns: totalConns(),
      apps: visibleApps(),
      domains: visibleDomains(),
      proxies: visibleProxies(),
      proxyMode: proxyMode(),
      rules: visibleRules(),
    };
  }, null);
  createEffect(() => {
    if (exportPreviewOpen() && !exportPayload() && queryError()) setExportPreviewOpen(false);
  });
  onCleanup(() => setExportPreviewOpen(false));

  const isCoveragePanelVisible = createMemo(
    () => coverageOpen() && !isLiveRingMode() && Boolean(historySnap())
  );

  const toggleCoveragePanel = () => {
    const next = !coverageOpen();
    setCoverageOpen(next);
    if (next && mainScrollRef && mainScrollRef.scrollTop > 0) {
      mainScrollRef.scrollTo({ top: 0, behavior: "smooth" });
    }
  };

  const coverageTriggerText = createMemo(() => {
    const cov = historySnap()?.coverage;
    if (!cov) return null;
    if (compactChips()) return t("cov.details");
    const collected = cov.activeSec + cov.estimatedSec + cov.partialSec;
    const uncollected = cov.missingSec + cov.unknownSec;
    if (cov.totalSec > 0 && uncollected > 0) {
      const collectedStr = formatCoverageDuration(collected, locale());
      const totalStr = formatCoverageDuration(cov.totalSec, locale());
      if (collectedStr === totalStr) {
        const pct = formatCoveragePercent(collected, cov.totalSec);
        const uncollectedLabel = t("cov.uncollectedShort").replace(
          "{dur}",
          formatCoverageDuration(uncollected, locale())
        );
        return `${t("cov.collectedPrefix")} ${pct} · ${uncollectedLabel}`;
      }
      return `${t("cov.collectedPrefix")} ${collectedStr} / ${totalStr}`;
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
            {/* 1. Time Window Selector (5 rolling presets + custom/calendar popover) */}
            <TimeRangePicker
              compact={compactTime()}
              open={timePopoverOpen()}
              onOpenChange={(open) => {
                setTimePopoverOpen(open);
                if (open) setFilterPopoverOpen(false);
              }}
            />

            {/* 2. Quick Search (⌘K, migrated from sidebar) */}
            <Show
              when={!compactControls()}
              fallback={
                <button
                  type="button"
                  onClick={openCommandPalette}
                  title={t("overview.searchButtonTooltip")}
                  class="macos-icon-btn"
                >
                  <SearchIcon class="w-3.5 h-3.5" />
                </button>
              }
            >
              <button
                type="button"
                onClick={openCommandPalette}
                title={t("overview.searchButtonTooltip")}
                class="inline-flex items-center gap-2 px-2.5 py-[4px] rounded-[8px] border text-[11.5px] cursor-pointer transition-colors hover:opacity-90 whitespace-nowrap"
                style={{
                  background: "var(--surface-control)",
                  "border-color": "var(--separator)",
                  color: "var(--label-secondary)",
                }}
              >
                <span class="inline-flex items-center gap-1.5">
                  <SearchIcon class="w-3.5 h-3.5 opacity-75" />
                  <span>{t("overview.searchButton")}</span>
                </span>
                <kbd
                  class="px-1 py-0.2 rounded text-[9.5px] font-mono shrink-0"
                  style={{
                    background: "var(--surface-elevated)",
                    color: "var(--label-tertiary)",
                  }}
                >
                  ⌘K
                </kbd>
              </button>
            </Show>

            {/* 3. Unified Traffic Scope & Protocol Filter Popover */}
            <div ref={filterTriggerRef} class="relative inline-flex items-center">
              <Show
                when={!compactControls()}
                fallback={
                  <button
                    type="button"
                    onClick={() => {
                      const next = !filterPopoverOpen();
                      if (next) updateFilterPopoverPos();
                      setFilterPopoverOpen(next);
                      if (next) setTimePopoverOpen(false);
                    }}
                    title={`${t("filter.popoverTitle")}: ${scopeBadgeText()} · ${
                      protocolFilter() === "all"
                        ? t("protocol.allShort")
                        : protocolFilter().toUpperCase()
                    }`}
                    data-active={hasCustomFilter() || filterPopoverOpen()}
                    class="macos-icon-btn relative"
                  >
                    <FilterIcon class="w-3.5 h-3.5" />
                    <Show when={hasCustomFilter()}>
                      <span
                        class="absolute top-1 right-1 w-1.5 h-1.5 rounded-full"
                        style={{ background: "var(--accent)" }}
                      />
                    </Show>
                  </button>
                }
              >
                <button
                  type="button"
                  onClick={() => {
                    const next = !filterPopoverOpen();
                    if (next) updateFilterPopoverPos();
                    setFilterPopoverOpen(next);
                    if (next) setTimePopoverOpen(false);
                  }}
                  title={t("filter.popoverTitle")}
                  class="inline-flex items-center gap-1.5 px-2.5 py-[4px] rounded-[8px] border text-[11.5px] font-medium cursor-pointer transition-colors whitespace-nowrap"
                  style={{
                    background:
                      hasCustomFilter() || filterPopoverOpen()
                        ? "var(--accent-soft)"
                        : "var(--surface-control)",
                    "border-color":
                      hasCustomFilter() || filterPopoverOpen()
                        ? "var(--accent-border)"
                        : "var(--separator)",
                    color:
                      hasCustomFilter() || filterPopoverOpen()
                        ? "var(--accent)"
                        : "var(--label-secondary)",
                  }}
                >
                  <FilterIcon class="w-3.5 h-3.5 opacity-85" />
                  <span>{filterSummaryLabel()}</span>
                  <ChevronDownIcon
                    class={`w-3 h-3 opacity-75 transition-transform duration-150 ${
                      filterPopoverOpen() ? "rotate-180" : ""
                    }`}
                  />
                </button>
              </Show>

              <Show when={filterPopoverOpen()}>
                <Portal>
                  <div
                    ref={filterPopoverRef}
                    class="macos-context-menu !w-[252px] !p-3 space-y-3 text-xs"
                    style={{
                      position: "fixed",
                      top: `${filterPopoverPos().top}px`,
                      left: `${filterPopoverPos().left}px`,
                      "z-index": 40,
                    }}
                    onClick={(e) => e.stopPropagation()}
                  >
                    {/* Scope Selector */}
                    <div class="space-y-1.5">
                      <div class="flex items-center justify-between gap-2">
                        <span
                          class="text-[10.5px] font-medium"
                          style={{ color: "var(--label-secondary)" }}
                        >
                          {t("filter.scopeLabel")}
                        </span>
                        <Show when={hasCustomFilter()}>
                          <button
                            type="button"
                            onClick={() => {
                              setTrafficScope("proxy");
                              setProtocolFilter("all");
                            }}
                            class="text-[10.5px] font-medium cursor-pointer hover:underline"
                            style={{ color: "var(--accent)" }}
                          >
                            {t("filter.resetDefault")}
                          </button>
                        </Show>
                      </div>
                      <div class="macos-segmented w-full grid grid-cols-3">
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
                              class="macos-segmented-btn text-center"
                            >
                              {t(opt.key)}
                            </button>
                          )}
                        </For>
                      </div>
                    </div>

                    {/* Protocol Selector */}
                    <div class="space-y-1.5">
                      <div
                        class="text-[10.5px] font-medium"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("filter.protocolLabel")}
                      </div>
                      <div class="macos-segmented w-full grid grid-cols-3">
                        <For
                          each={[
                            { id: "all" as ProtocolFilter, label: t("protocol.allShort") },
                            { id: "tcp" as ProtocolFilter, label: "TCP" },
                            { id: "udp" as ProtocolFilter, label: "UDP" },
                          ]}
                        >
                          {(opt) => (
                            <button
                              type="button"
                              data-active={protocolFilter() === opt.id}
                              onClick={() => setProtocolFilter(opt.id)}
                              class="macos-segmented-btn text-center"
                            >
                              {opt.label}
                            </button>
                          )}
                        </For>
                      </div>
                    </div>
                  </div>
                </Portal>
              </Show>
            </div>

            {/* 4. Actions: Export & Refresh */}
            <div class="inline-flex items-center gap-1 shrink-0">
              <button
                type="button"
                disabled={!canExport()}
                onClick={() => setExportPreviewOpen(true)}
                title={t("export.buttonTooltip")}
                class="macos-icon-btn"
              >
                <ExportIcon class="w-3.5 h-3.5" />
              </button>

              <button
                type="button"
                onClick={manualRefresh}
                title={t("filter.refresh")}
                class="macos-icon-btn"
              >
                <RefreshIcon class={`w-3.5 h-3.5 ${showUserLoading() ? "animate-spin" : ""}`} />
              </button>
            </div>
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

            {/* Protocol Filter Chip */}
            <Show when={protocolFilter() !== "all"}>
              <span
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md font-medium"
                style={{
                  background: "var(--accent-soft)",
                  color: "var(--accent)",
                }}
              >
                <span>
                  {t("filter.protocolLabel")}: {protocolFilter().toUpperCase()}
                </span>
                <button
                  type="button"
                  onClick={() => setProtocolFilter("all")}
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

            <Show when={chips().length > 0 || protocolFilter() !== "all"}>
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

          {/* Right: Binary Coverage Summary Trigger (Green = All Collected / Yellow = Has Uncollected) */}
          <Show when={!isLiveRingMode() && coverageTriggerText()}>
            {(label) => {
              const cov = () => historySnap()?.coverage;
              const dotColor = () => {
                const c = cov();
                if (!c) return "var(--label-tertiary)";
                return c.missingSec + c.unknownSec > 0
                  ? "var(--status-warn)"
                  : "var(--status-ok)";
              };
              return (
                <button
                  type="button"
                  aria-expanded={coverageOpen()}
                  onClick={toggleCoveragePanel}
                  class="inline-flex items-center gap-1.5 px-2 py-0.5 -mr-1 rounded-md text-[11px] font-medium cursor-pointer shrink-0 tabular-nums transition-colors hover:bg-black/[0.045] dark:hover:bg-white/[0.06]"
                  style={{
                    background: coverageOpen() ? "var(--surface-control)" : undefined,
                    color: coverageOpen() ? "var(--label-primary)" : "var(--label-secondary)",
                  }}
                >
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: dotColor() }}
                  />
                  <span>{label()}</span>
                  <ChevronDownIcon
                    class={`w-3 h-3 opacity-75 transition-transform duration-200 ${
                      coverageOpen() ? "rotate-180" : ""
                    }`}
                  />
                </button>
              );
            }}
          </Show>
        </div>
      </Show>

      {/* Main Scrollable Content */}
      <div ref={mainScrollRef} class="flex-1 overflow-y-auto px-5 py-4">
        {/* Inline Expandable Coverage Details Panel */}
        <div
          class="coverage-disclosure"
          data-open={isCoveragePanelVisible()}
          aria-hidden={!isCoveragePanelVisible()}
        >
          <div class="overflow-hidden">
            <Show when={!isLiveRingMode() && historySnap()}>
              {(snap) => (
                <CoverageDetailsPanel
                  current={snap().coverage}
                  compare={snap().compare?.coverage}
                  compareLabel={compareLabelText(snap().compare?.meta.compareLabelKind)}
                />
              )}
            </Show>
          </div>
        </div>

        <div class="space-y-4">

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
            class="macos-card flex flex-col text-left p-3.5 cursor-pointer transition-all hover:opacity-100"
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
            class="macos-card flex flex-col text-left p-3.5 cursor-pointer transition-all hover:opacity-100"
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
            class="macos-card flex flex-col text-left p-3.5 cursor-pointer transition-all"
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
            <div class="mt-1 flex h-[1lh] items-center text-[11px]">
              <div
                class="w-full h-1.5 rounded-full overflow-hidden"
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
            </div>
            <ProxyShareDeltaRow
              delta={compareData()?.proxyShareDelta}
              throughNote={compareThroughNote()}
            />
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
            <KpiDeltaRow
              delta={compareData()?.connsDelta}
              throughNote={compareThroughNote()}
              isCount
            />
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
            coverageRange={isLiveRingMode() ? undefined : historySnap()?.range}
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
            onLockIndex={handleLockIndex}
            onSelectRange={selectZoomRange}
            onResetZoom={resetZoom}
            onFocusActive={handleFocusActive}
            coverageOpen={coverageOpen()}
            onViewGaps={!isLiveRingMode() && historySnap() ? toggleCoveragePanel : undefined}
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
                  setLockedStartTs(null);
                  selectZoomRange(s, e);
                }}
                onFilterChip={(chip) => toggleChip(chip)}
                onClose={() => setLockedStartTs(null)}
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
                <SortToggle
                  sort={appSort()}
                  canDelta={compareActiveComparable()}
                  onChange={(next) => handleDimensionSortChange("app", next)}
                />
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
                      const pct = () => barPctForSort(item, appSort(), appMetricMax());
                      const color = () => barColorFor(idx());
                      const displayName = () => maskAppName(item.name, item.key);

                      return (
                        <div style={{ "border-color": "var(--separator-subtle)" }}>
                          <div
                            onClick={() =>
                              toggleChip({
                                kind: "app",
                                id: item.id,
                                value: item.key,
                                stableKey: item.key,
                                label: item.name,
                              })
                            }
                            onContextMenu={(e) =>
                              openContextMenu(
                                e,
                                {
                                  kind: "app",
                                  id: item.id,
                                  value: item.key,
                                  stableKey: item.key,
                                  label: item.name,
                                },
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
                              <AppIcon
                                name={item.name}
                                stableKey={item.key}
                                iconCache={item.iconCache}
                                size={24}
                              />

                              <div class="min-w-0 flex-1 space-y-1">
                                <div class="flex items-center justify-between gap-2 text-xs">
                                  <span
                                    title={displayName()}
                                    class={`font-medium truncate ${
                                      state() === "exclude" ? "line-through opacity-65" : ""
                                    }`}
                                  >
                                    {displayName()}
                                  </span>
                                  <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                    <span class="font-semibold text-right min-w-[62px]">
                                      {formatBytes(
                                        appSort() === "down"
                                          ? item.downBytes
                                          : appSort() === "up"
                                          ? item.upBytes
                                          : item.totalBytes
                                      )}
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
                                    when={item.childCount > 0 && !isDayTier()}
                                    fallback={
                                      <span
                                        class="tabular-nums"
                                        style={{ color: "var(--label-tertiary)" }}
                                        title={
                                          isDayTier()
                                            ? t("overview.tierError.process_day")
                                            : undefined
                                        }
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
                                    when={sortedAppProcesses().length > 0}
                                    fallback={
                                      <div
                                        class="text-[11px] py-0.5"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {t("overview.noProcesses")}
                                      </div>
                                    }
                                  >
                                    <For each={sortedAppProcesses()}>
                                      {(proc, pIdx) => {
                                        const procKey = () => String(proc.id);
                                        const procStableKey = () => `${item.key}\0${proc.name}`;
                                        const procState = () =>
                                          chipState("process", procKey());
                                        const procLabel = () => `${item.name} · ${proc.name}`;
                                        const procDisplay = () =>
                                          maskProcessName(proc.name, procStableKey());
                                        return (
                                          <div
                                            onClick={() =>
                                              toggleChip({
                                                kind: "process",
                                                id: proc.id,
                                                value: procKey(),
                                                stableKey: procStableKey(),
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
                                                  stableKey: procStableKey(),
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
                                                title={procDisplay()}
                                                class={`font-mono truncate ${
                                                  procState() === "exclude"
                                                    ? "line-through opacity-65"
                                                    : ""
                                                }`}
                                                style={{ color: "var(--label-primary)" }}
                                              >
                                                {procDisplay()}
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
                <SortToggle
                  sort={domainSort()}
                  canDelta={compareActiveComparable()}
                  onChange={(next) => handleDimensionSortChange("domain", next)}
                />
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
                      const pct = () => barPctForSort(item, domainSort(), domainMetricMax());
                      const color = () => barColorFor(idx());
                      const domDisplay = () => maskDomain(item.name);

                      return (
                        <div style={{ "border-color": "var(--separator-subtle)" }}>
                          <div
                            onClick={() =>
                              toggleChip({
                                kind: "domain",
                                value: item.key,
                                stableKey: item.key,
                                label: item.name,
                              })
                            }
                            onContextMenu={(e) =>
                              openContextMenu(
                                e,
                                {
                                  kind: "domain",
                                  value: item.key,
                                  stableKey: item.key,
                                  label: item.name,
                                },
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
                                  title={domDisplay()}
                                  class={`font-medium font-mono text-[11.5px] truncate ${
                                    state() === "exclude" ? "line-through opacity-65" : ""
                                  }`}
                                >
                                  {domDisplay()}
                                </span>
                                <div class="flex items-center gap-2 shrink-0 tabular-nums">
                                  <span class="font-semibold text-right min-w-[62px]">
                                    {formatBytes(
                                      domainSort() === "down"
                                        ? item.downBytes
                                        : domainSort() === "up"
                                        ? item.upBytes
                                        : item.totalBytes
                                    )}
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
                                    when={sortedDomainChildren().length > 0}
                                    fallback={
                                      <div
                                        class="text-[11px] py-0.5"
                                        style={{ color: "var(--label-tertiary)" }}
                                      >
                                        {t("overview.noSubdomains")}
                                      </div>
                                    }
                                  >
                                    <For each={sortedDomainChildren()}>
                                      {(sub, sIdx) => {
                                        const subState = () => chipState("domain", sub.key);
                                        const subDisplay = () => maskDomain(sub.name);
                                        return (
                                          <div
                                            onClick={() =>
                                              toggleChip({
                                                kind: "domain",
                                                value: sub.key,
                                                stableKey: sub.key,
                                                label: sub.name,
                                              })
                                            }
                                            onContextMenu={(e) =>
                                              openContextMenu(
                                                e,
                                                {
                                                  kind: "domain",
                                                  value: sub.key,
                                                  stableKey: sub.key,
                                                  label: sub.name,
                                                },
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
                                                title={subDisplay()}
                                                class={`font-mono truncate ${
                                                  subState() === "exclude"
                                                    ? "line-through opacity-65"
                                                    : ""
                                                }`}
                                                style={{ color: "var(--label-primary)" }}
                                              >
                                                {subDisplay()}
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
              <SortToggle
                sort={ruleSort()}
                canDelta={compareActiveComparable()}
                onChange={(next) => handleDimensionSortChange("rule", next)}
              />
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
                    const pct = () => barPctForSort(item, ruleSort(), ruleMetricMax());
                    const color = () => barColorFor(idx());
                    const ruleDisplay = () => maskRule(item.name);

                    return (
                      <div
                        title={matchRule() ? t("overview.matchTooltip") : ruleDisplay()}
                        onClick={() =>
                          toggleChip({
                            kind: "rule",
                            id: item.id,
                            value: item.key,
                            stableKey: item.key,
                            label: item.name,
                          })
                        }
                        onContextMenu={(e) =>
                          openContextMenu(
                            e,
                            {
                              kind: "rule",
                              id: item.id,
                              value: item.key,
                              stableKey: item.key,
                              label: item.name,
                            },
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
                              {ruleDisplay()}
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
                              {(grp) => {
                                const grpDisplay = () => maskTargetGroups(grp());
                                return (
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
                                    title={grpDisplay()}
                                  >
                                    <ArrowRightIcon class="w-2.5 h-2.5 shrink-0 opacity-75" />
                                    <span class="truncate">{grpDisplay()}</span>
                                  </span>
                                );
                              }}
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
                            <span class="font-semibold">
                              {formatBytes(
                                ruleSort() === "down"
                                  ? item.downBytes
                                  : ruleSort() === "up"
                                  ? item.upBytes
                                  : item.totalBytes
                              )}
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
              <SortToggle
                sort={proxySort()}
                canDelta={compareActiveComparable()}
                onChange={(next) => handleDimensionSortChange("proxy", next)}
              />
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
                    {(item, idx) => {
                      const pDisplay = () =>
                        proxyMode() === "exit"
                          ? maskProxyNode(item.name)
                          : maskProxyGroup(item.name);
                      return (
                        <button
                          type="button"
                          onClick={() => {
                            const kind = proxyMode() === "exit" ? "exitNode" : "entryGroup";
                            toggleChip({
                              kind,
                              value: item.key,
                              stableKey: item.key,
                              label: item.name,
                            });
                          }}
                          title={`${pDisplay()}: ${formatBytes(item.totalBytes)} (${(
                            item.share * 100
                          ).toFixed(1)}%)`}
                          class="h-full first:rounded-l-full last:rounded-r-full transition-all duration-300 cursor-pointer hover:opacity-85"
                          style={{
                            width: `${Math.max(1.2, item.share * 100)}%`,
                            background: barColorFor(idx()),
                          }}
                        />
                      );
                    }}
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
                      const pDisplay = () =>
                        proxyMode() === "exit"
                          ? maskProxyNode(item.name)
                          : maskProxyGroup(item.name);
                      const pct = () => barPctForSort(item, proxySort(), proxyMetricMax());
                      return (
                        <div
                          onClick={() =>
                            toggleChip({
                              kind: kind(),
                              value: item.key,
                              stableKey: item.key,
                              label: item.name,
                            })
                          }
                          onContextMenu={(e) =>
                            openContextMenu(
                              e,
                              {
                                kind: kind(),
                                value: item.key,
                                stableKey: item.key,
                                label: item.name,
                              },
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
                                title={pDisplay()}
                                class={`font-medium truncate ${
                                  state() === "exclude" ? "line-through opacity-65" : ""
                                }`}
                              >
                                {pDisplay()}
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
                            <span class="font-semibold">
                              {formatBytes(
                                proxySort() === "down"
                                  ? item.downBytes
                                  : proxySort() === "up"
                                  ? item.upBytes
                                  : item.totalBytes
                              )}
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
                                width: `${pct()}%`,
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
            <div
              class="px-2.5 py-1 text-[10.5px] font-medium truncate border-b mb-1 max-w-[200px]"
              style={{
                color: "var(--label-tertiary)",
                "border-color": "var(--separator)",
              }}
            >
              {maskChipDisplay(menu().chip)}
            </div>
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
                void navigator.clipboard?.writeText(maskChipDisplay(menu().chip));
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

      <Show when={exportPayload()}>
        {(payload) => (
          <ExportPreviewModal
            onClose={() => setExportPreviewOpen(false)}
            payload={payload()}
          />
        )}
      </Show>
    </div>
  );
}
