import { createEffect, createSignal, onCleanup, onMount, Show, untrack } from "solid-js";
import uPlot from "uplot";
import { appearanceEpoch } from "../../stores/appearanceStore";
import {
  computeSymlogTop,
  createMonotoneSplinePaths,
  formatSymlogTick,
  symlogSplits,
  toSymlog,
} from "../../utils/chartScale";
import { readAxisFont } from "../../utils/chartTheme";
import { formatRate } from "../../utils/format";
import type { Point } from "../../utils/systemMonitor";

export function timeLabel(ms?: number) {
  return ms ? new Date(ms).toLocaleTimeString([], { hour12: false }) : "—";
}

export function Trend(props: { data: Point[]; seconds: number; kind: "cpu" | "memory" | "network" }) {
  let host!: HTMLDivElement;
  const network = props.kind === "network";
  // Keep the uPlot instance out of the reactive graph. Reading a plot signal
  // inside the appearance rebuild effect retriggers that effect forever.
  let plot: uPlot | undefined;
  const [hover, setHover] = createSignal("");
  let rows: Point[] = [];
  let right = Date.now() / 1000;
  let span = 60;
  let top = 3;

  const applyData = (chart: uPlot) => {
    span = props.seconds;
    right = (props.data.at(-1)?.[0] ?? Date.now()) / 1000;
    rows = props.data.filter((p) => p[0] / 1000 >= right - span);
    const series = (i: 1 | 2) =>
      rows.map((row) => (row[i] == null ? null : network ? toSymlog(row[i]) : row[i]));
    const down = series(1),
      up = network ? series(2) : [];
    top = computeSymlogTop(Math.max(0, ...down.map((n) => n ?? 0), ...up.map((n) => n ?? 0)));
    chart.setData([rows.map((p) => p[0] / 1000), down, ...(network ? [up] : [])] as uPlot.AlignedData);
  };

  const build = () => {
    if (!host) return;
    plot?.destroy();
    const css = getComputedStyle(host);
    const color = (token: string) => css.getPropertyValue("--" + token).trim();
    const line = (key: string): uPlot.Series => ({
      stroke: color(key),
      width: 1.7,
      points: { show: false },
      fill: network ? undefined : color(key + "-soft"),
      paths: createMonotoneSplinePaths(!network),
    });
    plot = new uPlot(
      {
        width: Math.max(80, host.clientWidth),
        height: network ? 122 : 112,
        padding: [8, 5, 4, 0],
        legend: { show: false },
        cursor: {
          drag: { x: false, y: false },
          y: false,
          sync: { key: "pico-system", scales: ["x", null] },
        },
        scales: {
          x: { time: false, range: () => [right - span, right] },
          y: { range: () => [0, network ? top : 100] },
        },
        axes: [
          { show: false },
          {
            size: network ? 63 : 39,
            ticks: { show: false },
            gap: 6,
            font: readAxisFont(css),
            stroke: color("label-tertiary"),
            grid: { stroke: color("separator"), width: 1 },
            splits: network ? symlogSplits : () => [0, 50, 100],
            values: (_, vals) => vals.map((n) => (network ? formatSymlogTick(n, "/s") : n + "%")),
          },
        ],
        series: [
          {},
          line(props.kind === "memory" ? "status-ok" : "metric-down"),
          ...(network ? [line("metric-up")] : []),
        ],
        hooks: {
          setCursor: [
            (u) => {
              const p = u.cursor.idx == null || (u.cursor.left ?? -1) < 0 ? null : rows[u.cursor.idx];
              const fmt = (n: number | null) =>
                n == null ? "—" : network ? formatRate(n) : n.toFixed(1) + "%";
              setHover(
                p
                  ? timeLabel(p[0]) + "   " + (network ? "↓ " + fmt(p[1]) + "   ↑ " + fmt(p[2]) : fmt(p[1]))
                  : "",
              );
            },
          ],
        },
      },
      [[], [], ...(network ? [[]] : [])] as uPlot.AlignedData,
      host,
    );
    applyData(plot);
  };

  onMount(() => {
    const resize = new ResizeObserver(() => {
      plot?.setSize({ width: Math.max(80, host.clientWidth), height: network ? 122 : 112 });
    });
    resize.observe(host);
    onCleanup(() => {
      resize.disconnect();
      plot?.destroy();
      plot = undefined;
    });
  });
  createEffect(() => {
    void appearanceEpoch();
    // Sample updates must not rebuild uPlot. applyData() reads props.data, and
    // doing that inside this effect would destroy the chart on every tick and
    // yank the page scroll position.
    untrack(() => build());
  });
  createEffect(() => {
    void props.data;
    void props.seconds;
    if (plot) applyData(plot);
  });
  return (
    <div class="res-trend">
      <div ref={host} />
      <div class="res-axis">
        <span>−{props.seconds}s</span>
        <Show when={hover()}>
          <strong>{hover()}</strong>
        </Show>
        <span>{timeLabel(props.data.at(-1)?.[0])}</span>
      </div>
    </div>
  );
}
