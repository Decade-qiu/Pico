export type AppearanceMode = "system" | "light" | "dark";
export type ThemeId = "native" | "oled" | "graphite" | "paper";
export type AccentId =
  | "blue"
  | "sky"
  | "indigo"
  | "purple"
  | "pink"
  | "orange"
  | "green"
  | "graphite";
export type ChartPaletteId =
  | "classic"
  | "blueGreen"
  | "cyanOrange"
  | "violetTeal"
  | "tealRose"
  | "slateAmber"
  | "oliveCopper"
  | "indigoSand";
export type VibrancyMode = "auto" | "on" | "off";
export type ResolvedAppearance = "light" | "dark";

export interface AppearancePrefs {
  mode: AppearanceMode;
  themeId: ThemeId;
  accentId: AccentId;
  chartPaletteId: ChartPaletteId;
  vibrancy: VibrancyMode;
}

export interface ResolvedAppearanceState extends AppearancePrefs {
  appearance: ResolvedAppearance;
  vibrancyOn: boolean;
}

export const APPEARANCE_MIRROR_KEY = "pico.appearance";

export const DEFAULT_APPEARANCE: AppearancePrefs = {
  mode: "system",
  themeId: "native",
  accentId: "blue",
  chartPaletteId: "classic",
  vibrancy: "auto",
};

export const APPEARANCE_MODES: AppearanceMode[] = ["system", "light", "dark"];
export const THEME_IDS: ThemeId[] = ["native", "oled", "graphite", "paper"];
export const ACCENT_IDS: AccentId[] = [
  "blue",
  "sky",
  "indigo",
  "purple",
  "pink",
  "orange",
  "green",
  "graphite",
];
export const CHART_PALETTE_IDS: ChartPaletteId[] = [
  "classic",
  "blueGreen",
  "cyanOrange",
  "violetTeal",
  "tealRose",
  "slateAmber",
  "oliveCopper",
  "indigoSand",
];
export const VIBRANCY_MODES: VibrancyMode[] = ["auto", "on", "off"];

export const THEME_SUPPORT: Record<ThemeId, ResolvedAppearance[]> = {
  native: ["light", "dark"],
  oled: ["dark"],
  graphite: ["light", "dark"],
  paper: ["light"],
};

export const THEME_PREVIEW: Record<
  ThemeId,
  { canvas: string; card: string; accent: string; down: string; up: string }
> = {
  native: {
    canvas: "#ffffff",
    card: "#f6f6f7",
    accent: "#007aff",
    down: "#218ce0",
    up: "#df3f67",
  },
  oled: {
    canvas: "#000000",
    card: "#111113",
    accent: "#0a84ff",
    down: "#3ca3f7",
    up: "#f25c82",
  },
  graphite: {
    canvas: "#eef0f3",
    card: "#e4e7eb",
    accent: "#5b6570",
    down: "#3d7ea6",
    up: "#c45b74",
  },
  paper: {
    canvas: "#f6f0e6",
    card: "#efe6d8",
    accent: "#b5683d",
    down: "#3d7ea6",
    up: "#c45b4a",
  },
};

export const ACCENT_PREVIEW: Record<AccentId, string> = {
  blue: "#007aff",
  sky: "#2f86a8",
  indigo: "#55538f",
  purple: "#7d5d90",
  pink: "#b0556c",
  orange: "#b87a38",
  green: "#2f7d56",
  graphite: "#8e8e93",
};

export const CHART_PREVIEW: Record<ChartPaletteId, { down: string; up: string }> = {
  classic: { down: "#218ce0", up: "#df3f67" },
  blueGreen: { down: "#0b7be5", up: "#179c52" },
  cyanOrange: { down: "#0e8a9a", up: "#e07a1f" },
  violetTeal: { down: "#5856d6", up: "#0f9d9a" },
  tealRose: { down: "#2f8f86", up: "#c2657c" },
  slateAmber: { down: "#5d7388", up: "#c48945" },
  oliveCopper: { down: "#6a8a62", up: "#b56d4a" },
  indigoSand: { down: "#5c6b9a", up: "#b08968" },
};

function pick<T extends string>(value: unknown, allowed: readonly T[], fallback: T): T {
  return typeof value === "string" && (allowed as readonly string[]).includes(value)
    ? (value as T)
    : fallback;
}

export function normalizeAppearancePrefs(
  input: Partial<AppearancePrefs> | null | undefined
): AppearancePrefs {
  return {
    mode: pick(input?.mode, APPEARANCE_MODES, DEFAULT_APPEARANCE.mode),
    themeId: pick(input?.themeId, THEME_IDS, DEFAULT_APPEARANCE.themeId),
    accentId: pick(input?.accentId, ACCENT_IDS, DEFAULT_APPEARANCE.accentId),
    chartPaletteId: pick(
      input?.chartPaletteId,
      CHART_PALETTE_IDS,
      DEFAULT_APPEARANCE.chartPaletteId
    ),
    vibrancy: pick(input?.vibrancy, VIBRANCY_MODES, DEFAULT_APPEARANCE.vibrancy),
  };
}

export function prefsFromSettings(settings: {
  appearanceMode?: string;
  themeId?: string;
  accentId?: string;
  chartPaletteId?: string;
  vibrancy?: string;
}): AppearancePrefs {
  return normalizeAppearancePrefs({
    mode: settings.appearanceMode as AppearanceMode,
    themeId: settings.themeId as ThemeId,
    accentId: settings.accentId as AccentId,
    chartPaletteId: settings.chartPaletteId as ChartPaletteId,
    vibrancy: settings.vibrancy as VibrancyMode,
  });
}

export function systemPrefersDark(
  media: Pick<MediaQueryList, "matches"> | null | undefined = typeof window !== "undefined"
    ? window.matchMedia("(prefers-color-scheme: dark)")
    : null
): boolean {
  return Boolean(media?.matches);
}

export function resolveAppearance(
  mode: AppearanceMode,
  systemDark: boolean
): ResolvedAppearance {
  if (mode === "light" || mode === "dark") return mode;
  return systemDark ? "dark" : "light";
}

export function themeSupportsAppearance(
  themeId: ThemeId,
  appearance: ResolvedAppearance
): boolean {
  return THEME_SUPPORT[themeId].includes(appearance);
}

export function resolveEffectiveTheme(
  themeId: ThemeId,
  appearance: ResolvedAppearance
): ThemeId {
  return themeSupportsAppearance(themeId, appearance) ? themeId : "native";
}

export function resolveVibrancyOn(
  vibrancy: VibrancyMode,
  themeId: ThemeId,
  appearance: ResolvedAppearance
): boolean {
  if (vibrancy === "on") return true;
  if (vibrancy === "off") return false;
  return resolveEffectiveTheme(themeId, appearance) !== "oled";
}

export function resolveAppearanceState(
  prefs: AppearancePrefs,
  systemDark: boolean
): ResolvedAppearanceState {
  const appearance = resolveAppearance(prefs.mode, systemDark);
  return {
    ...prefs,
    appearance,
    vibrancyOn: resolveVibrancyOn(prefs.vibrancy, prefs.themeId, appearance),
  };
}

export function applyAppearanceToDom(
  state: ResolvedAppearanceState,
  root: HTMLElement | null = typeof document !== "undefined" ? document.documentElement : null
): void {
  if (!root) return;
  const themeId = resolveEffectiveTheme(state.themeId, state.appearance);
  root.dataset.appearance = state.appearance;
  root.dataset.theme = themeId;
  root.dataset.accent = state.accentId;
  root.dataset.chart = state.chartPaletteId;
  root.dataset.vibrancy = state.vibrancyOn ? "on" : "off";
  root.style.colorScheme = state.appearance;
  scheduleButtonRestyle(root);
}

let restyleObserver: MutationObserver | null = null;
let restyleQueued = false;

function restyleButton(btn: HTMLElement) {
  const previous = btn.style.display;
  btn.style.display = "none";
  void btn.offsetHeight;
  btn.style.display = previous;
}

function restyleButtons(root: HTMLElement) {
  // WKWebView can keep stale button paints after data-appearance / data-active changes.
  const tick = String((Number(root.dataset.paintTick || "0") + 1) % 1000);
  root.dataset.paintTick = tick;
  root.querySelectorAll("button").forEach((node) => {
    const btn = node as HTMLElement;
    btn.dataset.paintTick = tick;
    restyleButton(btn);
  });
}

function scheduleButtonRestyle(
  root: HTMLElement | null = typeof document !== "undefined" ? document.documentElement : null
) {
  if (!root || restyleQueued) return;
  restyleQueued = true;
  const run = () => {
    restyleQueued = false;
    restyleButtons(root);
  };
  if (typeof queueMicrotask === "function") queueMicrotask(run);
  else run();
  if (typeof requestAnimationFrame === "function") {
    requestAnimationFrame(() => restyleButtons(root));
  }
}

export function startButtonRestyleObserver(
  root: HTMLElement | null = typeof document !== "undefined" ? document.documentElement : null
) {
  if (!root || typeof MutationObserver === "undefined" || restyleObserver) return;
  restyleObserver = new MutationObserver((records) => {
    for (const record of records) {
      if (record.type !== "attributes") continue;
      const target = record.target;
      if (!(target instanceof HTMLElement)) continue;
      if (target === root || target.tagName === "BUTTON") {
        scheduleButtonRestyle(root);
        return;
      }
    }
  });
  restyleObserver.observe(root, {
    subtree: true,
    attributes: true,
    attributeFilter: [
      "data-active",
      "data-appearance",
      "data-theme",
      "data-accent",
      "data-chart",
      "data-vibrancy",
    ],
  });
}

export function readAppearanceMirror(
  storage: Pick<Storage, "getItem"> | null = typeof localStorage !== "undefined"
    ? localStorage
    : null
): AppearancePrefs {
  if (!storage) return { ...DEFAULT_APPEARANCE };
  try {
    const raw = storage.getItem(APPEARANCE_MIRROR_KEY);
    if (!raw) return { ...DEFAULT_APPEARANCE };
    return normalizeAppearancePrefs(JSON.parse(raw) as Partial<AppearancePrefs>);
  } catch {
    return { ...DEFAULT_APPEARANCE };
  }
}

export function writeAppearanceMirror(
  prefs: AppearancePrefs,
  storage: Pick<Storage, "setItem"> | null = typeof localStorage !== "undefined"
    ? localStorage
    : null
): void {
  if (!storage) return;
  storage.setItem(APPEARANCE_MIRROR_KEY, JSON.stringify(normalizeAppearancePrefs(prefs)));
}
