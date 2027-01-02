import { createSignal, Show } from "solid-js";
import type uPlot from "uplot";
import {
  computeSymlogTop,
  createMonotoneSplinePaths,
  formatSymlogTick,
  symlogSplits,
  toSymlog,
} from "../../utils/chartScale";
import type { ChartTheme } from "../../utils/chartTheme";
import { formatRate } from "../../utils/format";
import type { Point } from "../../utils/systemMonitor";
import { usePlot } from "../charts/usePlot";

export function timeLabel(ms?: number) {
  return ms ? new Date(ms).toLocaleTimeString([], { hour12: false }) : "—";
}

export function Trend(props: { data: Point[]; seconds: number; kind: "cpu" | "memory" | "network" }) {
  let host!: HTMLDivElement;
  const network = props.kind === "network";
  const height = network ? 122 : 112;
  const [hover, setHover] = createSignal("");
  let rows: Point[] = [];
  let right = Date.now() / 1000;
  let span = 60;
  let top = 3;

  const prepareData = (data: Point[], seconds: number): uPlot.AlignedData => {
    span = seconds;
    right = (data.at(-1)?.[0] ?? Date.now()) / 1000;
    rows = data.filter((p) => p[0] / 1000 >= right - span);
    const series = (i: 1 | 2) =>
      rows.map((row) => (row[i] == null ? null : network ? toSymlog(row[i]) : row[i]));
    const down = series(1);
    const up = network ? series(2) : [];
    top = computeSymlogTop(Math.max(0, ...down.map((n) => n ?? 0), ...up.map((n) => n ?? 0)));
    return [rows.map((p) => p[0] / 1000), down, ...(network ? [up] : [])] as uPlot.AlignedData;
  };

  const options = (width: number, theme: ChartTheme): uPlot.Options => {
    const line = (stroke: string, fill?: string): uPlot.Series => ({
      stroke,
      width: 1.7,
      points: { show: false },
      fill: network ? undefined : fill,
      paths: createMonotoneSplinePaths(!network),
    });
    return {
      width,
      height,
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
          font: theme.axisFont,
          stroke: theme.labelTertiary,
          grid: { stroke: theme.separator, width: 1 },
          splits: network ? symlogSplits : () => [0, 50, 100],
          values: (_, vals) => vals.map((n) => (network ? formatSymlogTick(n, "/s") : n + "%")),
        },
      ],
      series: [
        {},
        props.kind === "memory"
          ? line(theme.statusOk, theme.statusOkSoft)
          : line(theme.downStroke, theme.downSoft),
        ...(network ? [line(theme.upStroke)] : []),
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
    };
  };

  usePlot({
    host: () => host,
    minWidth: 80,
    options,
    data: () => prepareData(props.data, props.seconds),
    onHide: () => setHover(""),
  });

  return (
    <div class="res-trend">
      <div ref={host} style={{ height: `${height}px` }} />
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
