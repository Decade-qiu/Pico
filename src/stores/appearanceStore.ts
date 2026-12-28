import { getCurrentWindow } from "@tauri-apps/api/window";
import { createSignal } from "solid-js";
import { applyWindowAppearance } from "../ipc/commands";
import type { AppSettings } from "../ipc/types";
import {
  applyAppearanceToDom,
  isMacPlatform,
  prefsFromSettings,
  readAppearanceMirror,
  resolveAppearanceState,
  resolveEffectiveTheme,
  startButtonRestyleObserver,
  systemPrefersDark,
  writeAppearanceMirror,
  type AppearancePrefs,
  type ResolvedAppearanceState,
} from "../utils/appearance";

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const [appearancePrefs, setAppearancePrefs] = createSignal<AppearancePrefs>(readAppearanceMirror());
const [resolvedAppearance, setResolvedAppearance] = createSignal<ResolvedAppearanceState>(
  resolveAppearanceState(appearancePrefs(), systemPrefersDark())
);
const [appearanceEpoch, setAppearanceEpoch] = createSignal(0);

let media: MediaQueryList | null = null;
let started = false;
let applied = false;

function currentSystemDark(): boolean {
  return systemPrefersDark(media ?? undefined);
}

function samePrefs(a: AppearancePrefs, b: AppearancePrefs): boolean {
  return (
    a.mode === b.mode &&
    a.themeId === b.themeId &&
    a.accentId === b.accentId &&
    a.chartPaletteId === b.chartPaletteId &&
    a.vibrancy === b.vibrancy
  );
}

function sameVisualState(a: ResolvedAppearanceState, b: ResolvedAppearanceState): boolean {
  return (
    a.appearance === b.appearance &&
    resolveEffectiveTheme(a.themeId, a.appearance) ===
      resolveEffectiveTheme(b.themeId, b.appearance) &&
    a.accentId === b.accentId &&
    a.chartPaletteId === b.chartPaletteId &&
    a.vibrancyOn === b.vibrancyOn
  );
}

export function applyAppearancePrefs(prefs: AppearancePrefs, persistMirror = true) {
  const prevPrefs = appearancePrefs();
  const prevResolved = resolvedAppearance();
  const next = resolveAppearanceState(prefs, currentSystemDark());
  const prefsChanged = !samePrefs(prevPrefs, prefs);
  const visualChanged = !sameVisualState(prevResolved, next);
  const nativeChanged =
    prevPrefs.mode !== prefs.mode || prevResolved.vibrancyOn !== next.vibrancyOn;

  if (applied && !prefsChanged && !visualChanged) {
    return;
  }

  const firstApply = !applied;
  applied = true;

  if (prefsChanged) {
    setAppearancePrefs(prefs);
  }
  if (prefsChanged || visualChanged) {
    setResolvedAppearance(next);
  }
  if (firstApply || visualChanged) {
    applyAppearanceToDom(next);
  }
  if (persistMirror && (firstApply || prefsChanged)) {
    writeAppearanceMirror(prefs);
  }
  if (!firstApply && visualChanged) {
    setAppearanceEpoch((n) => n + 1);
  }
  if (firstApply || nativeChanged) {
    void applyWindowAppearance({
      appearanceMode: prefs.mode,
      themeId: prefs.themeId,
      vibrancy: prefs.vibrancy,
    }).catch(() => {});
  }
}

export function syncAppearanceFromSettings(settings: AppSettings) {
  applyAppearancePrefs(prefsFromSettings(settings));
}

export function startAppearanceRuntime() {
  if (started || typeof window === "undefined") return;
  started = true;
  if (!document.documentElement.dataset.platform) {
    document.documentElement.dataset.platform = isMacPlatform() ? "macos" : "other";
  }
  media = window.matchMedia("(prefers-color-scheme: dark)");
  startButtonRestyleObserver();
  applyAppearancePrefs(appearancePrefs(), false);
  const onChange = () => {
    if (appearancePrefs().mode === "system") {
      applyAppearancePrefs(appearancePrefs(), false);
    }
  };
  media.addEventListener("change", onChange);
  if (isTauri()) {
    void getCurrentWindow()
      .onThemeChanged(() => {
        if (appearancePrefs().mode === "system") {
          applyAppearancePrefs(appearancePrefs(), false);
        }
      })
      .catch(() => {});
  }
}

export { appearanceEpoch, appearancePrefs, resolvedAppearance };
