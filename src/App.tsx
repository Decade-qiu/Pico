import { monitorMetrics, navPages, type NavPage, type Navigation } from "./ipc/types";
import { getWindowSession, mainWindowReady, saveWindowSession, setEditorPending, takePendingNavigation } from "./ipc/commands";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  type JSX,
  Match,
  on,
  onCleanup,
  onMount,
  Show,
  Suspense,
  Switch,
} from "solid-js";
import { CoreServicePrompt } from "./components/settings/CoreServiceSettings";
import { CommandPalette } from "./components/common/CommandPalette";
import { SidebarToggleIcon } from "./components/common/Icons";
import { PageActiveContext } from "./components/layout/pageLifecycle";
import {
  ToolbarHostContext,
  ToolbarWidthContext,
} from "./components/layout/UnifiedToolbar";
import { VibrancySidebar } from "./components/layout/VibrancySidebar";
import { t } from "./i18n";
import { subscribeRealtimeWave } from "./ipc/channels";
import { OverviewPage } from "./pages/OverviewPage";
import {
  activePage,
  closeCommandPalette,
  commandPaletteOpen,
  committedPage,
  ensureKeepAliveMounted,
  isKeepAlivePage,
  loadInitialSettings,
  mountedKeepAlive,
  openCommandPalette,
  pendingProfileEdits,
  receiveCoreStatus,
  receiveSysProxyStatus,
  refreshCoreStatus,
  refreshSysProxyStatus,
  setActivePage,
  setLatestTick,
  setSettingsTab,
  setSystemTarget,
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
import {
  ConnectionsPage,
  createDebouncedFlusher,
  createIdlePreloadQueue,
  EntityProfileDrawer,
  isPageLoaded,
  isTargetLoaded,
  LogsPage,
  PRELOAD_PRIORITY,
  preloadPage,
  preloadTarget,
  ProfilesPage,
  ProxiesPage,
  RoutingAuditPage,
  SettingsPage,
  SystemResourcesPage,
} from "./utils/pageLoader";

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let coreProxyListenerEpoch = 0;
let coreProxyUnlisten: (() => void) | undefined;
let coreProxyBoot: Promise<void> | undefined;

function ensureCoreAndSysProxyListeners(): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  if (coreProxyBoot) return coreProxyBoot;
  const epoch = ++coreProxyListenerEpoch;
  coreProxyBoot = Promise.allSettled([
    listen<import("./ipc/types").CoreStatus>("pico://core-state", ({ payload }) => {
      if (epoch === coreProxyListenerEpoch) receiveCoreStatus(payload);
    }),
    listen<import("./ipc/types").SysProxyStatus>("pico://sysproxy-state", ({ payload }) => {
      if (epoch === coreProxyListenerEpoch) receiveSysProxyStatus(payload);
    }),
  ])
    .then((results) => {
      const release = () => {
        for (const result of results) {
          if (result.status === "fulfilled") result.value();
        }
      };
      if (epoch !== coreProxyListenerEpoch) {
        release();
      } else if (results.some((result) => result.status === "rejected")) {
        // A retry must not duplicate the listener that succeeded.
        release();
        coreProxyBoot = undefined;
      } else {
        coreProxyUnlisten = release;
      }
    });
  return coreProxyBoot;
}

function releaseCoreAndSysProxyListeners() {
  coreProxyListenerEpoch += 1;
  coreProxyBoot = undefined;
  const fn = coreProxyUnlisten;
  coreProxyUnlisten = undefined;
  fn?.();
}

function applyNavigation(target: Navigation, immediate = false) {
  batch(() => {
    if (target.page === "settings" && target.settingsTab) {
      setSettingsTab(target.settingsTab);
    } else if (target.page === "system") {
      setSystemTarget(target.metric && monitorMetrics.includes(target.metric) ? target.metric : undefined);
    }
    setActivePage(target.page, immediate ? { immediate: true } : undefined);
  });
}

// Restore before mounting any page. Explicit tray actions win over the saved page.
export async function prepareMainWindow() {
  // Attach event listeners before the sole initial status pull so no state change is missed
  // and reveal() never triggers a duplicate SCPreferences sysproxy scan.
  const coreAndSysProxyReady = isTauri()
    ? ensureCoreAndSysProxyListeners().then(() =>
        Promise.all([
          refreshCoreStatus().catch(() => {}),
          refreshSysProxyStatus().catch(() => {}),
        ])
      )
    : null;
  const [session, target] = await Promise.all([
    isTauri() ? getWindowSession().catch(() => null) : null,
    isTauri() ? takePendingNavigation().catch(() => null) : null,
    loadInitialSettings(),
    coreAndSysProxyReady,
  ]);
  // A restored system page can start its monitor as soon as its chunk loads.
  // Observe initial visibility before preloading any restored route.
  setWindowVisible(!document.hidden);
  const overrideTarget = target && navPages.includes(target.page) ? target : null;
  const restoredControls =
    session?.controls && overrideTarget
      ? { ...session.controls, page: overrideTarget.page }
      : session?.controls ?? null;
  restoreWindowControls(restoredControls);
  if (overrideTarget) applyNavigation(overrideTarget, true);
  const page = activePage();
  await preloadPage(page);
  return session;
}

function PageLoadingPlaceholder() {
  return (
    <div class="pico-page-placeholder" aria-busy="true">
      <span class="pico-page-placeholder-label">Pico</span>
    </div>
  );
}

function KeepAliveSlot(props: {
  page: NavPage;
  useSuspense?: boolean;
  children: JSX.Element;
}) {
  const isSlotActive = createMemo(
    () => activePage() === props.page && committedPage() === props.page
  );

  return (
    <Show when={isSlotActive() || mountedKeepAlive().has(props.page)}>
      <PageActiveContext.Provider value={isSlotActive}>
        <div
          class={
            isSlotActive()
              ? "flex-1 h-full flex flex-col overflow-hidden min-w-0 min-h-0"
              : "hidden"
          }
          data-page-hidden={isSlotActive() ? undefined : "true"}
        >
          {/* Overview drill-down resources must not suspend the entire page. */}
          {props.useSuspense ? <Suspense>{props.children}</Suspense> : props.children}
        </div>
      </PageActiveContext.Provider>
    </Show>
  );
}

export function App(props: { generation?: number; revision?: number }) {
  // A slow import abandoned mid-navigation must not mount a hidden page
  // or turn a later visit into a false cache hit.
  createEffect(() => {
    const page = committedPage();
    if (activePage() === page && isPageLoaded(page)) ensureKeepAliveMounted(page);
  });

  let revision = props.revision ?? 0;
  let editorRevision = 0;
  createEffect(on(pendingProfileEdits, (pending) => {
    if (props.generation !== undefined) {
      void setEditorPending(props.generation, ++editorRevision, pending).catch(() => {});
    }
  }, { defer: true }));
  createEffect(on(privacyMode, resetProcessFilters, { defer: true }));

  // Debounce rapid control edits (search typing / quick tab clicks) and flush
  // synchronously before window park, hide, pagehide, or cleanup.
  const sessionSaver = createDebouncedFlusher<ReturnType<typeof captureWindowControls>>(
    150,
    (controls) => {
      const generation = props.generation;
      if (generation === undefined) return;
      void saveWindowSession({ generation, revision: ++revision, controls }).catch(() => {});
    }
  );
  // A hidden WKWebView can suspend JS before a close event reaches the page.
  // Mirror only changed controls in native memory while it is still running.
  createEffect(() => {
    const generation = props.generation;
    if (generation === undefined) return;
    const controls = captureWindowControls();
    sessionSaver.schedule(controls);
  });

  const preloadQueue = createIdlePreloadQueue(
    PRELOAD_PRIORITY,
    preloadTarget,
    isTargetLoaded,
    {
      isVisible: windowVisible,
      initialDelayMs: 300,
    }
  );
  createEffect(() => {
    if (windowVisible()) preloadQueue.resume();
    else preloadQueue.pause();
  });
  onCleanup(() => preloadQueue.stop());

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
        preloadQueue.start();
      };
      const timer = window.setTimeout(reveal, 120);
      let frame = requestAnimationFrame(() => { frame = requestAnimationFrame(reveal); });
      onCleanup(() => {
        ready = true;
        window.clearTimeout(timer);
        cancelAnimationFrame(frame);
      });
    } else {
      preloadQueue.start();
    }

    let nativeVisible = true;
    const syncVisibility = () => {
      if (document.hidden) sessionSaver.flush();
      const visible = nativeVisible && !document.hidden;
      if (visible === windowVisible()) return;
      batch(() => {
        if (visible && !isFixedHistoryRange() && !livePaused()) bumpRefresh();
        setWindowVisible(visible);
      });
    };
    const flushOnPageHide = () => sessionSaver.flush();

    let unlistenVis: (() => void) | undefined;
    let unlistenPark: (() => void) | undefined;
    let unlistenNav: (() => void) | undefined;
    let unlistenFullscreen: (() => void) | undefined;
    let disposed = false;

    const applyFullscreen = (fullscreen: boolean) => {
      document.documentElement.dataset.fullscreen = fullscreen ? "true" : "false";
    };

    if (isTauri()) {
      void ensureCoreAndSysProxyListeners();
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
        sessionSaver.flush();
        nativeVisible = false;
        syncVisibility();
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
        if (!nativeVisible) sessionSaver.flush();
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
    syncVisibility();
    window.addEventListener("pagehide", flushOnPageHide);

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
      sessionSaver.flush();
      releaseCoreAndSysProxyListeners();
      unlistenVis?.();
      unlistenPark?.();
      delete document.documentElement.dataset.parked;
      unlistenNav?.();
      unlistenFullscreen?.();
      document.removeEventListener("visibilitychange", syncVisibility);
      window.removeEventListener("pagehide", flushOnPageHide);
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
  const needsWave = createMemo(() => committedPage() === "connections");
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
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w) update(w);
    });
    ro.observe(el);
    onCleanup(() => ro.disconnect());
  });

  const transientPage = createMemo(() => {
    const page = committedPage();
    return isKeepAlivePage(page) ? undefined : page;
  });
  const nonKeepAliveActive = createMemo(() => activePage() === transientPage());
  // Track only the requested chunk. A pending import for an abandoned page
  // must never cover its replacement, or restart the 90 ms fade on commit.
  const showPlaceholder = createMemo(
    () => activePage() !== committedPage() || !isPageLoaded(committedPage())
  );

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
              class="relative flex-1 h-full flex flex-col overflow-hidden min-w-0"
            >
              {/* Tier 1 + Tier 2 lazily mounted Keep-Alive pages */}
              <KeepAliveSlot page="overview">
                <OverviewPage />
              </KeepAliveSlot>
              <KeepAliveSlot page="connections" useSuspense>
                <ConnectionsPage />
              </KeepAliveSlot>
              <KeepAliveSlot page="proxies" useSuspense>
                <ProxiesPage />
              </KeepAliveSlot>
              <KeepAliveSlot page="system" useSuspense>
                <SystemResourcesPage />
              </KeepAliveSlot>

              {/* Destroy-on-leave pages */}
              <Show when={transientPage()} keyed>
                {(page) => (
                  <PageActiveContext.Provider value={nonKeepAliveActive}>
                    <div
                      class={nonKeepAliveActive() ? "flex-1 h-full flex flex-col overflow-hidden min-w-0 min-h-0" : "hidden"}
                      data-page-hidden={nonKeepAliveActive() ? undefined : "true"}
                    >
                      <Suspense>
                        <Switch>
                          <Match when={page === "profiles"}><ProfilesPage /></Match>
                          <Match when={page === "audit"}><RoutingAuditPage /></Match>
                          <Match when={page === "logs"}><LogsPage /></Match>
                          <Match when={page === "settings"}><SettingsPage /></Match>
                        </Switch>
                      </Suspense>
                    </div>
                  </PageActiveContext.Provider>
                )}
              </Show>

              <Show when={showPlaceholder()}>
                <PageLoadingPlaceholder />
              </Show>
            </main>
          </ToolbarWidthContext.Provider>
        </ToolbarHostContext.Provider>
      </div>

      <Show when={profileDrawerOpen()}>
        <Suspense>
          <EntityProfileDrawer />
        </Suspense>
      </Show>
      <CoreServicePrompt />
      <CommandPalette />
    </div>
  );
}
