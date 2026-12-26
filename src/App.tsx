import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { batch, createEffect, Match, onCleanup, onMount, Switch } from "solid-js";
import { VibrancySidebar } from "./components/layout/VibrancySidebar";
import { subscribeRealtimeWave } from "./ipc/channels";
import { ConnectionsPage } from "./pages/ConnectionsPage";
import { OverviewPage } from "./pages/OverviewPage";
import { ProxiesPage } from "./pages/ProxiesPage";
import { SettingsPage } from "./pages/SettingsPage";
import {
  activePage,
  loadInitialSettings,
  setActivePage,
  setLatestTick,
  setWindowVisible,
  toggleSidebar,
  windowVisible,
} from "./stores/appStore";
import { hydrateWaveHistory, pushWaveTick } from "./stores/connectionsStore";
import { bumpRefresh, clearAllChips } from "./stores/filterStore";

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
        if (visible) {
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
      if (visible) bumpRefresh();
    };
    document.addEventListener("visibilitychange", onDocVisibility);

    const onKeyDown = (e: KeyboardEvent) => {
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
      } else if (e.key === "Escape" && activePage() === "overview") {
        const tag = (e.target as HTMLElement | null)?.tagName;
        if (tag !== "INPUT" && tag !== "TEXTAREA") {
          clearAllChips();
        }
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
          <Match when={activePage() === "settings"}>
            <SettingsPage />
          </Match>
        </Switch>
      </main>
    </div>
  );
}
