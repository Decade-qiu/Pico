import { batch, createEffect, createMemo, createSignal, For, onCleanup, Show, untrack } from "solid-js";
import { RealtimeWave } from "../components/charts/RealtimeWave";
import { CloseIcon, PauseIcon, PlayIcon, SearchIcon } from "../components/common/Icons";
import { TrafficSearchInput } from "../components/common/TrafficSearchInput";
import { UnifiedToolbar, useToolbarWidth } from "../components/layout/UnifiedToolbar";
import { VirtualConnTable } from "../components/tables/VirtualConnTable";
import { locale, t, type I18nKey } from "../i18n";
import { subscribeConnectionsView } from "../ipc/channels";
import { closeConnections } from "../ipc/commands";
import type { ConnViewQuery, LiveConnItem, ProtocolFilter, RealtimeWaveTick } from "../ipc/types";
import { usePageVisible } from "../components/layout/pageLifecycle";
import { latestTick } from "../stores/appStore";
import {
  connOnlyProxy,
  connPaused,
  connProtocol,
  connSearch,
  connSortBy,
  connTab,
  setConnOnlyProxy,
  setConnPaused,
  setConnProtocol,
  setConnSearch,
  setConnSortBy,
  setConnTab,
  waveHistory,
  type ConnSortBy,
} from "../stores/connectionsStore";
import { formatBytes, formatRate } from "../utils/format";

const SORT_OPTIONS: { id: ConnSortBy; labelKey: I18nKey }[] = [
  { id: "rate", labelKey: "conn.sort.rate" },
  { id: "total", labelKey: "conn.sort.total" },
  { id: "time", labelKey: "conn.sort.time" },
];

export function ConnectionsPage() {
  const pageVisible = usePageVisible();
  const counters = createMemo<RealtimeWaveTick>((prev) => pageVisible() ? latestTick() : prev, latestTick());
  const toolbarWidth = useToolbarWidth();
  const [debouncedSearch, setDebouncedSearch] = createSignal(connSearch());
  const [confirmCloseAll, setConfirmCloseAll] = createSignal(false);
  const [items, setItems] = createSignal<LiveConnItem[]>([]);
  // A paused view needs one frame for the current query, including searches
  // sent from another page. Returning to an unchanged paused view needs none.
  const [displayedQuery, setDisplayedQuery] = createSignal<ConnViewQuery>();

  const compactToolbar = createMemo(
    () => toolbarWidth() < (locale() === "en" ? 560 : 540)
  );

  createEffect(() => {
    const val = connSearch();
    if (!pageVisible()) {
      setDebouncedSearch(val);
      return;
    }
    if (val === untrack(debouncedSearch)) return;
    const timer = window.setTimeout(() => setDebouncedSearch(val), 180);
    onCleanup(() => window.clearTimeout(timer));
  });

  createEffect(() => {
    if (!pageVisible() || connTab() !== "active") {
      setConfirmCloseAll(false);
      return;
    }
    if (!confirmCloseAll()) return;
    const timer = window.setTimeout(() => setConfirmCloseAll(false), 3000);
    onCleanup(() => window.clearTimeout(timer));
  });

  const query = createMemo<ConnViewQuery>(() => {
    const proto = connProtocol();
    return {
      tab: connTab(),
      onlyProxy: connOnlyProxy(),
      protocol: proto === "all" ? undefined : proto,
      search: debouncedSearch(),
      sortBy: connSortBy(),
      desc: true,
      limit: 300,
    };
  });

  createEffect(() => {
    if (!pageVisible()) return;
    const current = query();
    // Do not offer close actions for the previous tab or search results.
    if (untrack(displayedQuery) !== current) {
      setConfirmCloseAll(false);
      setItems((prev) => prev.length ? [] : prev);
    }
    if (connPaused() && displayedQuery() === current) return;
    let unsub: (() => void) | undefined;
    let disposed = false;

    void subscribeConnectionsView(current, (frame) => {
      if (disposed) return;
      batch(() => {
        setItems(frame);
        setDisplayedQuery(current);
      });
    }).then((fn) => {
      if (disposed) fn();
      else unsub = fn;
    });

    onCleanup(() => {
      disposed = true;
      unsub?.();
    });
  });

  const peakRate = createMemo(() => {
    const [, down, up] = waveHistory();
    let peak = 0;
    for (let i = 0; i < down.length; i++) {
      const v = Math.max(down[i] ?? 0, up[i] ?? 0);
      if (v > peak) peak = v;
    }
    return peak;
  });

  const handleCloseSingle = async (id: string) => {
    await closeConnections([id]);
  };

  const handleCloseAllVisible = async () => {
    if (connTab() !== "active" || items().length === 0) return;
    if (!confirmCloseAll()) {
      setConfirmCloseAll(true);
      return;
    }
    setConfirmCloseAll(false);
    await closeConnections(items().map((i) => i.id));
  };

  return (
    <div class="h-full flex flex-col overflow-hidden">
      {/* Pinned 52px Unified macOS Toolbar: Page-level view switch & stream actions only */}
      <UnifiedToolbar
        title={t("conn.title")}
        leftExtra={
          <div class="flex items-center gap-2 shrink-0">
            <span
              class="px-2 py-0.5 rounded-full text-micro font-medium tabular-nums"
              style={{
                background: "var(--surface-control)",
                color: "var(--label-secondary)",
              }}
            >
              {items().length}
            </span>

            {/* Active / Closed Segmented Control */}
            <div class="macos-segmented">
              <button
                type="button"
                data-active={connTab() === "active"}
                onClick={() => setConnTab("active")}
                class={`macos-segmented-btn ${compactToolbar() ? "!px-2" : ""}`}
              >
                {t("conn.tab.active")}
              </button>
              <button
                type="button"
                data-active={connTab() === "closed"}
                onClick={() => setConnTab("closed")}
                class={`macos-segmented-btn ${compactToolbar() ? "!px-2" : ""}`}
              >
                {t("conn.tab.closed")}
              </button>
            </div>
          </div>
        }
        right={
          <>
            {/* Pause / Resume Button */}
            <button
              type="button"
              onClick={() => setConnPaused(!connPaused())}
              title={connPaused() ? t("conn.paused") : t("conn.pause")}
              class={`inline-flex items-center justify-center gap-1.5 rounded-lg text-control font-medium border transition-colors cursor-pointer ${
                compactToolbar() ? "w-7 h-7 p-0" : "px-2.5 py-1"
              }`}
              style={{
                background: connPaused()
                  ? "var(--status-warn-soft)"
                  : "var(--surface-control)",
                "border-color": connPaused()
                  ? "rgba(199, 119, 0, 0.28)"
                  : "var(--separator)",
                color: connPaused() ? "var(--status-warn)" : "var(--label-secondary)",
              }}
            >
              <Show when={connPaused()} fallback={<PauseIcon class="w-3 h-3" />}>
                <PlayIcon class="w-3 h-3" />
              </Show>
              <Show when={!compactToolbar()}>
                <span>{connPaused() ? t("conn.paused") : t("conn.pause")}</span>
              </Show>
            </button>

            {/* Close Visible Connections (two-step confirm) */}
            <Show when={connTab() === "active"}>
              <button
                type="button"
                disabled={items().length === 0}
                onClick={handleCloseAllVisible}
                class="px-2.5 py-1 rounded-lg text-control font-medium transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed whitespace-nowrap"
                style={{
                  background: confirmCloseAll()
                    ? "var(--status-danger)"
                    : "var(--status-danger-soft)",
                  color: confirmCloseAll() ? "#ffffff" : "var(--status-danger)",
                }}
              >
                {confirmCloseAll()
                  ? `${t("conn.confirmClose")} (${items().length})?`
                  : t("conn.closeVisible")}
              </button>
            </Show>
          </>
        }
      />

      {/* Body: Live Oscilloscope + Table Filter/Sort Bar + Virtualized Connection List */}
      <div class="flex-1 flex flex-col overflow-hidden px-5 py-3.5 gap-3">
        {/* Live Speed Oscilloscope Card */}
        <section class="macos-card px-4 pt-3 pb-2.5 shrink-0">
          <div class="flex flex-wrap items-center justify-between gap-2 mb-1.5 text-control tabular-nums">
            <div class="flex items-center gap-4">
              <div class="inline-flex items-center gap-1.5 min-w-[104px]">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  style={{ background: "var(--metric-down)" }}
                />
                <span class="font-semibold" style={{ color: "var(--metric-down)" }}>
                  ↓ {formatRate(counters().downRate)}
                </span>
              </div>
              <div class="inline-flex items-center gap-1.5 min-w-[104px]">
                <span
                  class="w-2 h-2 rounded-full shrink-0"
                  style={{ background: "var(--metric-up)" }}
                />
                <span class="font-semibold" style={{ color: "var(--metric-up)" }}>
                  ↑ {formatRate(counters().upRate)}
                </span>
              </div>
            </div>

            <div
              class="flex items-center gap-3 text-control"
              style={{ color: "var(--label-secondary)" }}
            >
              <span>
                {t("conn.peakRate")}:{" "}
                <strong style={{ color: "var(--label-primary)" }}>
                  {formatRate(peakRate())}
                </strong>
              </span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span>
                {t("conn.activeConns")}:{" "}
                <strong style={{ color: "var(--label-primary)" }}>
                  {counters().activeConns}
                </strong>
              </span>
              <span style={{ color: "var(--label-tertiary)" }}>·</span>
              <span>
                {t("conn.coreMemory")}:{" "}
                <strong style={{ color: "var(--label-primary)" }}>
                  {formatBytes(counters().coreMemoryBytes)}
                </strong>
              </span>
            </div>
          </div>

          <RealtimeWave history={waveHistory()} />
        </section>

        {/* Secondary Table Toolbar: Search, Protocol/Scope Filter & Sort */}
        <div class="flex flex-wrap items-center justify-between gap-2 shrink-0">
          {/* Search Field */}
          <div class="relative flex-1 min-w-[180px] max-w-[320px]">
            <SearchIcon class="w-3.5 h-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none opacity-55" />
            <TrafficSearchInput
              value={connSearch()}
              onInput={setConnSearch}
              placeholder={t("conn.searchPlaceholder")}
              class="macos-input w-full pl-7 pr-6 py-1 text-control"
            />
            <Show when={connSearch().length > 0}>
              <button
                type="button"
                onClick={() => setConnSearch("")}
                class="absolute right-1.5 top-1/2 -translate-y-1/2 p-0.5 opacity-60 hover:opacity-100 cursor-pointer"
              >
                <CloseIcon class="w-2.5 h-2.5" />
              </button>
            </Show>
          </div>

          {/* Filter & Sort Controls */}
          <div class="flex flex-wrap items-center gap-2">
            {/* Protocol Filter Segmented Control (All / TCP / UDP) */}
            <div class="macos-segmented">
              <For each={["all", "tcp", "udp"] as ProtocolFilter[]}>
                {(proto) => (
                  <button
                    type="button"
                    data-active={connProtocol() === proto}
                    onClick={() => setConnProtocol(proto)}
                    class="macos-segmented-btn !px-2"
                  >
                    {proto === "all" ? t("scope.all") : proto.toUpperCase()}
                  </button>
                )}
              </For>
            </div>

            {/* Proxy Only Filter Toggle */}
            <button
              type="button"
              onClick={() => setConnOnlyProxy(!connOnlyProxy())}
              class="px-2.5 py-1 rounded-lg text-control font-medium border transition-colors cursor-pointer whitespace-nowrap"
              style={{
                background: connOnlyProxy()
                  ? "var(--accent-soft)"
                  : "var(--surface-control)",
                "border-color": connOnlyProxy()
                  ? "var(--accent-border)"
                  : "var(--separator)",
                color: connOnlyProxy() ? "var(--accent)" : "var(--label-secondary)",
              }}
            >
              {t("conn.onlyProxy")}
            </button>

            <span
              class="hidden sm:inline-block w-px h-4 shrink-0"
              style={{ background: "var(--separator)" }}
            />

            {/* Sort Segmented Control */}
            <div class="macos-segmented">
              <For each={SORT_OPTIONS}>
                {(opt) => (
                  <button
                    type="button"
                    data-active={connSortBy() === opt.id}
                    onClick={() => setConnSortBy(opt.id)}
                    class="macos-segmented-btn"
                  >
                    {t(opt.labelKey)}
                  </button>
                )}
              </For>
            </div>
          </div>
        </div>

        <VirtualConnTable
          items={items()}
          isClosedTab={connTab() === "closed"}
          onCloseConn={handleCloseSingle}
        />
      </div>
    </div>
  );
}
