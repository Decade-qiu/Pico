import { createEffect, createSignal, onCleanup, onMount } from "solid-js";
import uPlot from "uplot";
import {
  computeSymlogTop,
  createMonotoneSplinePaths,
  formatSymlogTick,
  makeVerticalAreaFill,
  symlogSplits,
  toSymlog,
} from "../../utils/chartScale";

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

  const [isDark, setIsDark] = createSignal(
    typeof window !== "undefined" &&
      window.matchMedia("(prefers-color-scheme: dark)").matches
  );

  const mapData = (raw: [number[], number[], number[]]): uPlot.AlignedData => [
    raw[0],
    raw[1].map(toSymlog),
    raw[2].map(toSymlog),
  ];

  onMount(() => {
    const mql = window.matchMedia("(prefers-color-scheme: dark)");
    const onThemeChange = (e: MediaQueryListEvent) => setIsDark(e.matches);
    mql.addEventListener("change", onThemeChange);

    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w && plot) plot.setSize({ width: Math.floor(w), height: 132 });
    });
    if (containerRef) ro.observe(containerRef);

    onCleanup(() => {
      mql.removeEventListener("change", onThemeChange);
      ro.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  });

  createEffect(() => {
    const dark = isDark();
    if (!containerRef) return;

    plot?.destroy();

    const downStroke = dark ? "#3ca3f7" : "#218ce0";
    const upStroke = dark ? "#f25c82" : "#df3f67";
    const leftAxisLabel = dark ? "rgba(104, 185, 252, 0.85)" : "rgba(28, 122, 198, 0.85)";
    const rightAxisLabel = dark ? "rgba(245, 118, 150, 0.85)" : "rgba(205, 52, 92, 0.85)";
    const leftAxisLine = dark ? "rgba(60, 163, 247, 0.24)" : "rgba(33, 140, 224, 0.22)";
    const rightAxisLine = dark ? "rgba(242, 92, 130, 0.24)" : "rgba(223, 63, 103, 0.22)";
    const xAxisText = dark ? "rgba(235, 235, 245, 0.5)" : "rgba(60, 60, 67, 0.55)";
    const faintGrid = dark ? "rgba(255, 255, 255, 0.045)" : "rgba(0, 0, 0, 0.04)";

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
          fill: makeVerticalAreaFill(
            dark ? "rgba(60, 163, 247, 0.25)" : "rgba(33, 140, 224, 0.22)",
            dark ? "rgba(60, 163, 247, 0.04)" : "rgba(33, 140, 224, 0.03)"
          ),
          paths: spline,
        },
        {
          stroke: upStroke,
          width: 1.65,
          points: { show: false },
          fill: makeVerticalAreaFill(
            dark ? "rgba(242, 92, 130, 0.22)" : "rgba(223, 63, 103, 0.19)",
            dark ? "rgba(242, 92, 130, 0.03)" : "rgba(223, 63, 103, 0.025)"
          ),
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
