import { getCurrentWindow } from "@tauri-apps/api/window";
import { createSignal } from "solid-js";
import { applyWindowAppearance } from "../ipc/commands";
import type { AppSettings } from "../ipc/types";
import {
  applyAppearanceToDom,
  prefsFromSettings,
  readAppearanceMirror,
  resolveAppearanceState,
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

function currentSystemDark(): boolean {
  return systemPrefersDark(media ?? undefined);
}

async function syncNativeTheme(mode: AppearancePrefs["mode"]) {
  if (!isTauri()) return;
  try {
    await getCurrentWindow().setTheme(mode === "system" ? null : mode);
  } catch {
    // Native chrome is also applied from Rust after settings persist.
  }
}

export function applyAppearancePrefs(prefs: AppearancePrefs, persistMirror = true) {
  const next = resolveAppearanceState(prefs, currentSystemDark());
  setAppearancePrefs(prefs);
  setResolvedAppearance(next);
  applyAppearanceToDom(next);
  if (persistMirror) writeAppearanceMirror(prefs);
  setAppearanceEpoch((n) => n + 1);
  void syncNativeTheme(prefs.mode);
  void applyWindowAppearance({
    appearanceMode: prefs.mode,
    themeId: prefs.themeId,
    vibrancy: prefs.vibrancy,
  }).catch(() => {});
}

export function syncAppearanceFromSettings(settings: AppSettings) {
  applyAppearancePrefs(prefsFromSettings(settings));
}

export function startAppearanceRuntime() {
  if (started || typeof window === "undefined") return;
  started = true;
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
