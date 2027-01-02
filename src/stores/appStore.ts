import { defaultMonitor } from "../ipc/types";
import { batch, createSignal } from "solid-js";
import { setLocale, type Locale } from "../i18n";
import {
  getSettings,
  saveSettings,
  setProxyMode,
  acceptCoreGeneration,
  getCoreStatus,
  getSystemProxyStatus,
  cancelSystemProxyPacConfirmation,
  setSystemProxy,
} from "../ipc/commands";
import { syncAppearanceFromSettings } from "./appearanceStore";
import type {
  Metric,
  AppSettings,
  CoreStatus,
  SysProxyStatus,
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
import { createNavigationScheduler, preloadPage } from "../utils/pageLoader";

export const KEEP_ALIVE_PAGES: readonly NavPage[] = [
  "overview",
  "connections",
  "proxies",
  "system",
] as const;

const KEEP_ALIVE_SET = new Set<NavPage>(KEEP_ALIVE_PAGES);

export function isKeepAlivePage(page: NavPage): boolean {
  return KEEP_ALIVE_SET.has(page);
}

const [activePage, _setActivePage] = createSignal<NavPage>("overview");
const [committedPage, _setCommittedPage] = createSignal<NavPage>("overview");
const [mountedKeepAlive, setMountedKeepAlive] = createSignal<ReadonlySet<NavPage>>(new Set());
export const [pendingProfileEdits, setPendingProfileEdits] = createSignal(false);
const [settingsTab, setSettingsTab] = createSignal<SettingsTab>("general");
const [windowVisible, setWindowVisible] = createSignal<boolean>(true);
const [commandPaletteOpen, setCommandPaletteOpen] = createSignal<boolean>(false);
const [exportPreviewOpen, setExportPreviewOpen] = createSignal<boolean>(false);

export function isKeepAliveMounted(page: NavPage): boolean {
  return isKeepAlivePage(page) && mountedKeepAlive().has(page);
}

export function ensureKeepAliveMounted(page: NavPage): void {
  if (!isKeepAlivePage(page)) return;
  setMountedKeepAlive((prev) => {
    if (prev.has(page)) return prev;
    const next = new Set(prev);
    next.add(page);
    return next;
  });
}

export function openCommandPalette() {
  setCommandPaletteOpen(true);
}

export function closeCommandPalette() {
  setCommandPaletteOpen(false);
}

const navScheduler = createNavigationScheduler<NavPage>({
  getActive: activePage,
  getCommitted: committedPage,
  isHot: isKeepAliveMounted,
  isVisible: windowVisible,
  onPreload: (next) => {
    void preloadPage(next).catch(() => {});
  },
  onStart: (next, _prev, immediate) => {
    if (!immediate) {
      _setActivePage(next);
    }
  },
  onCommit: (next, prevCommitted) => {
    batch(() => {
      if (next === "overview" && prevCommitted !== "overview") {
        // Refresh open range before activating OverviewPage so returning from another tab never
        // fires a stale query that bypasses SecondRingBuffer; preserve fixed history or frozen paused cutoff.
        if (!isFixedHistoryRange() && (!livePaused() || isLiveRingMode())) {
          bumpRefresh();
        }
      }
      _setActivePage(next);
      _setCommittedPage(next);
    });
  },
});

import.meta.hot?.dispose(navScheduler.cancel);

function setActivePage(next: NavPage, options?: { immediate?: boolean }) {
  navScheduler.navigate(next, options);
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
  sysproxyAutoEnable: false,
  sysproxyGuard: false,
  sysproxyGuardIntervalSec: 30,
  sysproxyBypass: [],
  coreFindProcessMode: "always",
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
    | ((prev: AppSettings) => Partial<AppSettings>),
  discovered = false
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
      const saved = await saveSettings(merged, patch, discovered);
      setAppSettings(saved);
      setLocale(saved.language === "en" ? "en" : "zh");
      if (settingsPatchDepth === 1) {
        syncAppearanceFromSettings(saved);
      }
      return saved;
    } catch (err) {
      // Resynchronize authoritative settings (including revision) in case the backend committed
      // settings before a post-save application error (e.g. OS bypass write or core activation).
      const latest = await getSettings().catch(() => null);
      if (latest) {
        setAppSettings(latest);
        setLocale(latest.language === "en" ? "en" : "zh");
      }
      if (settingsPatchDepth === 1) {
        syncAppearanceFromSettings(latest ?? appSettings());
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
  if (inTauri && !canControlCore()) return false;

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
  committedPage,
  exportPreviewOpen,
  latestTick,
  mountedKeepAlive,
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

export const [coreStatus, setCoreStatus] = createSignal<CoreStatus>();
export const canControlCore = () => coreStatus()?.source === "managed"
  ? !!coreStatus()?.instance && !coreStatus()?.busy
  : latestTick().connected;

export function receiveCoreStatus(status: CoreStatus) {
  const prev = coreStatus();
  if (prev && status.seq < prev.seq) return;
  acceptCoreGeneration(status.generation);
  setCoreStatus(status);
  if (prev && prev.source !== status.source) {
    void getSettings().then(setAppSettings).catch(() => {});
  }
}

export const refreshCoreStatus = () => getCoreStatus().then(receiveCoreStatus);

export const [sysproxyStatus, setSysproxyStatus] = createSignal<SysProxyStatus>();
export const [switchingSysproxy, setSwitchingSysproxy] = createSignal(false);

export function receiveSysProxyStatus(status: SysProxyStatus) {
  const prev = sysproxyStatus();
  if (prev && status.seq < prev.seq) return;
  setSysproxyStatus(status);
}

export const refreshSysProxyStatus = () =>
  getSystemProxyStatus().then(receiveSysProxyStatus);

export const cancelSysProxyPacConfirmation = () =>
  cancelSystemProxyPacConfirmation().then(receiveSysProxyStatus);

export async function toggleSystemProxyFromBar(): Promise<{ ok: boolean; error?: string }> {
  const cur = sysproxyStatus();
  if (switchingSysproxy() || !cur || !cur.supported) return { ok: false };
  if (cur.state === "externalModified" || cur.state === "needsRepair") {
    openSettings("connection");
    return { ok: false };
  }
  const nextEnabled = cur.state !== "active";
  if (nextEnabled && !cur.canEnable) return { ok: false };
  setSwitchingSysproxy(true);
  try {
    const updated = await setSystemProxy(nextEnabled, null);
    receiveSysProxyStatus(updated);
    return { ok: true };
  } catch (err) {
    await refreshSysProxyStatus().catch(() => {});
    openSettings("connection");
    return { ok: false, error: String(err) };
  } finally {
    setSwitchingSysproxy(false);
  }
}
