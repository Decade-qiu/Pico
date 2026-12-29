import { defaultMonitor } from "../ipc/types";
import { batch, createSignal } from "solid-js";
import { setLocale, type Locale } from "../i18n";
import { getSettings, saveSettings, setProxyMode } from "../ipc/commands";
import { syncAppearanceFromSettings } from "./appearanceStore";
import type {
  Metric,
  AppSettings,
  NavPage,
  RealtimeWaveTick,
  RoutingMode,
  SettingsTab,
} from "../ipc/types";
import { normalizeRoutingMode } from "../utils/proxies";
import { setConnSearch, setConnTab } from "./connectionsStore";
import {
  bumpRefresh,
  isFixedHistoryRange,
  isLiveRingMode,
  livePaused,
} from "./filterStore";

const [activePage, _setActivePage] = createSignal<NavPage>("overview");
const [settingsTab, setSettingsTab] = createSignal<SettingsTab>("connection");
const [windowVisible, setWindowVisible] = createSignal<boolean>(true);
const [commandPaletteOpen, setCommandPaletteOpen] = createSignal<boolean>(false);
const [exportPreviewOpen, setExportPreviewOpen] = createSignal<boolean>(false);

export function openCommandPalette() {
  setCommandPaletteOpen(true);
}

export function closeCommandPalette() {
  setCommandPaletteOpen(false);
}

function setActivePage(next: NavPage) {
  const prev = activePage();
  batch(() => {
    if (next === "overview" && prev !== "overview") {
      // Refresh open range before mounting OverviewPage so returning from another tab never
      // fires a stale query that bypasses SecondRingBuffer; preserve fixed history or frozen paused cutoff.
      if (!isFixedHistoryRange() && (!livePaused() || isLiveRingMode())) {
        bumpRefresh();
      }
    }
    _setActivePage(next);
  });
}

const initialCollapsed =
  typeof localStorage !== "undefined" && localStorage.getItem("pico.sidebarCollapsed") === "1";
const [sidebarCollapsed, _setSidebarCollapsed] = createSignal<boolean>(initialCollapsed);

export function setSidebarCollapsed(next: boolean) {
  _setSidebarCollapsed(next);
  if (typeof localStorage !== "undefined") {
    localStorage.setItem("pico.sidebarCollapsed", next ? "1" : "0");
  }
}

export function toggleSidebar() {
  setSidebarCollapsed(!sidebarCollapsed());
}

export function openSettings(tab?: SettingsTab) {
  if (tab) setSettingsTab(tab);
  setActivePage("settings");
}

export function inspectInConnections(searchTerm: string) {
  setConnTab("active");
  setConnSearch(searchTerm);
  setActivePage("connections");
}

const [appSettings, setAppSettings] = createSignal<AppSettings>({
  controllerUrl: "http://127.0.0.1:9090",
  socketPath: "",
  secret: "",
  autoStart: false,
  showTraySpeed: false,
  monitor: defaultMonitor(),
  retentionMinuteDays: 7,
  retentionHourDays: 90,
  language: "zh",
  overviewRefreshSec: 1,
  delayTestUrl: "http://www.gstatic.com/generate_204",
  delayTestTimeoutMs: 5000,
  hideUnavailableNodes: false,
  proxySortMode: "default",
  privacyMode: false,
  favoriteNodes: [],
  recentProxySwitches: [],
  appearanceMode: "system",
  themeId: "native",
  accentId: "blue",
  chartPaletteId: "classic",
  vibrancy: "auto",
});

export async function loadInitialSettings() {
  try {
    const cfg = await getSettings();
    setAppSettings(cfg);
    setLocale(cfg.language === "en" ? "en" : "zh");
    syncAppearanceFromSettings(cfg);
  } catch {
    // ignore fallback
  }
}

let settingsPatchQueue: Promise<unknown> = Promise.resolve();
let settingsPatchDepth = 0;

export function updateAppSettingsPatch(
  patchOrUpdater:
    | Partial<AppSettings>
    | ((prev: AppSettings) => Partial<AppSettings>)
): Promise<AppSettings> {
  settingsPatchDepth += 1;
  const run = async (): Promise<AppSettings> => {
    try {
      const current = appSettings();
      const patch =
        typeof patchOrUpdater === "function"
          ? patchOrUpdater(current)
          : patchOrUpdater;
      const merged: AppSettings = { ...current, ...patch };
      if (patch.language) {
        setLocale(patch.language as Locale);
      }
      const saved = await saveSettings(merged);
      setAppSettings(saved);
      setLocale(saved.language === "en" ? "en" : "zh");
      if (settingsPatchDepth === 1) {
        syncAppearanceFromSettings(saved);
      }
      return saved;
    } catch (err) {
      if (settingsPatchDepth === 1) {
        syncAppearanceFromSettings(appSettings());
      }
      throw err;
    } finally {
      settingsPatchDepth -= 1;
    }
  };
  const next = settingsPatchQueue.then(run, run);
  settingsPatchQueue = next.catch(() => {});
  return next;
}

const [latestTick, setLatestTick] = createSignal<RealtimeWaveTick>({
  ts: Math.floor(Date.now() / 1000),
  upRate: 0,
  downRate: 0,
  todayProxyUp: 0,
  todayProxyDown: 0,
  todayDirectUp: 0,
  todayDirectDown: 0,
  activeConns: 0,
  coreMemoryBytes: 0,
  connected: false,
  backendMode: "Rule",
  findProcessOff: false,
});

const [switchingRoutingMode, setSwitchingRoutingMode] = createSignal<RoutingMode | null>(null);
const [routingModeError, setRoutingModeError] = createSignal<string | null>(null);
let routingModeErrTimer: number | undefined;

export function routingMode(): RoutingMode {
  return normalizeRoutingMode(latestTick().backendMode);
}

export async function switchRoutingMode(target: RoutingMode): Promise<boolean> {
  if (switchingRoutingMode() || routingMode() === target) return false;
  const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  if (inTauri && !latestTick().connected) return false;

  setSwitchingRoutingMode(target);
  setRoutingModeError(null);
  if (routingModeErrTimer !== undefined) {
    window.clearTimeout(routingModeErrTimer);
    routingModeErrTimer = undefined;
  }

  try {
    const displayMode = await setProxyMode(target);
    setLatestTick((prev) => ({ ...prev, backendMode: displayMode }));
    return true;
  } catch (err) {
    setRoutingModeError(String(err));
    routingModeErrTimer = window.setTimeout(() => {
      setRoutingModeError(null);
      routingModeErrTimer = undefined;
    }, 3200);
    return false;
  } finally {
    setSwitchingRoutingMode(null);
  }
}

export {
  activePage,
  appSettings,
  commandPaletteOpen,
  exportPreviewOpen,
  latestTick,
  routingModeError,
  setActivePage,
  setAppSettings,
  setExportPreviewOpen,
  setLatestTick,
  setSettingsTab,
  setWindowVisible,
  settingsTab,
  sidebarCollapsed,
  switchingRoutingMode,
  windowVisible,
};

export const [systemTarget, setSystemTarget] = createSignal<Metric | undefined>(undefined, { equals: false });
export const [focusMonitorSettings, setFocusMonitorSettings] = createSignal(false);
