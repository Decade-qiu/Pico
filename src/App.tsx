import { monitorMetrics, navPages, type Navigation } from "./ipc/types";
import { getWindowSession, mainWindowReady, saveWindowSession, takePendingNavigation } from "./ipc/commands";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { batch, createEffect, createMemo, createSignal, lazy, Match, on, onCleanup, onMount, Show, Switch } from "solid-js";
import { CommandPalette } from "./components/common/CommandPalette";
import { SidebarToggleIcon } from "./components/common/Icons";
import { ToolbarHostContext, ToolbarWidthContext } from "./components/layout/UnifiedToolbar";
import { VibrancySidebar } from "./components/layout/VibrancySidebar";
import { t } from "./i18n";
import { subscribeRealtimeWave } from "./ipc/channels";
import { OverviewPage } from "./pages/OverviewPage";
import {
  activePage,
  closeCommandPalette,
  commandPaletteOpen,
  loadInitialSettings,
  receiveCoreStatus,
  receiveSysProxyStatus,
  refreshCoreStatus,
  refreshSysProxyStatus,
  openCommandPalette,
  setActivePage,
  setSystemTarget,
  setLatestTick,
  setWindowVisible,
  sidebarCollapsed,
  toggleSidebar,
  windowVisible,
} from "./stores/appStore";
import { hydrateWaveHistory, pushWaveTick } from "./stores/connectionsStore";
import { bumpRefresh, isFixedHistoryRange, livePaused } from "./stores/filterStore";
import { privacyMode, togglePrivacyMode } from "./stores/privacyStore";
import { captureWindowControls, resetProcessFilters, restoreWindowControls } from "./stores/windowSession";
import { profileDrawerOpen } from "./stores/profileStore";

const ConnectionsPage = lazy(() =>
  import("./pages/ConnectionsPage").then((m) => ({ default: m.ConnectionsPage }))
);
const ProxiesPage = lazy(() =>
  import("./pages/ProxiesPage").then((m) => ({ default: m.ProxiesPage }))
);
const ProfilesPage = lazy(() =>
  import("./pages/ProfilesPage").then((m) => ({ default: m.ProfilesPage }))
);
const SettingsPage = lazy(() =>
  import("./pages/SettingsPage").then((m) => ({ default: m.SettingsPage }))
);
const LogsPage = lazy(() => import("./pages/LogsPage"));
const SystemResourcesPage = lazy(() => import("./pages/SystemResourcesPage"));
const RoutingAuditPage = lazy(() =>
  import("./pages/RoutingAuditPage").then((m) => ({ default: m.RoutingAuditPage }))
);
const EntityProfileDrawer = lazy(() =>
  import("./components/overview/EntityProfileDrawer").then((m) => ({ default: m.EntityProfileDrawer }))
);

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

function applyNavigation(target: Navigation) {
  batch(() => {
    if (target.page === "system") {
      setSystemTarget(target.metric && monitorMetrics.includes(target.metric) ? target.metric : undefined);
    }
    setActivePage(target.page);
  });
}

// Restore before mounting any page. Explicit tray actions win over the saved page.
export async function prepareMainWindow() {
  const [session, target] = await Promise.all([
    isTauri() ? getWindowSession().catch(() => null) : null,
    isTauri() ? takePendingNavigation().catch(() => null) : null,
    loadInitialSettings(),
    isTauri() ? refreshCoreStatus() : null,
    isTauri() ? refreshSysProxyStatus().catch(() => {}) : null,
  ]);
  restoreWindowControls(session?.controls ?? null);
  if (target && navPages.includes(target.page)) applyNavigation(target);
  const page = activePage();
  const pages = {
    overview: null, connections: ConnectionsPage, proxies: ProxiesPage, profiles: ProfilesPage,
    audit: RoutingAuditPage, settings: SettingsPage, logs: LogsPage, system: SystemResourcesPage,
  };
  await pages[page]?.preload();
  return session;
}

export function App(props: { generation?: number; revision?: number }) {
  let revision = props.revision ?? 0;
  createEffect(on(privacyMode, resetProcessFilters, { defer: true }));
  // A hidden WKWebView can suspend JS before a close event reaches the page.
  // Mirror only changed controls in native memory while it is still running.
  createEffect(() => {
    const generation = props.generation;
    if (generation === undefined) return;
    const controls = captureWindowControls();
    void saveWindowSession({ generation, revision: ++revision, controls }).catch(() => {});
  });

  onMount(() => {
    // Hidden WebViews can throttle animation frames. Keep a bounded fallback
    // after the restored page has mounted, independent of network/data loading.
    const generation = props.generation;
    if (generation !== undefined) {
      let ready = false;
      const reveal = () => {
        if (ready) return;
        ready = true;
        void mainWindowReady(generation).catch(() => {});
      };
      const timer = window.setTimeout(reveal, 120);
      const frame = requestAnimationFrame(() => requestAnimationFrame(reveal));
      onCleanup(() => {
        ready = true;
        window.clearTimeout(timer);
        cancelAnimationFrame(frame);
      });
    }

    let nativeVisible = true;
    const syncVisibility = () => {
      const visible = nativeVisible && !document.hidden;
      if (visible === windowVisible()) return;
      setWindowVisible(visible);
      if (visible && !isFixedHistoryRange() && !livePaused()) bumpRefresh();
    };
    let unlistenCore: (() => void) | undefined;
    let unlistenSysProxy: (() => void) | undefined;
    let unlistenVis: (() => void) | undefined;
    let unlistenPark: (() => void) | undefined;
    let unlistenNav: (() => void) | undefined;
    let unlistenFullscreen: (() => void) | undefined;
    let disposed = false;

    const applyFullscreen = (fullscreen: boolean) => {
      document.documentElement.dataset.fullscreen = fullscreen ? "true" : "false";
    };

    if (isTauri()) {
      void listen<import("./ipc/types").CoreStatus>("pico://core-state", ({payload}) => {
        if (!disposed) receiveCoreStatus(payload);
      }).then((fn) => {
        if (disposed) return fn();
        unlistenCore = fn;
        void refreshCoreStatus();
      });
      void listen<import("./ipc/types").SysProxyStatus>("pico://sysproxy-state", ({ payload }) => {
        if (!disposed) receiveSysProxyStatus(payload);
      }).then((fn) => {
        if (disposed) return fn();
        unlistenSysProxy = fn;
        void refreshSysProxyStatus().catch(() => {});
      });
      void getCurrentWindow()
        .isFullscreen()
        .then((fs) => {
          if (!disposed) applyFullscreen(fs);
        })
        .catch(() => {});

      void listen<boolean>("pico://window-fullscreen", (ev) => {
        if (!disposed) applyFullscreen(Boolean(ev.payload));
      }).then((fn) => {
        if (disposed) fn();
        else unlistenFullscreen = fn;
      });

      void listen("pico://window-park", () => {
        if (disposed) return;
        document.documentElement.dataset.parked = "true";
        // Commit the style change even when the hidden page gets no more frames.
        void document.body.offsetHeight;
      }).then((fn) => {
        if (disposed) fn();
        else unlistenPark = fn;
      });
      void listen<boolean>("pico://window-visible", (ev) => {
        if (disposed) return;
        nativeVisible = Boolean(ev.payload);
        if (nativeVisible) delete document.documentElement.dataset.parked;
        syncVisibility();
      }).then((fn) => {
        if (disposed) fn();
        else unlistenVis = fn;
      });

      let lastId = 0;
      const navigate = (target: Navigation | null) => {
        if (disposed || !target || target.id <= lastId || !navPages.includes(target.page)) return;
        lastId = target.id;
        applyNavigation(target);
      };
      const drain = () => void takePendingNavigation().then(navigate).catch(() => {});
      void listen<Navigation>("pico://navigate", (ev) => {
        navigate(ev.payload);
        drain();
      }).then((fn) => {
        if (disposed) fn();
        else {
          unlistenNav = fn;
          drain();
        }
      });
    }

    document.addEventListener("visibilitychange", syncVisibility);

    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (document.querySelector("dialog.pico-sheet[open], .pico-menu") && !(mod && e.shiftKey && e.key.toLowerCase()==="p")) return;
      if (mod && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (commandPaletteOpen()) closeCommandPalette();
        else openCommandPalette();
        return;
      }
      if (mod && e.shiftKey && e.key.toLowerCase() === "p") {
        e.preventDefault();
        togglePrivacyMode();
        return;
      }
      if (e.metaKey && e.key === ",") {
        e.preventDefault();
        setActivePage("settings");
      } else if (e.metaKey && e.key === "\\") {
        e.preventDefault();
        toggleSidebar();
      } else if (e.metaKey && e.key === "1") {
        e.preventDefault();
        setActivePage("overview");
      } else if (e.metaKey && e.key === "2") {
        e.preventDefault();
        setActivePage("connections");
      } else if (e.metaKey && e.key === "3") {
        e.preventDefault();
        setActivePage("proxies");
      } else if (e.metaKey && e.key === "4") {
        e.preventDefault();
        setActivePage("audit");
      } else if ((e.metaKey || e.ctrlKey) && e.key === "5") {
        e.preventDefault();
        setActivePage("system");
      }
    };
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      disposed = true;
      unlistenCore?.();
      unlistenSysProxy?.();
      unlistenVis?.();
      unlistenPark?.();
      delete document.documentElement.dataset.parked;
      unlistenNav?.();
      unlistenFullscreen?.();
      document.removeEventListener("visibilitychange", syncVisibility);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  // Sync document & window title with Privacy Mode status
  createEffect(() => {
    const title = privacyMode() ? `Pico · ${t("privacy.badge")}` : "Pico";
    document.title = title;
    if (isTauri()) {
      void getCurrentWindow().setTitle(title).catch(() => {});
    }
  });

  // The sidebar needs the live counters on every page. Only the connections
  // chart needs the preceding minute and rolling arrays.
  const needsWave = createMemo(() => activePage() === "connections");
  createEffect(() => {
    if (!windowVisible()) return;

    let unsub: (() => void) | undefined;
    let disposed = false;
    let receivedLiveTick = false;

    const withHistory = needsWave();
    void subscribeRealtimeWave(
      withHistory,
      (tick) => {
        if (!disposed) {
          receivedLiveTick = true;
          batch(() => {
            setLatestTick(tick);
            if (withHistory) pushWaveTick(tick.ts, tick.downRate, tick.upRate);
          });
        }
      },
      (init) => {
        if (!disposed) {
          batch(() => {
            if (!receivedLiveTick) {
              setLatestTick(init.initial);
            }
            if (init.history) hydrateWaveHistory(init.history);
          });
        }
      }
    ).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });

    onCleanup(() => {
      disposed = true;
      unsub?.();
    });
  });

  const [toolbarHost, setToolbarHost] = createSignal<HTMLDivElement>();
  const [toolbarWidth, setToolbarWidth] = createSignal(900);

  createEffect(() => {
    const el = toolbarHost();
    if (!el) return;
    const update = (w: number) => {
      if (w > 0) setToolbarWidth(Math.floor(w));
    };
    update(el.getBoundingClientRect().width);
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w) update(w);
    });
    ro.observe(el);
    onCleanup(() => ro.disconnect());
  });

  return (
    <div class="w-screen h-screen flex flex-col overflow-hidden">
      {/* Unified 48px top bar: fixed macOS traffic lights + stationary sidebar toggle + page toolbar */}
      <div
        data-tauri-drag-region
        data-collapsed={sidebarCollapsed()}
        class="app-topbar"
      >
        <div
          data-tauri-drag-region
          class="app-topbar-left"
        >
          <button
            type="button"
            onClick={toggleSidebar}
            title={sidebarCollapsed() ? t("sidebar.expand") : t("sidebar.collapse")}
            aria-label={sidebarCollapsed() ? t("sidebar.expand") : t("sidebar.collapse")}
            aria-expanded={!sidebarCollapsed()}
            class="macos-icon-btn app-sidebar-toggle"
          >
            <SidebarToggleIcon class="w-[18px] h-[18px] shrink-0" />
          </button>
        </div>

        <div
          ref={setToolbarHost}
          data-tauri-drag-region
          class="app-topbar-main"
        />
      </div>

      {/* Main workspace split below unified top bar */}
      <div class="flex-1 flex min-h-0 overflow-hidden">
        {/* Left translucent macOS NSVisualEffectView vibrancy sidebar */}
        <VibrancySidebar />

        {/* Right main surface: each page portals its contextual controls into the unified top bar */}
        <ToolbarHostContext.Provider value={toolbarHost}>
          <ToolbarWidthContext.Provider value={toolbarWidth}>
            <main
              style={{ background: "var(--surface-canvas)" }}
              class="flex-1 h-full flex flex-col overflow-hidden min-w-0"
            >
              <Switch>
                <Match when={activePage() === "overview"}>
                  <OverviewPage />
                </Match>
                <Match when={activePage() === "connections"}>
                  <ConnectionsPage />
                </Match>
                <Match when={activePage() === "proxies"}>
                  <ProxiesPage />
                </Match>
                <Match when={activePage() === "profiles"}>
                  <ProfilesPage />
                </Match>
                <Match when={activePage() === "audit"}>
                  <RoutingAuditPage />
                </Match>
                <Match when={activePage() === "system"}>
                  <SystemResourcesPage />
                </Match>
                <Match when={activePage() === "logs"}>
                  <LogsPage />
                </Match>
                <Match when={activePage() === "settings"}>
                  <SettingsPage />
                </Match>
              </Switch>
            </main>
          </ToolbarWidthContext.Provider>
        </ToolbarHostContext.Provider>
      </div>

      <Show when={profileDrawerOpen()}>
        <EntityProfileDrawer />
      </Show>
      <CommandPalette />
    </div>
  );
}
