import { batch, createMemo, createRoot, createSignal } from "solid-js";
import type {
  CalendarPreset,
  CompareConfig,
  CompareMode,
  DomainMode,
  ExplicitRange,
  HistoryDimensionFilter,
  NavPage,
  ProtocolFilter,
  ProxyMode,
  RangeIntent,
  RollingPreset,
  TrafficFilter,
  TrafficScope,
} from "../ipc/types";

export type TimePreset = RollingPreset;
export type ChartScaleMode = "log" | "linear";

export interface FilterChip {
  kind: "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule" | "keyword";
  mode?: "include" | "exclude";
  id?: number;
  value: string;
  /** Cross-session stable key used by Saved Views (e.g. "appKey\0processName" for processes). */
  stableKey?: string;
  label: string;
}

export interface CompareCustomStart {
  date: string;
  time?: string;
  utcOffsetSec?: number;
}

export interface OverviewReturnContext {
  sourcePage: NavPage;
  label?: string;
  previousState: {
    rangeIntent: RangeIntent;
    zoomRange: ExplicitRange | null;
    frozenAnchorTs: number | null;
    compareMode: CompareMode;
    compareCustomStart: CompareCustomStart | null;
    showCompareOverlay: boolean;
    trafficScope: TrafficScope;
    protocolFilter: ProtocolFilter;
    chips: FilterChip[];
  };
  onReturn?: () => void;
}

// Decoupled state: base range intent, temporary zoom, comparison, refresh anchor, dimension chips, origin
const [rangeIntent, setRangeIntent] = createSignal<RangeIntent>({
  kind: "rolling",
  preset: "12h",
});
const [zoomRange, setZoomRange] = createSignal<ExplicitRange | null>(null);
const [compareMode, setCompareMode] = createSignal<CompareMode>("off");
const [compareCustomStart, setCompareCustomStart] = createSignal<CompareCustomStart | null>(null);
const [showCompareOverlay, setShowCompareOverlay] = createSignal<boolean>(false);

const [trafficScope, setTrafficScope] = createSignal<TrafficScope>("proxy");
const [protocolFilter, setProtocolFilter] = createSignal<ProtocolFilter>("all");
const [domainMode, setDomainMode] = createSignal<DomainMode>("root");
const [proxyMode, setProxyMode] = createSignal<ProxyMode>("exit");
const [chartScale, setChartScale] = createSignal<ChartScaleMode>("log");
const [livePaused, setLivePaused] = createSignal<boolean>(false);
const [frozenAnchorTs, setFrozenAnchorTs] = createSignal<number | null>(null);
const [chips, setChips] = createSignal<FilterChip[]>([]);
const [overviewOrigin, setOverviewOrigin] = createSignal<OverviewReturnContext | null>(null);
const [refreshTick, setRefreshTick] = createSignal<number>(0);
const [manualRefreshTick, setManualRefreshTick] = createSignal<number>(0);

// Shared across pages. Release the old subscriptions when Vite replaces this store.
function filterMemo<T>(read: () => T) {
  return createRoot((dispose) => {
    import.meta.hot?.dispose(dispose);
    return createMemo(read);
  });
}

export const rollingPreset = filterMemo<RollingPreset | null>(() => {
  const r = rangeIntent();
  return r.kind === "rolling" ? r.preset : null;
});

/** True only for unzoomed 1m / 5m rolling presets served via protected SecondRingBuffer live path. */
export const isLiveRingMode = filterMemo<boolean>(() => {
  const r = rangeIntent();
  return r.kind === "rolling" && (r.preset === "1m" || r.preset === "5m") && zoomRange() === null;
});

export const isFixedHistoryRange = filterMemo<boolean>(() => {
  if (zoomRange() !== null) return true;
  const r = rangeIntent();
  if (r.kind === "calendar") {
    return r.preset === "yesterday" || r.preset === "last_week" || r.preset === "last_month";
  }
  if (r.kind === "explicit") return true;
  if (r.kind === "custom_local") return true;
  return false;
});

export const isOpenCalendarRange = filterMemo<boolean>(() => {
  if (zoomRange() !== null) return false;
  const r = rangeIntent();
  return (
    r.kind === "calendar" &&
    (r.preset === "today" || r.preset === "this_week" || r.preset === "this_month")
  );
});

export const canCompare = filterMemo<boolean>(() => !isLiveRingMode());

export const compareConfig = filterMemo<CompareConfig>(() => {
  if (!canCompare()) {
    return { mode: "off" };
  }
  const mode = compareMode();
  if (mode === "custom") {
    const cs = compareCustomStart();
    return {
      mode: "custom",
      customStartDate: cs?.date,
      customStartTime: cs?.time,
      customStartUtcOffsetSec: cs?.utcOffsetSec,
    };
  }
  return { mode };
});

export function selectPreset(p: RollingPreset) {
  batch(() => {
    setZoomRange(null);
    setRangeIntent({ kind: "rolling", preset: p });
    setFrozenAnchorTs(null);
    if (p === "1m" || p === "5m") {
      setCompareMode("off");
      setShowCompareOverlay(false);
    }
    setRefreshTick((n) => n + 1);
  });
}

export function selectCalendarPreset(p: CalendarPreset, nextCompareMode?: CompareMode) {
  batch(() => {
    setZoomRange(null);
    setRangeIntent({ kind: "calendar", preset: p });
    setFrozenAnchorTs(null);
    if (nextCompareMode !== undefined) {
      setCompareMode(nextCompareMode);
      if (nextCompareMode === "off") setShowCompareOverlay(false);
    }
    setRefreshTick((n) => n + 1);
  });
}

export function applyCustomRange(
  intent: RangeIntent,
  nextCompareMode: CompareMode,
  nextCompareCustomStart?: CompareCustomStart | null
) {
  batch(() => {
    setZoomRange(null);
    setRangeIntent(intent);
    setFrozenAnchorTs(null);
    setCompareMode(nextCompareMode);
    if (nextCompareMode === "custom") {
      setCompareCustomStart(nextCompareCustomStart ?? null);
    }
    if (nextCompareMode === "off") {
      setShowCompareOverlay(false);
    }
    setRefreshTick((n) => n + 1);
  });
}

export function selectZoomRange(startTs: number, endTs: number) {
  const s = Math.floor(startTs);
  const e = Math.floor(endTs);
  if (e - s >= 15) {
    batch(() => {
      setZoomRange({ startTs: s, endTs: e });
      setRefreshTick((n) => n + 1);
    });
  }
}

export function resetZoom() {
  if (zoomRange() !== null) {
    batch(() => {
      setZoomRange(null);
      setRefreshTick((n) => n + 1);
    });
  }
}

// A restored zoom can age out of a rolling or calendar range. Rust resolves
// the actual bounds, including frozen cutoffs and daylight saving changes.
export function resetExpiredZoom(requested: ExplicitRange | null, error: unknown) {
  if (!requested || requested !== zoomRange() || error !== "inverted_or_empty_zoom") return false;
  resetZoom();
  return true;
}

export function toggleCompare(defaultOn = true) {
  if (!canCompare()) return;
  batch(() => {
    if (compareMode() !== "off") {
      setCompareMode("off");
      setShowCompareOverlay(false);
    } else if (defaultOn) {
      setCompareMode("previous_period");
    }
  });
}

export function disableCompare() {
  batch(() => {
    setCompareMode("off");
    setShowCompareOverlay(false);
  });
}

export function toggleLivePaused(currentCutoffTs?: number) {
  batch(() => {
    const nextPaused = !livePaused();
    setLivePaused(nextPaused);
    if (nextPaused) {
      setFrozenAnchorTs(currentCutoffTs ?? Math.floor(Date.now() / 1000));
    } else {
      setFrozenAnchorTs(null);
      setRefreshTick((n) => n + 1);
    }
  });
}

export function manualRefresh() {
  batch(() => {
    setFrozenAnchorTs(null);
    setRefreshTick((n) => n + 1);
    setManualRefreshTick((n) => n + 1);
  });
}

export function bumpRefresh() {
  setRefreshTick((n) => n + 1);
}

export function toggleChip(chip: FilterChip) {
  const mode = chip.mode ?? "include";
  setChips((prev) => {
    const exactIdx = prev.findIndex(
      (c) => c.kind === chip.kind && c.value === chip.value && (c.mode ?? "include") === mode
    );
    if (exactIdx >= 0) {
      return prev.filter((_, idx) => idx !== exactIdx);
    }
    const cleaned = prev.filter((c) => !(c.kind === chip.kind && c.value === chip.value));
    return [...cleaned, { ...chip, mode }];
  });
}

export function addIncludeChip(chip: Omit<FilterChip, "mode">) {
  setChips((prev) => {
    const cleaned = prev.filter((c) => !(c.kind === chip.kind && c.value === chip.value));
    return [...cleaned, { ...chip, mode: "include" }];
  });
}

export function addExcludeChip(chip: Omit<FilterChip, "mode">) {
  toggleChip({ ...chip, mode: "exclude" });
}

export function removeChip(chip: FilterChip) {
  const mode = chip.mode ?? "include";
  setChips((prev) =>
    prev.filter(
      (c) => !(c.kind === chip.kind && c.value === chip.value && (c.mode ?? "include") === mode)
    )
  );
}

/** Clears dimension chips, protocol filter, and explicit billing scope badge WITHOUT clearing range or zoom. */
export function clearAllChips() {
  batch(() => {
    setChips([]);
    setProtocolFilter("all");
    if (trafficScope() === "proxy_and_direct") {
      setTrafficScope("all");
    }
  });
}

export function applyOverviewContext(opts: {
  intent: RangeIntent;
  trafficScope: TrafficScope;
  protocolFilter?: ProtocolFilter;
  chips?: FilterChip[];
  compareMode?: CompareMode;
}) {
  batch(() => {
    setOverviewOrigin(null);
    setZoomRange(null);
    setFrozenAnchorTs(null);
    setRangeIntent(opts.intent);
    setTrafficScope(opts.trafficScope);
    if (opts.protocolFilter) setProtocolFilter(opts.protocolFilter);
    if (opts.chips) setChips(opts.chips);
    setCompareMode(opts.compareMode ?? "off");
    setShowCompareOverlay(false);
    setRefreshTick((n) => n + 1);
  });
}

/**
 * Shared entry helper for Phase 2B Usage Billing drill-in:
 * preserves prior Overview state so "Back to Billing" restores everything cleanly.
 */
export function enterOverviewWithContext(opts: {
  intent: RangeIntent;
  trafficScope: TrafficScope;
  protocolFilter?: ProtocolFilter;
  chips?: FilterChip[];
  compareMode?: CompareMode;
  sourcePage: NavPage;
  label?: string;
  onReturn?: () => void;
}) {
  const prevState = {
    rangeIntent: rangeIntent(),
    zoomRange: zoomRange(),
    frozenAnchorTs: frozenAnchorTs(),
    compareMode: compareMode(),
    compareCustomStart: compareCustomStart(),
    showCompareOverlay: showCompareOverlay(),
    trafficScope: trafficScope(),
    protocolFilter: protocolFilter(),
    chips: chips(),
  };
  batch(() => {
    setOverviewOrigin({
      sourcePage: opts.sourcePage,
      label: opts.label,
      previousState: prevState,
      onReturn: opts.onReturn,
    });
    setZoomRange(null);
    setFrozenAnchorTs(null);
    setRangeIntent(opts.intent);
    setTrafficScope(opts.trafficScope);
    if (opts.protocolFilter) setProtocolFilter(opts.protocolFilter);
    if (opts.chips) setChips(opts.chips);
    setCompareMode(opts.compareMode ?? "off");
    setShowCompareOverlay(false);
    setRefreshTick((n) => n + 1);
  });
}

export function returnFromOverviewOrigin() {
  const origin = overviewOrigin();
  if (!origin) return;
  batch(() => {
    const prev = origin.previousState;
    setRangeIntent(prev.rangeIntent);
    setZoomRange(prev.zoomRange);
    setFrozenAnchorTs(prev.frozenAnchorTs);
    setCompareMode(prev.compareMode);
    setCompareCustomStart(prev.compareCustomStart);
    setShowCompareOverlay(prev.showCompareOverlay);
    setTrafficScope(prev.trafficScope);
    setProtocolFilter(prev.protocolFilter);
    setChips(prev.chips);
    setOverviewOrigin(null);
    setRefreshTick((n) => n + 1);
  });
  origin.onReturn?.();
}

export function dimensionFilter(
  scope: TrafficScope,
  proto: ProtocolFilter,
  currentChips: FilterChip[] = []
): HistoryDimensionFilter {
  return {
    onlyProxy: scope === "proxy",
    trafficScope: scope,
    protocol: proto === "all" ? undefined : proto,
    includeApps: currentChips
      .filter((c) => c.kind === "app" && (c.mode ?? "include") === "include" && c.id !== undefined)
      .map((c) => c.id!),
    excludeApps: currentChips
      .filter((c) => c.kind === "app" && c.mode === "exclude" && c.id !== undefined)
      .map((c) => c.id!),
    includeProcesses: currentChips
      .filter(
        (c) => c.kind === "process" && (c.mode ?? "include") === "include" && c.id !== undefined
      )
      .map((c) => c.id!),
    excludeProcesses: currentChips
      .filter((c) => c.kind === "process" && c.mode === "exclude" && c.id !== undefined)
      .map((c) => c.id!),
    includeDomains: currentChips
      .filter((c) => c.kind === "domain" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    excludeDomains: currentChips
      .filter((c) => c.kind === "domain" && c.mode === "exclude")
      .map((c) => c.value),
    includeExitNodes: currentChips
      .filter((c) => c.kind === "exitNode" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    excludeExitNodes: currentChips
      .filter((c) => c.kind === "exitNode" && c.mode === "exclude")
      .map((c) => c.value),
    includeEntryGroups: currentChips
      .filter((c) => c.kind === "entryGroup" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    includeRules: currentChips
      .filter((c) => c.kind === "rule" && (c.mode ?? "include") === "include" && c.id !== undefined)
      .map((c) => c.id!),
    includeKeywords: currentChips
      .filter((c) => c.kind === "keyword" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    excludeKeywords: currentChips
      .filter((c) => c.kind === "keyword" && c.mode === "exclude")
      .map((c) => c.value),
  };
}

export const activeDimensionFilter = filterMemo(() =>
  dimensionFilter(trafficScope(), protocolFilter(), chips())
);

/** Live 1m / 5m TrafficFilter (preserves exact 60-point SecondRingBuffer semantics). */
export const activeLiveTrafficFilter = filterMemo<TrafficFilter>(() => {
  void refreshTick();
  const r = rangeIntent();
  const now = Math.floor(Date.now() / 1000);
  let startTs = now - 59;
  const endTs = now;
  if (r.kind === "rolling" && r.preset === "5m") {
    const current5s = now - (now % 5);
    startTs = current5s - 59 * 5;
  }
  return {
    startTs,
    endTs,
    ...activeDimensionFilter(),
  };
});

export {
  chartScale,
  chips,
  compareCustomStart,
  compareMode,
  domainMode,
  frozenAnchorTs,
  livePaused,
  overviewOrigin,
  protocolFilter,
  proxyMode,
  manualRefreshTick,
  rangeIntent,
  refreshTick,
  setChartScale,
  setChips,
  setCompareCustomStart,
  setCompareMode,
  setDomainMode,
  setFrozenAnchorTs,
  setLivePaused,
  setProtocolFilter,
  setProxyMode,
  setRangeIntent,
  setShowCompareOverlay,
  setTrafficScope,
  setZoomRange,
  showCompareOverlay,
  trafficScope,
  zoomRange,
};
