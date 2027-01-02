export interface ChartTheme {
  axisFont: string;
  downStroke: string;
  upStroke: string;
  downSoft: string;
  statusOk: string;
  statusOkSoft: string;
  labelTertiary: string;
  separator: string;
  downCmp: string;
  upCmp: string;
  downFill: string;
  downFillFade: string;
  upFill: string;
  upFillFade: string;
  downAxis: string;
  upAxis: string;
  downAxisLine: string;
  upAxisLine: string;
  xLabel: string;
  grid: string;
  lockLine: string;
  lockBand: string;
}

// Canvas expects a resolved CSS font shorthand, including quoted family names.
export function readAxisFont(css: CSSStyleDeclaration | null): string {
  const size = css?.getPropertyValue("--text-micro").trim() || "11px";
  const family = css?.getPropertyValue("--font-sans").trim() || "sans-serif";
  return `${size} ${family}`;
}

export function readChartTheme(
  root: Element | null = typeof document !== "undefined" ? document.documentElement : null
): ChartTheme {
  const css = root ? getComputedStyle(root) : null;
  const read = (name: string, fallback: string) =>
    css?.getPropertyValue(name).trim() || fallback;

  return {
    axisFont: readAxisFont(css),
    downStroke: read("--metric-down", "#218ce0"),
    upStroke: read("--metric-up", "#df3f67"),
    downSoft: read("--metric-down-soft", "rgba(33, 140, 224, 0.14)"),
    statusOk: read("--status-ok", "#22a06b"),
    statusOkSoft: read("--status-ok-soft", "rgba(34, 160, 107, 0.14)"),
    labelTertiary: read("--label-tertiary", "rgba(60, 60, 67, 0.58)"),
    separator: read("--separator", "rgba(0, 0, 0, 0.08)"),
    downCmp: read("--metric-down-cmp", "rgba(33, 140, 224, 0.52)"),
    upCmp: read("--metric-up-cmp", "rgba(223, 63, 103, 0.48)"),
    downFill: read("--metric-down-fill", "rgba(33, 140, 224, 0.22)"),
    downFillFade: read("--metric-down-fill-fade", "rgba(33, 140, 224, 0.03)"),
    upFill: read("--metric-up-fill", "rgba(223, 63, 103, 0.19)"),
    upFillFade: read("--metric-up-fill-fade", "rgba(223, 63, 103, 0.025)"),
    downAxis: read("--metric-down-axis", "rgba(28, 122, 198, 0.85)"),
    upAxis: read("--metric-up-axis", "rgba(205, 52, 92, 0.85)"),
    downAxisLine: read("--metric-down-axis-line", "rgba(33, 140, 224, 0.22)"),
    upAxisLine: read("--metric-up-axis-line", "rgba(223, 63, 103, 0.22)"),
    xLabel: read("--chart-x-label", "rgba(60, 60, 67, 0.58)"),
    grid: read("--chart-grid", "rgba(0, 0, 0, 0.04)"),
    lockLine: read("--chart-lock-line", "rgba(0, 122, 255, 0.8)"),
    lockBand: read("--chart-lock-band", "rgba(0, 122, 255, 0.1)"),
  };
}

let cachedEpoch: number | null = null;
let cachedRoot: Element | null = null;
let cachedTheme: ChartTheme | null = null;

export function readCachedChartTheme(
  epoch: number,
  root: Element | null = typeof document !== "undefined" ? document.documentElement : null,
  reader: (el: Element | null) => ChartTheme = readChartTheme
): ChartTheme {
  if (cachedTheme !== null && cachedEpoch === epoch && cachedRoot === root) {
    return cachedTheme;
  }
  const theme = reader(root);
  cachedEpoch = epoch;
  cachedRoot = root;
  cachedTheme = theme;
  return theme;
}

export function resetChartThemeCache(): void {
  cachedEpoch = null;
  cachedRoot = null;
  cachedTheme = null;
}
