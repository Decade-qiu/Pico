import { createEffect, onCleanup, onMount, untrack } from "solid-js";
import uPlot from "uplot";
import { appearanceEpoch } from "../../stores/appearanceStore";
import { readCachedChartTheme, type ChartTheme } from "../../utils/chartTheme";
import { usePageVisible } from "../layout/pageLifecycle";

interface PlotConfig {
  host: () => HTMLElement;
  minWidth?: number;
  options: (width: number, theme: ChartTheme) => uPlot.Options;
  data: () => uPlot.AlignedData;
  structure?: () => void;
  highlight?: () => void;
  onHide?: () => void;
}

// Coalesce theme, data and cursor changes in one frame. A parked canvas
// retains its last drawing, never its old container measurement.
export function usePlot(config: PlotConfig) {
  const visible = usePageVisible();
  let plot: uPlot | undefined;
  let frame: number | undefined;
  let measured = 0;
  let rebuild = true;
  let redraw = false;
  let data: uPlot.AlignedData;
  let applied: uPlot.AlignedData | undefined;

  function resize(width: number) {
    if (plot && plot.width !== width) plot.setSize({ width, height: plot.height });
  }

  function sync() {
    frame = undefined;
    if (!visible()) return;
    const host = config.host();
    const width = measured || host.clientWidth;
    if (width <= 0) return;
    const target = Math.max(config.minWidth ?? 0, width);
    if (rebuild || !plot) {
      plot?.destroy();
      const options = config.options(target, readCachedChartTheme(appearanceEpoch()));
      plot = new uPlot(options, data, host);
      rebuild = false;
    } else {
      resize(target);
      if (data !== applied) plot.setData(data);
      else if (redraw) plot.redraw(false, true);
    }
    applied = data;
    redraw = false;
  }

  function schedule() {
    if (frame === undefined && untrack(visible)) frame = requestAnimationFrame(sync);
  }

  createEffect(() => {
    appearanceEpoch();
    config.structure?.();
    rebuild = true;
    schedule();
  });

  createEffect(() => {
    data = config.data();
    if (data !== applied) schedule();
  });

  const highlight = config.highlight;
  if (highlight) {
    createEffect(() => {
      highlight();
      redraw = true;
      schedule();
    });
  }

  createEffect(() => {
    if (!visible()) {
      config.onHide?.();
      return;
    }
    if (rebuild || redraw || data !== applied) schedule();
    onCleanup(() => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      measured = 0;
    });
  });

  onMount(() => {
    const observer = new ResizeObserver(([entry]) => {
      const width = Math.floor(entry?.contentRect.width ?? 0);
      if (!visible() || width <= 0) return;
      measured = width;
      if (rebuild || !plot) schedule();
      else resize(Math.max(config.minWidth ?? 0, width));
    });
    observer.observe(config.host());
    onCleanup(() => {
      observer.disconnect();
      plot?.destroy();
    });
  });
}
