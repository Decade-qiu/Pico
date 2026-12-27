import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
  untrack,
} from "solid-js";
import { appearanceEpoch } from "../../stores/appearanceStore";
import { readChartTheme } from "../../utils/chartTheme";
import uPlot from "uplot";
import { locale, t, type I18nKey } from "../../i18n";
import type {
  BucketCoverageState,
  CompareSeriesDto,
  CoverageSummaryDto,
  ResolvedRangeMeta,
} from "../../ipc/types";
import { coverageBarSpans, historyCoverageRuns, type BinaryBarState } from "../../utils/coverage";
import type { ChartScaleMode } from "../../stores/filterStore";
import {
  binaryLinearSplits,
  computeBinaryLinearRange,
  computeSymlogTop,
  createMonotoneSplinePaths,
  formatBinaryLinearValues,
  formatSymlogTick,
  makeVerticalAreaFill,
  symlogSplits,
  toSymlog,
} from "../../utils/chartScale";
import {
  formatBytes,
  formatCoverageDuration,
  formatRate,
  formatSignedBytes,
} from "../../utils/format";
import { CompareIcon, PlusIcon } from "../common/Icons";

const Y_AXIS_WIDTH = 54;
const PLOT_LEFT_PADDING = 4;
const PLOT_RIGHT_PADDING = 8;

interface TimeSeriesChartProps {
  data: [number[], number[], number[]];
  bucketEnds?: number[];
  bucketSec: number;
  /** Live 1m/5m warmup boundary; omitted for full history, null while waiting for first sample. */
  coveredFrom?: number | null;
  /** Per-bucket coverage states for historical queries. */
  bucketStates?: BucketCoverageState[];
  bucketReasons?: (string | null)[];
  coverageSummary?: CoverageSummaryDto | null;
  coverageRange?: ResolvedRangeMeta;
  compareSeries?: CompareSeriesDto | null;
  compareLabel?: string;
  showCompareOverlay?: boolean;
  canOverlayCompare?: boolean;
  onToggleCompareOverlay?: () => void;
  showQuickCompareButton?: boolean;
  onQuickCompare?: () => void;
  coarsenedForBucketCap?: boolean;
  scaleMode: ChartScaleMode;
  onScaleModeChange: (mode: ChartScaleMode) => void;
  isZoomed?: boolean;
  canFocusActive?: boolean;
  lockedIndex?: number | null;
  onLockIndex?: (idx: number | null) => void;
  onSelectRange?: (startTs: number, endTs: number) => void;
  onResetZoom?: () => void;
  onFocusActive?: () => void;
  coverageOpen?: boolean;
  onViewGaps?: () => void;
}

interface HoverDetails {
  idx: number;
  time: string;
  down: number | null;
  up: number | null;
  state: BucketCoverageState;
  compareTime?: string;
  compareDown?: number | null;
  compareUp?: number | null;
  compareState?: BucketCoverageState;
  diffTotal?: number | null;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatXAxisTicks(vals: number[], spanSec: number): string[] {
  return vals.map((ts) => {
    if (!Number.isFinite(ts)) return "";
    const d = new Date(ts * 1000);
    if (spanSec <= 300) {
      return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
    }
    if (spanSec <= 93600) {
      return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
    }
    if (spanSec > 180 * 86400) {
      return `${String(d.getFullYear()).slice(-2)}/${d.getMonth() + 1}/${d.getDate()}`;
    }
    if (spanSec > 14 * 86400) {
      return `${d.getMonth() + 1}/${d.getDate()}`;
    }
    return `${d.getMonth() + 1}/${d.getDate()} ${pad2(d.getHours())}:00`;
  });
}

function formatHoverTime(ts: number, bucketSec: number): string {
  const d = new Date(ts * 1000);
  const datePart = `${d.getMonth() + 1}/${d.getDate()}`;
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  if (bucketSec < 60) {
    return `${hm}:${pad2(d.getSeconds())}`;
  }
  if (bucketSec >= 86400) {
    return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
  }
  return `${datePart} ${hm}`;
}

function stateLabelKey(st: BucketCoverageState | BinaryBarState): I18nKey {
  if (st === "future") return "cov.state.future";
  if (st === "partial") return "cov.state.partial";
  if (st === "collected" || st === "estimated") {
    return "cov.state.collected";
  }
  return "cov.state.uncollected";
}

export function TimeSeriesChart(props: TimeSeriesChartProps) {
  let containerRef: HTMLDivElement | undefined;
  let plot: uPlot | undefined;
  let latestRawData: [number[], number[], number[]] = props.data;
  let latestBucketSec = props.bucketSec;
  let latestBucketStates: BucketCoverageState[] | undefined = props.bucketStates;
  let latestCompare: CompareSeriesDto | null | undefined = props.compareSeries;
  let pointerDownPos: { x: number; y: number } | null = null;

  const [hoverInfo, setHoverInfo] = createSignal<HoverDetails | null>(null);

  const isPerSecond = createMemo(() => props.bucketSec <= 1);
  const unitSuffix = () => (isPerSecond() ? "/s" : "");
  const overlayEnabled = createMemo(
    () => Boolean(props.showCompareOverlay && props.compareSeries)
  );

  const granularityLabel = createMemo(() => {
    const s = props.bucketSec;
    if (s <= 1) return t("overview.granularity.1s");
    if (s <= 5) return t("overview.granularity.5s");
    if (s <= 60) return t("overview.granularity.1m");
    if (s <= 300) return t("overview.granularity.5m");
    if (s <= 900) return t("overview.granularity.15m");
    if (s <= 1800) return t("overview.granularity.30m");
    if (s <= 3600) return t("overview.granularity.1h");
    if (s <= 7200) return t("overview.granularity.2h");
    if (s <= 21600) return t("overview.granularity.6h");
    if (s <= 86400) return t("overview.granularity.1d");
    return t("overview.granularity.7d");
  });

  const chartHint = createMemo(() => {
    if (props.coveredFrom === null) return t("overview.waitingForSamples");
    if (props.coveredFrom != null && props.coveredFrom > props.data[0][0]) {
      return t("overview.sinceLaunch");
    }
    if (props.coarsenedForBucketCap) return t("overview.coarsenedCap");
    return t("overview.dragHint");
  });

  // Merge contiguous bucketStates into binary (green = collected / yellow = uncollected) visual runs
  const coverageBarRuns = createMemo<{ state: BinaryBarState; count: number }[]>(() => {
    const states = props.bucketStates;
    if (states && states.length > 0) {
      return historyCoverageRuns(
        props.coverageSummary, states, props.data[0], props.bucketEnds, props.bucketSec, props.coverageRange
      );
    }
    // Live warmup indicator for 1m / 5m
    const ts = props.data[0];
    if (props.coveredFrom !== undefined && ts.length > 0) {
      if (props.coveredFrom === null) {
        return [{ state: "uncollected", count: ts.length }];
      }
      let uncov = 0;
      for (let i = 0; i < ts.length; i++) {
        if (ts[i] < props.coveredFrom) uncov++;
      }
      const runs: { state: BinaryBarState; count: number }[] = [];
      if (uncov > 0) runs.push({ state: "uncollected", count: uncov });
      if (ts.length - uncov > 0) runs.push({ state: "collected", count: ts.length - uncov });
      return runs;
    }
    return [];
  });

  const coverageSpans = createMemo(() => coverageBarSpans(coverageBarRuns()));

  const gapNoticeText = createMemo(() => {
    const cov = props.coverageSummary;
    if (!cov || cov.totalSec <= 0) return null;
    const uncollectedSec = cov.missingSec + cov.unknownSec;
    if (uncollectedSec > 0) {
      return t("cov.uncollectedBanner").replace(
        "{dur}",
        formatCoverageDuration(uncollectedSec, locale())
      );
    }
    return null;
  });

  // uPlot uses real nulls to break paths. Keep those in reusable JS
  // arrays, and use dense numeric buffers for uninterrupted log series.
  let dense = [new Float64Array(0), new Float64Array(0)];
  const sparse: (number | null)[][] = [[], [], [], []];
  let lastHoverIdx: number | null | undefined;
  const plotData = createMemo<uPlot.AlignedData>(() => {
    const raw = props.data;
    const states = props.bucketStates;
    const from = props.coveredFrom;
    const log = props.scaleMode === "log";
    const cmp = overlayEnabled() ? props.compareSeries : null;
    const len = raw[0].length;
    const masked = from === null || (from !== undefined && raw[0][0] < from) ||
      states?.some((state, i) => state === "future" ||
        ((state === "uncollected" || state === "unknown") && raw[1][i] + raw[2][i] === 0));
    if (!masked && !log && !cmp) return raw;

    const project = (v: number) => log ? toSymlog(v) : v;
    if (!masked && log && dense[0].length !== len) {
      dense = [new Float64Array(len), new Float64Array(len)];
    }
    const down = masked ? sparse[0] : log ? dense[0] : raw[1];
    const up = masked ? sparse[1] : log ? dense[1] : raw[2];
    if (masked) sparse[0].length = sparse[1].length = len;
    if (cmp) sparse[2].length = sparse[3].length = len;
    for (let i = 0; i < len; i++) {
      if (masked || log) {
        const state = states?.[i];
        const gap = from === null || (from !== undefined && raw[0][i] < from) ||
          state === "future" || ((state === "uncollected" || state === "unknown") &&
          raw[1][i] + raw[2][i] === 0);
        down[i] = gap ? null : project(raw[1][i]);
        up[i] = gap ? null : project(raw[2][i]);
      }
      if (cmp) {
        const d = cmp.down[i], u = cmp.up[i];
        sparse[2][i] = d != null && Number.isFinite(d) ? project(d) : null;
        sparse[3][i] = u != null && Number.isFinite(u) ? project(u) : null;
      }
    }
    return cmp ? [raw[0], down, up, sparse[2], sparse[3]] : [raw[0], down, up];
  });

  onMount(() => {
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w && plot) {
        plot.setSize({ width: Math.floor(w), height: 186 });
      }
    });
    if (containerRef) ro.observe(containerRef);

    onCleanup(() => {
      ro.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  });

  // Rebuild uPlot instance ONLY when visual structure (theme / scaleMode / unitSuffix / overlayEnabled) changes
  createEffect(() => {
    void appearanceEpoch();
    const mode = props.scaleMode;
    const suffix = unitSuffix();
    const hasOverlay = overlayEnabled();
    if (!containerRef) return;

    plot?.destroy();

    const theme = readChartTheme();
    const downStroke = theme.downStroke;
    const upStroke = theme.upStroke;
    const cmpDownStroke = theme.downCmp;
    const cmpUpStroke = theme.upCmp;
    const leftAxisLabel = theme.downAxis;
    const rightAxisLabel = theme.upAxis;
    const leftAxisLine = theme.downAxisLine;
    const rightAxisLine = theme.upAxisLine;
    const xAxisText = theme.xLabel;
    const faintGrid = theme.grid;
    const lockLineColor = theme.lockLine;
    const lockBandColor = theme.lockBand;

    const splineFill = createMonotoneSplinePaths(true);
    const splineLineOnly = createMonotoneSplinePaths(false);

    const seriesList: uPlot.Series[] = [
      {},
      {
        label: t("overview.downLabel"),
        stroke: downStroke,
        width: 1.9,
        points: { show: false },
        fill: makeVerticalAreaFill(theme.downFill, theme.downFillFade),
        paths: splineFill,
      },
      {
        label: t("overview.upLabel"),
        stroke: upStroke,
        width: 1.75,
        points: { show: false },
        fill: makeVerticalAreaFill(theme.upFill, theme.upFillFade),
        paths: splineFill,
      },
    ];

    if (hasOverlay) {
      seriesList.push(
        {
          label: `${t("tooltip.compare")} ${t("overview.downLabel")}`,
          stroke: cmpDownStroke,
          width: 1.25,
          dash: [4, 4],
          points: { show: false },
          paths: splineLineOnly,
        },
        {
          label: `${t("tooltip.compare")} ${t("overview.upLabel")}`,
          stroke: cmpUpStroke,
          width: 1.2,
          dash: [4, 4],
          points: { show: false },
          paths: splineLineOnly,
        }
      );
    }

    const opts: uPlot.Options = {
      width: containerRef.clientWidth || 680,
      height: 186,
      padding: [12, PLOT_RIGHT_PADDING, 4, PLOT_LEFT_PADDING],
      legend: { show: false },
      cursor: {
        drag: { x: true, y: false, setScale: false },
        points: {
          size: 7,
          width: 2,
        },
      },
      scales: {
        x: { time: true },
        y:
          mode === "log"
            ? {
                auto: true,
                range: (_u, _min, max) => [0, computeSymlogTop(max, 3)],
              }
            : {
                auto: true,
                range: (_u, _min, max) => computeBinaryLinearRange(max, 4096),
              },
      },
      axes: [
        {
          stroke: xAxisText,
          grid: { show: false },
          ticks: { show: true, stroke: faintGrid, width: 1, size: 4 },
          gap: 6,
          size: 26,
          font: "10.5px -apple-system, BlinkMacSystemFont, sans-serif",
          values: (u, vals) => {
            const xMin = u.scales.x.min ?? 0;
            const xMax = u.scales.x.max ?? 0;
            return formatXAxisTicks(vals, Math.max(1, xMax - xMin));
          },
        },
        {
          side: 3,
          scale: "y",
          stroke: leftAxisLabel,
          border: { show: true, stroke: leftAxisLine, width: 1 },
          ticks: { show: true, stroke: leftAxisLine, width: 1, size: 4 },
          grid: { show: true, stroke: faintGrid, width: 1 },
          gap: 5,
          size: Y_AXIS_WIDTH,
          font: "10.5px -apple-system, BlinkMacSystemFont, sans-serif",
          splits: mode === "log" ? symlogSplits : binaryLinearSplits,
          values:
            mode === "log"
              ? (_u, vals) => vals.map((v) => formatSymlogTick(v, suffix))
              : (_u, vals) => formatBinaryLinearValues(vals, suffix),
        },
        {
          side: 1,
          scale: "y",
          stroke: rightAxisLabel,
          border: { show: true, stroke: rightAxisLine, width: 1 },
          ticks: { show: true, stroke: rightAxisLine, width: 1, size: 4 },
          grid: { show: false },
          gap: 5,
          size: Y_AXIS_WIDTH,
          font: "10.5px -apple-system, BlinkMacSystemFont, sans-serif",
          splits: mode === "log" ? symlogSplits : binaryLinearSplits,
          values:
            mode === "log"
              ? (_u, vals) => vals.map((v) => formatSymlogTick(v, suffix))
              : (_u, vals) => formatBinaryLinearValues(vals, suffix),
        },
      ],
      series: seriesList,
      hooks: {
        init: [
          (u) => {
            // Click-to-lock bucket without conflicting with > 12px drag-to-zoom
            const over = u.over;
            const onDown = (e: PointerEvent) => {
              if (e.button !== 0) return;
              pointerDownPos = { x: e.clientX, y: e.clientY };
            };
            const onUp = (e: PointerEvent) => {
              if (!pointerDownPos) return;
              const dist = Math.hypot(
                e.clientX - pointerDownPos.x,
                e.clientY - pointerDownPos.y
              );
              pointerDownPos = null;
              if (dist <= 8 && props.onLockIndex) {
                const idx = u.cursor.idx;
                if (idx != null && idx >= 0 && idx < latestRawData[0].length) {
                  const curLocked = untrack(() => props.lockedIndex);
                  props.onLockIndex(curLocked === idx ? null : idx);
                }
              }
            };
            over.addEventListener("pointerdown", onDown);
            over.addEventListener("pointerup", onUp);
          },
        ],
        draw: [
          (u) => {
            const idx = untrack(() => props.lockedIndex);
            if (idx == null || idx < 0 || idx >= u.data[0].length) return;
            const xVal = u.data[0][idx];
            if (xVal == null) return;
            const xPos = u.valToPos(xVal, "x", true);
            if (!Number.isFinite(xPos)) return;
            const { top, height } = u.bbox;
            const ctx = u.ctx;
            ctx.save();
            ctx.fillStyle = lockBandColor;
            ctx.fillRect(xPos - 5 * devicePixelRatio, top, 10 * devicePixelRatio, height);
            ctx.strokeStyle = lockLineColor;
            ctx.lineWidth = 1.5 * devicePixelRatio;
            ctx.beginPath();
            ctx.moveTo(xPos, top);
            ctx.lineTo(xPos, top + height);
            ctx.stroke();
            ctx.restore();
          },
        ],
        setCursor: [
          (u) => {
            const idx = u.cursor.idx ?? null;
            if (idx === lastHoverIdx) return;
            lastHoverIdx = idx;
            if (idx == null || idx < 0 || idx >= latestRawData[0].length) {
              setHoverInfo(null);
              return;
            }
            const curState: BucketCoverageState =
              latestBucketStates?.[idx] ??
              (u.data[1][idx] == null ? "unknown" : "collected");
            const isGap =
              (curState === "uncollected" || curState === "unknown" || curState === "future") &&
              u.data[1][idx] == null;
            const curDn = isGap ? null : latestRawData[1][idx] ?? 0;
            const curUp = isGap ? null : latestRawData[2][idx] ?? 0;

            const details: HoverDetails = {
              idx,
              time: formatHoverTime(latestRawData[0][idx], latestBucketSec),
              down: curDn,
              up: curUp,
              state: curState,
            };

            if (latestCompare) {
              const cmpTs = latestCompare.timestamps[idx];
              const cmpDn = latestCompare.down[idx];
              const cmpUp = latestCompare.up[idx];
              const cmpSt = latestCompare.bucketStates[idx];
              if (cmpTs != null) {
                details.compareTime = formatHoverTime(cmpTs, latestBucketSec);
                details.compareDown = cmpDn ?? null;
                details.compareUp = cmpUp ?? null;
                details.compareState = cmpSt;
                if (curDn != null && curUp != null && cmpDn != null && cmpUp != null) {
                  details.diffTotal = curDn + curUp - (cmpDn + cmpUp);
                } else {
                  details.diffTotal = null;
                }
              }
            }

            setHoverInfo(details);
          },
        ],
        setSelect: [
          (u) => {
            if (u.select.width > 12 && props.onSelectRange) {
              const min = u.posToVal(u.select.left, "x");
              const max = u.posToVal(u.select.left + u.select.width, "x");
              props.onSelectRange(min, max);
            }
            u.setSelect({ left: 0, width: 0, top: 0, height: 0 }, false);
          },
        ],
      },
    };

    latestRawData = untrack(() => props.data);
    latestBucketSec = untrack(() => props.bucketSec);
    latestBucketStates = untrack(() => props.bucketStates);
    latestCompare = untrack(() => props.compareSeries);
    lastHoverIdx = undefined;
    setHoverInfo(null);
    plot = new uPlot(opts, untrack(plotData), containerRef);
  });

  // Fast in-place data update without destroying the canvas
  createEffect(() => {
    latestRawData = props.data;
    latestBucketSec = props.bucketSec;
    latestBucketStates = props.bucketStates;
    latestCompare = props.compareSeries;
    if (plot && latestRawData[0].length > 0) {
      lastHoverIdx = undefined;
      plot.setData(plotData());
    }
  });

  // Redraw highlight band whenever lockedIndex changes (manual lock/unlock or shift)
  createEffect(() => {
    void props.lockedIndex;
    plot?.redraw(false, true);
  });

  const formatMetric = (v: number) => (isPerSecond() ? formatRate(v) : formatBytes(v));

  return (
    <div class="relative w-full">
      {/* Chart Meta Strip */}
      <div class="flex flex-wrap items-center justify-between gap-2 mb-2 px-0.5 text-[11px]">
        <div
          class="flex flex-wrap items-center gap-2.5"
          style={{ color: "var(--label-secondary)" }}
        >
          <span class="inline-flex items-center gap-1.5 font-medium">
            <span
              class="w-2 h-2 rounded-full"
              style={{ background: "var(--metric-down)" }}
            />
            {t("overview.downLabel")}
          </span>
          <span class="inline-flex items-center gap-1.5 font-medium">
            <span
              class="w-2 h-2 rounded-full"
              style={{ background: "var(--metric-up)" }}
            />
            {t("overview.upLabel")}
          </span>
          <Show when={overlayEnabled()}>
            <span class="inline-flex items-center gap-1.5 font-medium">
              <span
                class="w-3 border-t-[1.5px] border-dashed"
                style={{ "border-color": "var(--metric-down)" }}
              />
              {props.compareLabel ?? t("tooltip.compare")}
            </span>
          </Show>
          <span
            class="px-1.5 py-0.2 rounded text-[10.5px]"
            style={{
              background: "var(--surface-control)",
              color: "var(--label-secondary)",
            }}
          >
            {granularityLabel()}
          </span>
          <span
            class="hidden lg:inline text-[10.5px]"
            style={{ color: "var(--label-tertiary)" }}
          >
            {chartHint()}
          </span>
        </div>

        <div class="flex flex-wrap items-center gap-1.5">
          {/* Quick + Compare shortcut when context strip is collapsed on clean rolling presets */}
          <Show when={props.showQuickCompareButton && props.onQuickCompare}>
            <button
              type="button"
              onClick={props.onQuickCompare}
              class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
              style={{
                background: "var(--surface-control)",
                color: "var(--label-secondary)",
              }}
            >
              <PlusIcon class="w-2.5 h-2.5" />
              <span>{t("overview.compareAdd")}</span>
            </button>
          </Show>

          {/* Overlay comparison dashed curve toggle (off by default) */}
          <Show when={props.canOverlayCompare && props.onToggleCompareOverlay}>
            <button
              type="button"
              onClick={props.onToggleCompareOverlay}
              class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
              style={{
                background: props.showCompareOverlay
                  ? "var(--accent-soft)"
                  : "var(--surface-control)",
                color: props.showCompareOverlay
                  ? "var(--accent)"
                  : "var(--label-secondary)",
              }}
            >
              <CompareIcon class="w-3 h-3" />
              <span>{t("overview.overlayCompare")}</span>
            </button>
          </Show>

          <Show when={props.canFocusActive && !props.isZoomed && props.onFocusActive}>
            <button
              type="button"
              onClick={props.onFocusActive}
              class="px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
              style={{
                background: "var(--accent-soft)",
                color: "var(--accent)",
              }}
            >
              {t("filter.focusActive")}
            </button>
          </Show>

          <Show when={props.isZoomed && props.onResetZoom}>
            <button
              type="button"
              onClick={props.onResetZoom}
              class="px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
              style={{
                background: "var(--accent-soft)",
                color: "var(--accent)",
              }}
            >
              {t("filter.resetZoom")}
            </button>
          </Show>

          {/* Log / Linear scale toggle */}
          <div class="macos-segmented">
            <button
              type="button"
              data-active={props.scaleMode === "log"}
              onClick={() => props.onScaleModeChange("log")}
              class="macos-segmented-btn !py-0.5 !px-2 !text-[10.5px]"
            >
              {t("overview.scale.log")}
            </button>
            <button
              type="button"
              data-active={props.scaleMode === "linear"}
              onClick={() => props.onScaleModeChange("linear")}
              class="macos-segmented-btn !py-0.5 !px-2 !text-[10.5px]"
            >
              {t("overview.scale.linear")}
            </button>
          </div>
        </div>
      </div>

      {/* Local-Only Hover Tooltip (fixed overlay strip above plot corner so layout never shifts) */}
      <Show when={hoverInfo()}>
        {(info) => (
          <div
            class="pointer-events-none absolute right-[60px] top-[34px] z-20 rounded-lg px-2.5 py-1.5 text-[10.5px] tabular-nums space-y-0.5 border"
            style={{
              background: "var(--surface-popover)",
              "border-color": "var(--separator)",
              "box-shadow": "var(--shadow-segmented)",
            }}
          >
            <div class="flex items-center gap-2">
              <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
                {info().time}
              </span>
              <Show
                when={info().down !== null && info().up !== null}
                fallback={
                  <span style={{ color: "var(--label-tertiary)" }}>
                    {t(stateLabelKey(info().state))}
                  </span>
                }
              >
                <span class="font-medium" style={{ color: "var(--metric-down)" }}>
                  ↓ {formatMetric(info().down!)}
                </span>
                <span class="font-medium" style={{ color: "var(--metric-up)" }}>
                  ↑ {formatMetric(info().up!)}
                </span>
              </Show>
              <Show
                when={
                  ["partial", "unknown", "uncollected"].includes(info().state) &&
                  info().down !== null &&
                  info().up !== null
                }
              >
                <span
                  class="px-1 rounded text-[9.5px]"
                  style={{
                    background: "var(--status-warn-soft)",
                    color: "var(--status-warn)",
                  }}
                >
                  {t(stateLabelKey(info().state))}
                </span>
              </Show>
            </div>

            <Show when={info().compareTime}>
              <div
                class="flex items-center gap-2 pt-0.5 border-t"
                style={{ "border-color": "var(--separator-subtle)" }}
              >
                <span style={{ color: "var(--label-tertiary)" }}>
                  {info().compareTime}
                </span>
                <Show
                  when={info().compareDown != null && info().compareUp != null}
                  fallback={
                    <span style={{ color: "var(--label-tertiary)" }}>
                      {t(stateLabelKey(info().compareState ?? "unknown"))}
                    </span>
                  }
                >
                  <span style={{ color: "var(--label-secondary)" }}>
                    ↓ {formatMetric(info().compareDown!)}
                  </span>
                  <span style={{ color: "var(--label-secondary)" }}>
                    ↑ {formatMetric(info().compareUp!)}
                  </span>
                </Show>
                <Show when={info().diffTotal != null}>
                  <span
                    class="font-semibold"
                    style={{
                      color:
                        info().diffTotal! > 0
                          ? "var(--status-warn)"
                          : info().diffTotal! < 0
                          ? "var(--status-ok)"
                          : "var(--label-tertiary)",
                    }}
                  >
                    {formatSignedBytes(info().diffTotal!)}
                  </span>
                </Show>
              </div>
            </Show>
          </div>
        )}
      </Show>

      <div ref={containerRef} class="w-full h-[186px] cursor-crosshair" />

      {/* Align the coverage strip with the plot inside both axes and padding. */}
      <Show when={coverageSpans().length > 0}>
        <div
          class="mt-1"
          style={{
            "padding-left": `${Y_AXIS_WIDTH + PLOT_LEFT_PADDING}px`,
            "padding-right": `${Y_AXIS_WIDTH + PLOT_RIGHT_PADDING}px`,
          }}
        >
          <Show
            when={props.onViewGaps}
            fallback={
              <div
                class="coverage-strip relative w-full h-[5px] rounded-full overflow-hidden"
                style={{ background: "var(--rank-track)" }}
                title={t("cov.title")}
              >
                <For each={coverageSpans()}>
                  {(span) => (
                    <div
                      class={`absolute inset-y-0 cov-seg-${span.state}`}
                      style={{
                        left: span.state === "uncollected"
                          ? `min(${span.left}%, 100% - 2px)`
                          : `${span.left}%`,
                        width: `${span.width}%`,
                      }}
                      title={t(stateLabelKey(span.state))}
                    />
                  )}
                </For>
              </div>
            }
          >
            <button
              type="button"
              onClick={() => props.onViewGaps?.()}
              aria-expanded={Boolean(props.coverageOpen)}
              title={t("cov.title")}
              class="block w-full py-1 -my-1 cursor-pointer group focus:outline-none"
            >
              <div
                class="coverage-strip relative w-full h-[5px] rounded-full overflow-hidden transition-opacity group-hover:opacity-85"
                style={{ background: "var(--rank-track)" }}
              >
                <For each={coverageSpans()}>
                  {(span) => (
                    <div
                      class={`absolute inset-y-0 cov-seg-${span.state}`}
                      style={{
                        left: span.state === "uncollected"
                          ? `min(${span.left}%, 100% - 2px)`
                          : `${span.left}%`,
                        width: `${span.width}%`,
                      }}
                      title={t(stateLabelKey(span.state))}
                    />
                  )}
                </For>
              </div>
            </button>
          </Show>
        </div>
      </Show>

      {/* Coverage notice and gap details */}
      <Show when={gapNoticeText()}>
        {(msg) => (
          <div class="mt-2 flex flex-wrap items-center justify-between gap-2 px-1 text-[11px]">
            <span style={{ color: "var(--label-secondary)" }}>{msg()}</span>
            <Show when={props.onViewGaps}>
              <button
                type="button"
                aria-expanded={Boolean(props.coverageOpen)}
                onClick={() => props.onViewGaps?.()}
                class="text-[11px] font-medium cursor-pointer hover:underline shrink-0"
                style={{ color: "var(--accent)" }}
              >
                {props.coverageOpen ? t("cov.hideGaps") : t("cov.viewGaps")}
              </button>
            </Show>
          </div>
        )}
      </Show>
    </div>
  );
}
