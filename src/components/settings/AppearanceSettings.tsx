import { For, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import type { AppSettings } from "../../ipc/types";
import { updateAppSettingsPatch } from "../../stores/appStore";
import {
  appearancePrefs,
  applyAppearancePrefs,
  resolvedAppearance,
} from "../../stores/appearanceStore";
import {
  ACCENT_IDS,
  ACCENT_PREVIEW,
  APPEARANCE_MODES,
  CHART_PALETTE_IDS,
  CHART_PREVIEW,
  DEFAULT_APPEARANCE,
  isMacPlatform,
  THEME_IDS,
  THEME_PREVIEW,
  themeSupportsAppearance,
  type AccentId,
  type AppearanceMode,
  type AppearancePrefs,
  type ChartPaletteId,
  type ThemeId,
  type VibrancyMode,
} from "../../utils/appearance";

const MODE_LABEL: Record<AppearanceMode, I18nKey> = {
  system: "appearance.mode.system",
  light: "appearance.mode.light",
  dark: "appearance.mode.dark",
};

const THEME_LABEL: Record<ThemeId, I18nKey> = {
  native: "appearance.theme.native",
  oled: "appearance.theme.oled",
  graphite: "appearance.theme.graphite",
  paper: "appearance.theme.paper",
};

const ACCENT_LABEL: Record<AccentId, I18nKey> = {
  blue: "appearance.accent.blue",
  sky: "appearance.accent.sky",
  indigo: "appearance.accent.indigo",
  purple: "appearance.accent.purple",
  pink: "appearance.accent.pink",
  orange: "appearance.accent.orange",
  green: "appearance.accent.green",
  graphite: "appearance.accent.graphite",
};

const CHART_LABEL: Record<ChartPaletteId, I18nKey> = {
  classic: "appearance.chart.classic",
  blueGreen: "appearance.chart.blueGreen",
  cyanOrange: "appearance.chart.cyanOrange",
  violetTeal: "appearance.chart.violetTeal",
  tealRose: "appearance.chart.tealRose",
  slateAmber: "appearance.chart.slateAmber",
  oliveCopper: "appearance.chart.oliveCopper",
  indigoSand: "appearance.chart.indigoSand",
};

const isMac = isMacPlatform();

async function patchAppearance(patch: Partial<AppearancePrefs>) {
  const next = { ...appearancePrefs(), ...patch };
  applyAppearancePrefs(next);
  const settingsPatch: Partial<AppSettings> = {};
  if (patch.mode !== undefined) settingsPatch.appearanceMode = patch.mode;
  if (patch.themeId !== undefined) settingsPatch.themeId = patch.themeId;
  if (patch.accentId !== undefined) settingsPatch.accentId = patch.accentId;
  if (patch.chartPaletteId !== undefined) settingsPatch.chartPaletteId = patch.chartPaletteId;
  if (patch.vibrancy !== undefined) settingsPatch.vibrancy = patch.vibrancy;
  await updateAppSettingsPatch(settingsPatch);
}

export function AppearanceSettings() {
  const prefs = appearancePrefs;
  const appearance = () => resolvedAppearance().appearance;

  return (
    <div class="space-y-5">
      <section class="space-y-2">
        <div
          class="px-1 text-[11px] font-semibold uppercase tracking-wider"
          style={{ color: "var(--label-tertiary)" }}
        >
          {t("appearance.section.mode")}
        </div>
        <div class="macos-settings-group text-xs">
          <div class="macos-settings-row">
            <div class="min-w-0">
              <div class="font-medium text-[13px]">{t("appearance.mode")}</div>
              <div class="mt-0.5 text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
                {t("appearance.modeDesc")}
              </div>
            </div>
            <div class="macos-segmented shrink-0">
              <For each={APPEARANCE_MODES}>
                {(mode) => (
                  <button
                    type="button"
                    data-active={prefs().mode === mode}
                    onClick={() => void patchAppearance({ mode })}
                    class="macos-segmented-btn !px-3"
                  >
                    {t(MODE_LABEL[mode])}
                  </button>
                )}
              </For>
            </div>
          </div>
        </div>
      </section>

      <section class="space-y-2">
        <div
          class="px-1 text-[11px] font-semibold uppercase tracking-wider"
          style={{ color: "var(--label-tertiary)" }}
        >
          {t("appearance.section.theme")}
        </div>
        <div class="grid grid-cols-2 gap-2.5">
          <For each={THEME_IDS}>
            {(themeId) => {
              const supported = () => themeSupportsAppearance(themeId, appearance());
              const preview = THEME_PREVIEW[themeId];
              return (
                <button
                  type="button"
                  onClick={() => {
                    if (themeId === "oled" && appearance() !== "dark") {
                      void patchAppearance({ themeId, mode: "dark" });
                      return;
                    }
                    if (themeId === "paper" && appearance() !== "light") {
                      void patchAppearance({ themeId, mode: "light" });
                      return;
                    }
                    void patchAppearance({ themeId });
                  }}
                  class="text-left rounded-[14px] p-3 cursor-pointer transition-shadow"
                  style={{
                    background: "var(--surface-card)",
                    "box-shadow":
                      prefs().themeId === themeId
                        ? "0 0 0 1.5px var(--accent)"
                        : "inset 0 0 0 0.5px var(--separator)",
                    opacity: supported() || prefs().themeId === themeId ? 1 : 0.72,
                  }}
                >
                  <div
                    class="h-12 rounded-[10px] overflow-hidden flex"
                    style={{ background: preview.canvas }}
                  >
                    <div class="w-1/3 h-full" style={{ background: preview.card }} />
                    <div class="flex-1 p-2 flex flex-col justify-end gap-1">
                      <div class="h-1.5 rounded-full" style={{ background: preview.down, width: "78%" }} />
                      <div class="h-1.5 rounded-full" style={{ background: preview.up, width: "54%" }} />
                    </div>
                  </div>
                  <div class="mt-2 flex items-center justify-between gap-2">
                    <span class="text-[12.5px] font-medium">{t(THEME_LABEL[themeId])}</span>
                    <span
                      class="w-2.5 h-2.5 rounded-full"
                      style={{ background: preview.accent }}
                    />
                  </div>
                  <Show when={!supported()}>
                    <div class="mt-1 text-[10.5px]" style={{ color: "var(--label-tertiary)" }}>
                      {themeId === "oled"
                        ? t("appearance.theme.oledHint")
                        : t("appearance.theme.paperHint")}
                    </div>
                  </Show>
                </button>
              );
            }}
          </For>
        </div>
      </section>

      <section class="space-y-2">
        <div
          class="px-1 text-[11px] font-semibold uppercase tracking-wider"
          style={{ color: "var(--label-tertiary)" }}
        >
          {t("appearance.section.accent")}
        </div>
        <div class="macos-settings-group text-xs">
          <div class="macos-settings-row !items-start">
            <div class="min-w-0 pt-0.5">
              <div class="font-medium text-[13px]">{t("appearance.accent")}</div>
              <div class="mt-0.5 text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
                {t("appearance.accentDesc")}
              </div>
            </div>
            <div class="flex items-center gap-1.5 flex-wrap justify-end max-w-[312px]">
              <For each={ACCENT_IDS}>
                {(accentId) => (
                  <button
                    type="button"
                    title={t(ACCENT_LABEL[accentId])}
                    aria-label={t(ACCENT_LABEL[accentId])}
                    onClick={() => void patchAppearance({ accentId })}
                    class="w-6 h-6 rounded-full cursor-pointer"
                    style={{
                      background: ACCENT_PREVIEW[accentId],
                      "box-shadow":
                        prefs().accentId === accentId
                          ? "0 0 0 2px var(--surface-canvas), 0 0 0 3.5px var(--accent)"
                          : "inset 0 0 0 0.5px rgba(0,0,0,0.12)",
                    }}
                  />
                )}
              </For>
            </div>
          </div>
        </div>
      </section>

      <section class="space-y-2">
        <div
          class="px-1 text-[11px] font-semibold uppercase tracking-wider"
          style={{ color: "var(--label-tertiary)" }}
        >
          {t("appearance.section.chart")}
        </div>
        <div class="macos-settings-group text-xs">
          <For each={CHART_PALETTE_IDS}>
            {(chartPaletteId) => (
              <button
                type="button"
                onClick={() => void patchAppearance({ chartPaletteId })}
                class="macos-settings-row w-full text-left cursor-pointer"
              >
                <div class="min-w-0">
                  <div class="font-medium text-[13px]">{t(CHART_LABEL[chartPaletteId])}</div>
                </div>
                <div class="flex items-center gap-2 shrink-0">
                  <span
                    class="w-10 h-1.5 rounded-full"
                    style={{ background: CHART_PREVIEW[chartPaletteId].down }}
                  />
                  <span
                    class="w-10 h-1.5 rounded-full"
                    style={{ background: CHART_PREVIEW[chartPaletteId].up }}
                  />
                  <span
                    class="w-2 h-2 rounded-full"
                    style={{
                      background:
                        prefs().chartPaletteId === chartPaletteId
                          ? "var(--accent)"
                          : "var(--surface-control)",
                    }}
                  />
                </div>
              </button>
            )}
          </For>
        </div>
      </section>

      <Show when={isMac}>
        <section class="space-y-2">
          <div
            class="px-1 text-[11px] font-semibold uppercase tracking-wider"
            style={{ color: "var(--label-tertiary)" }}
          >
            {t("appearance.section.vibrancy")}
          </div>
          <div class="macos-settings-group text-xs">
            <div class="macos-settings-row">
              <div class="min-w-0">
                <div class="font-medium text-[13px]">{t("appearance.vibrancy")}</div>
                <div class="mt-0.5 text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
                  {t("appearance.vibrancyDesc")}
                </div>
              </div>
              <div class="macos-segmented shrink-0">
                <For each={["auto", "on", "off"] as VibrancyMode[]}>
                  {(vibrancy) => (
                    <button
                      type="button"
                      data-active={prefs().vibrancy === vibrancy}
                      onClick={() => void patchAppearance({ vibrancy })}
                      class="macos-segmented-btn !px-3"
                    >
                      {t(
                        vibrancy === "auto"
                          ? "appearance.vibrancy.auto"
                          : vibrancy === "on"
                          ? "appearance.vibrancy.on"
                          : "appearance.vibrancy.off"
                      )}
                    </button>
                  )}
                </For>
              </div>
            </div>
          </div>
        </section>
      </Show>

      <div class="flex justify-end">
        <button
          type="button"
          onClick={() => void patchAppearance({ ...DEFAULT_APPEARANCE })}
          class="px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer"
          style={{
            background: "var(--surface-control)",
            color: "var(--label-primary)",
          }}
        >
          {t("appearance.reset")}
        </button>
      </div>
    </div>
  );
}
