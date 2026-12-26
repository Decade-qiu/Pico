import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { batch, createEffect, lazy, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { CommandPalette } from "./components/common/CommandPalette";
import { VibrancySidebar } from "./components/layout/VibrancySidebar";
import { t } from "./i18n";
import { subscribeRealtimeWave } from "./ipc/channels";
import { ConnectionsPage } from "./pages/ConnectionsPage";
import { OverviewPage } from "./pages/OverviewPage";
import { ProxiesPage } from "./pages/ProxiesPage";
import { SettingsPage } from "./pages/SettingsPage";
import {
  activePage,
  closeCommandPalette,
  commandPaletteOpen,
  loadInitialSettings,
  openCommandPalette,
  setActivePage,
  setLatestTick,
  setWindowVisible,
  toggleSidebar,
  windowVisible,
} from "./stores/appStore";
import { hydrateWaveHistory, pushWaveTick } from "./stores/connectionsStore";
import { bumpRefresh, isFixedHistoryRange, livePaused } from "./stores/filterStore";
import { privacyMode, togglePrivacyMode } from "./stores/privacyStore";
import { profileDrawerOpen } from "./stores/profileStore";

const RoutingAuditPage = lazy(() =>
  import("./pages/RoutingAuditPage").then((m) => ({ default: m.RoutingAuditPage }))
);
const EntityProfileDrawer = lazy(() =>
  import("./components/overview/EntityProfileDrawer").then((m) => ({ default: m.EntityProfileDrawer }))
);

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export function App() {
  onMount(() => {
    void loadInitialSettings();

    // Reveal main window cleanly after first paint to eliminate cold-start gray flash
    if (isTauri()) {
      requestAnimationFrame(() => {
        const win = getCurrentWindow();
        void win.show().then(() => win.setFocus());
      });
    }

    let unlistenVis: (() => void) | undefined;
    let unlistenNav: (() => void) | undefined;
    let disposed = false;

    if (isTauri()) {
      void listen<boolean>("pico://window-visible", (ev) => {
        if (disposed) return;
        const visible = Boolean(ev.payload);
        setWindowVisible(visible);
        if (visible && !isFixedHistoryRange() && !livePaused()) {
          bumpRefresh();
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenVis = fn;
      });

      void listen<string>("pico://navigate", (ev) => {
        if (disposed) return;
        if (
          ev.payload === "overview" ||
          ev.payload === "connections" ||
          ev.payload === "proxies" ||
          ev.payload === "settings"
        ) {
          setActivePage(ev.payload);
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenNav = fn;
      });
    }

    const onDocVisibility = () => {
      const visible = !document.hidden;
      setWindowVisible(visible);
      if (visible && !isFixedHistoryRange() && !livePaused()) bumpRefresh();
    };
    document.addEventListener("visibilitychange", onDocVisibility);

    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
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
      }
    };
    window.addEventListener("keydown", onKeyDown);

    onCleanup(() => {
      disposed = true;
      unlistenVis?.();
      unlistenNav?.();
      document.removeEventListener("visibilitychange", onDocVisibility);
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

  // Only keep the Tauri realtime wave IPC channel alive while the window is visible;
  // hiding the window unsubscribes immediately so WebKit drops to 0% CPU and Rust switches to 30s headless flush.
  createEffect(() => {
    if (!windowVisible()) return;

    let unsub: (() => void) | undefined;
    let disposed = false;
    let receivedLiveTick = false;

    void subscribeRealtimeWave(
      (tick) => {
        if (!disposed) {
          receivedLiveTick = true;
          batch(() => {
            setLatestTick(tick);
            pushWaveTick(tick.ts, tick.downRate, tick.upRate);
          });
        }
      },
      (init) => {
        if (!disposed) {
          batch(() => {
            if (!receivedLiveTick) {
              setLatestTick(init.initial);
            }
            hydrateWaveHistory(init.history);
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

  return (
    <div class="w-screen h-screen flex overflow-hidden">
      {/* Left translucent macOS NSVisualEffectView vibrancy sidebar */}
      <VibrancySidebar />

      {/* Right main surface: each page owns its unified 52px pinned toolbar */}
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
          <Match when={activePage() === "audit"}>
            <RoutingAuditPage />
          </Match>
          <Match when={activePage() === "settings"}>
            <SettingsPage />
          </Match>
        </Switch>
      </main>

      <Show when={profileDrawerOpen()}>
        <EntityProfileDrawer />
      </Show>
      <CommandPalette />
    </div>
  );
}
