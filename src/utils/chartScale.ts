import type uPlot from "uplot";
import { formatAxisBytes } from "./format";

/**
 * Pseudo-logarithmic (symlog) scale landmarks matching native macOS network monitors
 * (Surge / Little Snitch / iStat Menus):
 * 0 -> 0, 1 KB -> 1, 10 KB -> 2, 100 KB -> 3, 1 MB -> 4, 10 MB -> 5, 100 MB -> 6, 1 GB -> 7...
 * Keeps small bursts clearly readable alongside large spikes, with clean base-2 tick labels.
 */
const SYMLOG_STOPS = [
  0,
  1024,
  10 * 1024,
  100 * 1024,
  1024 ** 2,
  10 * 1024 ** 2,
  100 * 1024 ** 2,
  1024 ** 3,
  10 * 1024 ** 3,
  100 * 1024 ** 3,
  1024 ** 4,
];

const SYMLOG_LABELS = [
  "0 B",
  "1 KB",
  "10 KB",
  "100 KB",
  "1 MB",
  "10 MB",
  "100 MB",
  "1 GB",
  "10 GB",
  "100 GB",
  "1 TB",
];

export function toSymlog(bytes: number): number {
  if (!Number.isFinite(bytes) || bytes <= 0) return 0;
  if (bytes <= SYMLOG_STOPS[1]) {
    return bytes / SYMLOG_STOPS[1];
  }
  for (let i = 1; i < SYMLOG_STOPS.length - 1; i++) {
    const lo = SYMLOG_STOPS[i];
    const hi = SYMLOG_STOPS[i + 1];
    if (bytes <= hi) {
      return i + Math.log(bytes / lo) / Math.log(hi / lo);
    }
  }
  const lastIdx = SYMLOG_STOPS.length - 1;
  return lastIdx + Math.log10(bytes / SYMLOG_STOPS[lastIdx]);
}

export function formatSymlogTick(val: number, suffix = ""): string {
  const idx = Math.round(val);
  if (idx >= 0 && idx < SYMLOG_LABELS.length) {
    return `${SYMLOG_LABELS[idx]}${suffix}`;
  }
  return "";
}

export function computeSymlogTop(maxMapped: number, minTicks = 3): number {
  if (!Number.isFinite(maxMapped) || maxMapped <= 0) return minTicks;
  const ceilTick = Math.max(minTicks, Math.ceil(maxMapped));
  // Add small headroom so peak curves never touch the upper canvas clip
  return maxMapped > ceilTick - 0.12 ? ceilTick + 0.18 : ceilTick + 0.08;
}

export function symlogSplits(
  _u: uPlot,
  _axisIdx: number,
  _scaleMin: number,
  scaleMax: number
): number[] {
  const maxInt = Math.max(2, Math.floor(scaleMax + 0.001));
  const step = maxInt > 5 ? 2 : 1;
  const ticks: number[] = [];
  for (let i = 0; i <= maxInt; i += step) {
    ticks.push(i);
  }
  if (ticks[ticks.length - 1] !== maxInt) {
    ticks.push(maxInt);
  }
  return ticks;
}

/**
 * Clean binary-nice linear tick generator (base 1024 nice increments: 1, 2, 5, 10, 20, 50, 100, 250, 500).
 * Eliminates ugly decimal-converted byte ticks like "195.31 KB" / "390.63 KB".
 */
export function computeBinaryLinearRange(maxVal: number, minFloor = 4096): [number, number] {
  const target = Math.max(minFloor, (Number.isFinite(maxVal) ? maxVal : 0) * 1.12);
  let unit = 1;
  while (target / unit >= 1024 && unit < 1024 ** 4) {
    unit *= 1024;
  }
  const scaled = target / unit;
  const niceSteps = [1, 2, 4, 5, 8, 10, 20, 25, 40, 50, 80, 100, 200, 250, 400, 500, 800, 1024];
  const topScaled = niceSteps.find((s) => s >= scaled) ?? 1024;
  return [0, topScaled * unit];
}

export function binaryLinearSplits(
  _u: uPlot,
  _axisIdx: number,
  _scaleMin: number,
  scaleMax: number
): number[] {
  if (!Number.isFinite(scaleMax) || scaleMax <= 0) return [0];
  return [0, scaleMax * 0.25, scaleMax * 0.5, scaleMax * 0.75, scaleMax];
}

export function formatBinaryLinearValues(vals: number[], suffix = ""): string[] {
  return vals.map((v) => `${formatAxisBytes(v)}${suffix}`);
}

/**
 * Fritsch-Carlson Monotone Cubic Hermite Spline path builder for uPlot.
 * Splits cleanly across null/NaN gaps so uncollected or unknown intervals are NEVER smoothly bridged.
 */
export function createMonotoneSplinePaths(withFill = true): uPlot.Series.PathBuilder {
  return (u, seriesIdx, idx0, idx1) => {
    const xData = u.data[0];
    const yData = u.data[seriesIdx];
    const stroke = new Path2D();
    const fill = withFill ? new Path2D() : undefined;

    const bboxBottom =
      Number.isFinite(u.bbox?.top) && Number.isFinite(u.bbox?.height)
        ? u.bbox.top + u.bbox.height
        : 0;
    const zeroPos = u.valToPos(0, "y", true);
    const baseY = Number.isFinite(zeroPos) ? Math.min(zeroPos, bboxBottom) : bboxBottom;

    let anyDrawn = false;
    let xs: number[] = [];
    let ys: number[] = [];

    const flushSegment = () => {
      const n = xs.length;
      if (n === 0) return;
      anyDrawn = true;

      if (n === 1) {
        const cx = xs[0];
        const cy = ys[0];
        const half = Math.max(1.5, devicePixelRatio * 1.25);
        stroke.moveTo(cx - half, cy);
        stroke.lineTo(cx + half, cy);
        if (fill) {
          fill.moveTo(cx - half, cy);
          fill.lineTo(cx + half, cy);
          fill.lineTo(cx + half, baseY);
          fill.lineTo(cx - half, baseY);
          fill.closePath();
        }
        xs = [];
        ys = [];
        return;
      }

      const dx = new Float64Array(n - 1);
      const m = new Float64Array(n - 1);
      for (let i = 0; i < n - 1; i++) {
        dx[i] = Math.max(1e-6, xs[i + 1] - xs[i]);
        m[i] = (ys[i + 1] - ys[i]) / dx[i];
      }

      const d = new Float64Array(n);
      d[0] = m[0];
      d[n - 1] = m[n - 2];

      for (let i = 1; i < n - 1; i++) {
        if (m[i - 1] * m[i] <= 0) {
          d[i] = 0;
        } else {
          const w1 = 2 * dx[i] + dx[i - 1];
          const w2 = dx[i] + 2 * dx[i - 1];
          d[i] = (w1 + w2) / (w1 / m[i - 1] + w2 / m[i]);
        }
      }

      // Fritsch-Carlson alpha/beta radius clamping (<= 3) prevents any overshoot
      for (let i = 0; i < n - 1; i++) {
        if (Math.abs(m[i]) < 1e-9) {
          d[i] = 0;
          d[i + 1] = 0;
        } else {
          const a = d[i] / m[i];
          const b = d[i + 1] / m[i];
          const h = Math.hypot(a, b);
          if (h > 3) {
            const tau = 3 / h;
            d[i] = tau * a * m[i];
            d[i + 1] = tau * b * m[i];
          }
        }
      }

      stroke.moveTo(xs[0], ys[0]);
      fill?.moveTo(xs[0], ys[0]);

      for (let i = 0; i < n - 1; i++) {
        const step = dx[i] / 3;
        const cp1x = xs[i] + step;
        const cp1y = ys[i] + d[i] * step;
        const cp2x = xs[i + 1] - step;
        const cp2y = ys[i + 1] - d[i + 1] * step;
        stroke.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, xs[i + 1], ys[i + 1]);
        fill?.bezierCurveTo(cp1x, cp1y, cp2x, cp2y, xs[i + 1], ys[i + 1]);
      }

      if (fill) {
        fill.lineTo(xs[n - 1], baseY);
        fill.lineTo(xs[0], baseY);
        fill.closePath();
      }

      xs = [];
      ys = [];
    };

    for (let i = idx0; i <= idx1; i++) {
      const xv = xData[i];
      const yv = yData[i];
      if (xv == null || yv == null || !Number.isFinite(yv)) {
        flushSegment();
        continue;
      }
      xs.push(u.valToPos(xv, "x", true));
      ys.push(u.valToPos(yv, "y", true));
    }
    flushSegment();

    if (!anyDrawn) return null;
    return fill ? { stroke, fill } : { stroke };
  };
}

/**
 * Creates a vertical soft translucent gradient for uPlot area fills.
 */
export function makeVerticalAreaFill(
  topColor: string,
  bottomColor: string
): (u: uPlot, seriesIdx: number) => CanvasGradient | string {
  return (u) => {
    const top = u.bbox?.top;
    const height = u.bbox?.height;
    if (!u.ctx || !Number.isFinite(top) || !Number.isFinite(height) || height <= 0) {
      return topColor;
    }
    const grad = u.ctx.createLinearGradient(0, top, 0, top + height);
    grad.addColorStop(0, topColor);
    grad.addColorStop(0.75, bottomColor);
    grad.addColorStop(1, "rgba(0, 0, 0, 0)");
    return grad;
  };
}
