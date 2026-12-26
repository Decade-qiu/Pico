import { createEffect, createMemo, createSignal, onCleanup, onMount, Show, untrack } from "solid-js";
import uPlot from "uplot";
import { t } from "../../i18n";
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
import { formatBytes, formatRate } from "../../utils/format";

interface TimeSeriesChartProps {
  data: [number[], number[], number[]];
  bucketSec: number;
  /** Omitted for full history, null while waiting for the first live sample. */
  coveredFrom?: number | null;
  scaleMode: ChartScaleMode;
  onScaleModeChange: (mode: ChartScaleMode) => void;
  isZoomed?: boolean;
  canFocusActive?: boolean;
  onSelectRange?: (startTs: number, endTs: number) => void;
  onResetZoom?: () => void;
  onFocusActive?: () => void;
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

export function TimeSeriesChart(props: TimeSeriesChartProps) {
  let containerRef: HTMLDivElement | undefined;
  let plot: uPlot | undefined;
  let latestRawData: [number[], number[], number[]] = props.data;
  let latestBucketSec = props.bucketSec;

  const [isDark, setIsDark] = createSignal(
    typeof window !== "undefined" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches
  );
  const [hoverInfo, setHoverInfo] = createSignal<{
    time: string;
    down: number;
    up: number;
  } | null>(null);

  const isPerSecond = createMemo(() => props.bucketSec <= 1);
  const unitSuffix = () => (isPerSecond() ? "/s" : "");

  const granularityLabel = createMemo(() => {
    const s = props.bucketSec;
    if (s <= 1) return t("overview.granularity.1s");
    if (s <= 5) return t("overview.granularity.5s");
    if (s <= 60) return t("overview.granularity.1m");
    if (s <= 300) return t("overview.granularity.5m");
    if (s <= 900) return t("overview.granularity.15m");
    if (s <= 3600) return t("overview.granularity.1h");
    if (s <= 21600) return t("overview.granularity.6h");
    return t("overview.granularity.1d");
  });

  const chartHint = createMemo(() => {
    if (props.coveredFrom === null) return t("overview.waitingForSamples");
    if (props.coveredFrom != null && props.coveredFrom > props.data[0][0]) {
      return t("overview.sinceLaunch");
    }
    return t("overview.dragHint");
  });

  const plotData = createMemo<uPlot.AlignedData>(() => {
    const raw = props.data;
    const from = props.coveredFrom === undefined ? raw[0][0] : props.coveredFrom;
    const log = props.scaleMode === "log";
    if (!log && from === raw[0][0]) return raw;
    // Keep the entire time axis, but don't draw unobserved intervals as zero traffic.
    const value = (v: number, i: number) => {
      if (from === null || raw[0][i] < from) return null;
      return log ? toSymlog(v) : v;
    };
    return [raw[0], raw[1].map(value), raw[2].map(value)];
  });

  onMount(() => {
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    const onThemeChange = (e: MediaQueryListEvent) => setIsDark(e.matches);
    mql.addEventListener("change", onThemeChange);

    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w && plot) {
        plot.setSize({ width: Math.floor(w), height: 186 });
      }
    });
    if (containerRef) ro.observe(containerRef);

    onCleanup(() => {
      mql.removeEventListener("change", onThemeChange);
      ro.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  });

  // Rebuild uPlot instance ONLY when visual structure (theme / scaleMode / unitSuffix) changes
  createEffect(() => {
    const dark = isDark();
    const mode = props.scaleMode;
    const suffix = unitSuffix();
    if (!containerRef) return;

    plot?.destroy();

    const downStroke = dark ? "#3ca3f7" : "#218ce0";
    const upStroke = dark ? "#f25c82" : "#df3f67";
    const leftAxisLabel = dark ? "rgba(104, 185, 252, 0.85)" : "rgba(28, 122, 198, 0.85)";
    const rightAxisLabel = dark ? "rgba(245, 118, 150, 0.85)" : "rgba(205, 52, 92, 0.85)";
    const leftAxisLine = dark ? "rgba(60, 163, 247, 0.24)" : "rgba(33, 140, 224, 0.22)";
    const rightAxisLine = dark ? "rgba(242, 92, 130, 0.24)" : "rgba(223, 63, 103, 0.22)";
    const xAxisText = dark ? "rgba(235, 235, 245, 0.54)" : "rgba(60, 60, 67, 0.58)";
    const faintGrid = dark ? "rgba(255, 255, 255, 0.045)" : "rgba(0, 0, 0, 0.04)";

    const spline = createMonotoneSplinePaths();

    const opts: uPlot.Options = {
      width: containerRef.clientWidth || 680,
      height: 186,
      padding: [12, 8, 4, 4],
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
          size: 54,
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
          size: 54,
          font: "10.5px -apple-system, BlinkMacSystemFont, sans-serif",
          splits: mode === "log" ? symlogSplits : binaryLinearSplits,
          values:
            mode === "log"
              ? (_u, vals) => vals.map((v) => formatSymlogTick(v, suffix))
              : (_u, vals) => formatBinaryLinearValues(vals, suffix),
        },
      ],
      series: [
        {},
        {
          label: t("overview.downLabel"),
          stroke: downStroke,
          width: 1.9,
          points: { show: false },
          fill: makeVerticalAreaFill(
            dark ? "rgba(60, 163, 247, 0.25)" : "rgba(33, 140, 224, 0.22)",
            dark ? "rgba(60, 163, 247, 0.04)" : "rgba(33, 140, 224, 0.03)"
          ),
          paths: spline,
        },
        {
          label: t("overview.upLabel"),
          stroke: upStroke,
          width: 1.75,
          points: { show: false },
          fill: makeVerticalAreaFill(
            dark ? "rgba(242, 92, 130, 0.22)" : "rgba(223, 63, 103, 0.19)",
            dark ? "rgba(242, 92, 130, 0.03)" : "rgba(223, 63, 103, 0.025)"
          ),
          paths: spline,
        },
      ],
      hooks: {
        setCursor: [
          (u) => {
            const idx = u.cursor.idx;
            if (idx == null || u.data[1][idx] == null) {
              setHoverInfo(null);
              return;
            }
            setHoverInfo({
              time: formatHoverTime(latestRawData[0][idx], latestBucketSec),
              down: latestRawData[1][idx] ?? 0,
              up: latestRawData[2][idx] ?? 0,
            });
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
    setHoverInfo(null);
    plot = new uPlot(opts, untrack(plotData), containerRef);
  });

  // Fast in-place data update on every refresh tick without destroying the canvas
  createEffect(() => {
    latestRawData = props.data;
    latestBucketSec = props.bucketSec;
    if (plot && latestRawData[0].length > 0) {
      plot.setData(plotData());
    }
  });

  const formatMetric = (v: number) => (isPerSecond() ? formatRate(v) : formatBytes(v));

  return (
    <div class="relative w-full">
      {/* Chart Meta Strip */}
      <div class="flex flex-wrap items-center justify-between gap-2 mb-2 px-0.5 text-[11px]">
        <div
          class="flex items-center gap-3"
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
            class="hidden md:inline text-[10.5px]"
            style={{ color: "var(--label-tertiary)" }}
          >
            {chartHint()}
          </span>
        </div>

        <div class="flex items-center gap-2">
          {/* Live hover value pill (fixed layout so it doesn't shift controls) */}
          <Show when={hoverInfo()}>
            {(info) => (
              <div
                class="inline-flex items-center gap-2.5 px-2 py-0.5 rounded-md tabular-nums text-[11px]"
                style={{ background: "var(--surface-control)" }}
              >
                <span style={{ color: "var(--label-secondary)" }}>{info().time}</span>
                <span class="font-medium" style={{ color: "var(--metric-down)" }}>
                  ↓ {formatMetric(info().down)}
                </span>
                <span class="font-medium" style={{ color: "var(--metric-up)" }}>
                  ↑ {formatMetric(info().up)}
                </span>
              </div>
            )}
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

          {/* Subtle Log / Linear scale toggle */}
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

      <div ref={containerRef} class="w-full h-[186px]" />
    </div>
  );
}
