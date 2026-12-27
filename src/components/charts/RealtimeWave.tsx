import { createEffect, onCleanup, onMount } from "solid-js";
import uPlot from "uplot";
import { appearanceEpoch } from "../../stores/appearanceStore";
import {
  computeSymlogTop,
  createMonotoneSplinePaths,
  formatSymlogTick,
  makeVerticalAreaFill,
  symlogSplits,
  toSymlog,
} from "../../utils/chartScale";
import { readChartTheme } from "../../utils/chartTheme";

interface RealtimeWaveProps {
  history: [number[], number[], number[]];
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

export function RealtimeWave(props: RealtimeWaveProps) {
  let containerRef: HTMLDivElement | undefined;
  let plot: uPlot | undefined;
  let latestRaw = props.history;
  let downBuf = new Float64Array(0);
  let upBuf = new Float64Array(0);

  const mapData = (raw: [number[], number[], number[]]): uPlot.AlignedData => {
    const len = raw[0].length;
    if (downBuf.length !== len) {
      downBuf = new Float64Array(len);
      upBuf = new Float64Array(len);
    }
    for (let i = 0; i < len; i++) {
      downBuf[i] = toSymlog(raw[1][i]);
      upBuf[i] = toSymlog(raw[2][i]);
    }
    return [raw[0], downBuf, upBuf];
  };

  onMount(() => {
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w && plot) plot.setSize({ width: Math.floor(w), height: 132 });
    });
    if (containerRef) ro.observe(containerRef);

    onCleanup(() => {
      ro.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  });

  createEffect(() => {
    void appearanceEpoch();
    if (!containerRef) return;

    plot?.destroy();

    const theme = readChartTheme();
    const downStroke = theme.downStroke;
    const upStroke = theme.upStroke;
    const leftAxisLabel = theme.downAxis;
    const rightAxisLabel = theme.upAxis;
    const leftAxisLine = theme.downAxisLine;
    const rightAxisLine = theme.upAxisLine;
    const xAxisText = theme.xLabel;
    const faintGrid = theme.grid;

    const spline = createMonotoneSplinePaths();

    const opts: uPlot.Options = {
      width: containerRef.clientWidth || 640,
      height: 132,
      // Generous top & bottom padding prevents "0 B/s" or top tick clipping
      padding: [10, 8, 6, 4],
      legend: { show: false },
      cursor: { show: false },
      scales: {
        x: { time: true },
        y: {
          auto: true,
          range: (_u, _min, max) => [0, computeSymlogTop(max, 3)],
        },
      },
      axes: [
        {
          stroke: xAxisText,
          grid: { show: false },
          ticks: { show: true, stroke: faintGrid, width: 1, size: 4 },
          gap: 5,
          size: 24,
          font: "10px -apple-system, BlinkMacSystemFont, sans-serif",
          values: (_u, vals) =>
            vals.map((ts) => {
              if (!Number.isFinite(ts)) return "";
              const d = new Date(ts * 1000);
              return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
            }),
        },
        {
          side: 3,
          scale: "y",
          stroke: leftAxisLabel,
          border: { show: true, stroke: leftAxisLine, width: 1 },
          ticks: { show: true, stroke: leftAxisLine, width: 1, size: 4 },
          grid: { show: true, stroke: faintGrid, width: 1 },
          gap: 5,
          size: 56,
          font: "10px -apple-system, BlinkMacSystemFont, sans-serif",
          splits: symlogSplits,
          values: (_u, vals) => vals.map((v) => formatSymlogTick(v, "/s")),
        },
        {
          side: 1,
          scale: "y",
          stroke: rightAxisLabel,
          border: { show: true, stroke: rightAxisLine, width: 1 },
          ticks: { show: true, stroke: rightAxisLine, width: 1, size: 4 },
          grid: { show: false },
          gap: 5,
          size: 56,
          font: "10px -apple-system, BlinkMacSystemFont, sans-serif",
          splits: symlogSplits,
          values: (_u, vals) => vals.map((v) => formatSymlogTick(v, "/s")),
        },
      ],
      series: [
        {},
        {
          stroke: downStroke,
          width: 1.8,
          points: { show: false },
          fill: makeVerticalAreaFill(theme.downFill, theme.downFillFade),
          paths: spline,
        },
        {
          stroke: upStroke,
          width: 1.65,
          points: { show: false },
          fill: makeVerticalAreaFill(theme.upFill, theme.upFillFade),
          paths: spline,
        },
      ],
    };

    plot = new uPlot(opts, mapData(latestRaw), containerRef);
  });

  createEffect(() => {
    const d = props.history;
    latestRaw = d;
    if (plot && d[0].length > 1) {
      plot.setData(mapData(d));
    }
  });

  return <div ref={containerRef} class="w-full h-[132px]" />;
}
