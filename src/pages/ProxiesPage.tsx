import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  For,
  Show,
  on,
  onCleanup,
} from "solid-js";
import { t } from "../i18n";
import {
  ProxyGroupSection,
  type GroupIndexEntry,
  type LocateRequest,
  readNodeDelay,
  readNodeTimedOut,
  sameStringArray,
} from "../components/proxies/ProxyGroupSection";
import { ProxyToolbar } from "../components/proxies/ProxyToolbar";
import { SwitchCheckPanel } from "../components/proxies/SwitchCheckPanel";
import { Sheet } from "../components/common/ActionMenu";
import {
  appSettings,
  canControlCore,
  coreStatus,
  latestTick,
  openSettings,
  setActivePage,
} from "../stores/appStore";
import { preservePageScroll, usePageVisible } from "../components/layout/pageLifecycle";
import { watchProfiles } from "../stores/profilesStore";
import { maskProxyNode } from "../stores/privacyStore";
import {
  clearProxyNotice,
  favoritesOnly,
  handleInspectSwitchConnections,
  isGroupExpanded,
  loadingProxies,
  loadProxiesSnapshot,
  proxiesError,
  proxiesSnapshot,
  proxyNotice,
  proxySearch,
  setGroupExpanded,
  switchCheckSummary,
} from "../stores/proxiesStore";
import { groupMatchesFilter, normalizeRoutingMode, resolveFinalNodeName } from "../utils/proxies";

export function ProxiesPage() {
  const pageVisible = usePageVisible();
  let scrollRef: HTMLDivElement | undefined;
  preservePageScroll(pageVisible, () => scrollRef);
  watchProfiles("proxies");
  const configured = () => ["external", "managed"].includes(coreStatus()?.source ?? "");
  const [detail, setDetail] = createSignal<string>();
  const [showSkeleton, setShowSkeleton] = createSignal(false);
  const [locatedCardKey, setLocatedCardKey] = createSignal<string | null>(null);
  const [locateRequest, setLocateRequest] = createSignal<LocateRequest | null>(null);
  let locateTimer: number | undefined;
  let locateSeq = 0;

  const isBackendConnected = createMemo(canControlCore);
  let firstVisit = true;
  createEffect(on(pageVisible, (visible) => {
    if (!visible) {
      setDetail(undefined);
      setLocateRequest(null);
      setLocatedCardKey(null);
      window.clearTimeout(locateTimer);
      clearProxyNotice();
      return;
    }

    // Keep the last grid visible while refreshing. Mode and disconnect
    // watchers are scoped to this visit, so activation cannot fetch twice.
    if (configured()) void loadProxiesSnapshot();
    if (firstVisit || switchCheckSummary()) void handleInspectSwitchConnections();
    firstVisit = false;
    const liveRoutingMode = createMemo(() => normalizeRoutingMode(latestTick().backendMode));
    const connected = createMemo(() => latestTick().connected);
    createEffect(on(connected, (online) => {
      if (!online && switchCheckSummary()) void handleInspectSwitchConnections();
    }, { defer: true }));
    createEffect(on([liveRoutingMode, isBackendConnected], ([mode, online]) => {
      const snap = proxiesSnapshot();
      if (online && snap && snap.mode !== mode) void loadProxiesSnapshot(true);
    }, { defer: true }));
  }));

  // Delay skeleton reveal by 200ms so fast local fetches never flash.
  createEffect(() => {
    if (pageVisible() && loadingProxies() && !proxiesSnapshot()) {
      const timer = window.setTimeout(() => setShowSkeleton(true), 200);
      onCleanup(() => window.clearTimeout(timer));
    } else {
      setShowSkeleton(false);
    }
  });

  onCleanup(() => {
    if (locateTimer) window.clearTimeout(locateTimer);
  });

  const highlightCard = (key: string) => {
    setLocatedCardKey(key);
    if (locateTimer) window.clearTimeout(locateTimer);
    locateTimer = window.setTimeout(() => setLocatedCardKey(null), 1200);
  };

  const hideUnavailable = createMemo(() => appSettings().hideUnavailableNodes);
  const favoriteNodesSet = createMemo(() => new Set(appSettings().favoriteNodes));

  const searchNeedle = createMemo(() => proxySearch().trim().toLowerCase());
  const snapshotNodes = createMemo(() => proxiesSnapshot()?.nodes ?? {});
  const snapshotMode = () => proxiesSnapshot()?.mode ?? "rule";

  const groupIndexByName = createMemo<Record<string, GroupIndexEntry>>(() => {
    const snap = proxiesSnapshot();
    const map: Record<string, GroupIndexEntry> = Object.create(null);
    if (!snap) return map;
    snap.groups.forEach((group, originalIndex) => {
      map[group.name] = { group, originalIndex };
    });
    return map;
  });

  // Only inspect members when an active search/favorite filter can hide whole groups.
  // Unfiltered views and delay updates never scan or re-sort all policy groups.
  const visibleGroupNames = createMemo<string[]>((prev) => {
    const snap = proxiesSnapshot();
    if (!snap) return prev && prev.length === 0 ? prev : [];
    const needle = searchNeedle();
    const onlyFavs = favoritesOnly();
    let next: string[];
    if (needle.length === 0 && !onlyFavs) {
      next = snap.groups.map((g) => g.name);
    } else {
      const hideBad = hideUnavailable();
      const favSet = favoriteNodesSet();
      next = snap.groups
        .filter((group) =>
          groupMatchesFilter({
            group,
            nodes: snap.nodes,
            needle,
            hideUnavailable: hideBad,
            favoritesOnly: onlyFavs,
            favoriteNodesSet: favSet,
            getDelay: readNodeDelay,
            isTimedOut: readNodeTimedOut,
          }),
        )
        .map((g) => g.name);
    }
    return sameStringArray(prev, next) ? prev! : next;
  });

  const locateActiveNode = (group: string, node: string) =>
    batch(() => {
      setGroupExpanded(group, true);
      setLocateRequest({ group, node, seq: ++locateSeq });
    });
  const clearLocateRequest = (seq: number) => {
    setLocateRequest((cur) => (cur?.seq === seq ? null : cur));
  };

  const allExpanded = createMemo(() => {
    const snap = proxiesSnapshot();
    const names = visibleGroupNames();
    const byName = groupIndexByName();
    if (!snap || names.length === 0) return false;
    return names.every((name) => {
      const e = byName[name];
      return e ? isGroupExpanded(name, e.originalIndex, snap.mode) : false;
    });
  });

  const anyExpanded = createMemo(() => {
    const snap = proxiesSnapshot();
    const names = visibleGroupNames();
    const byName = groupIndexByName();
    if (!snap || names.length === 0) return false;
    return names.some((name) => {
      const e = byName[name];
      return e ? isGroupExpanded(name, e.originalIndex, snap.mode) : false;
    });
  });

  const disabled = () => !isBackendConnected() || !!proxiesError() || !!coreStatus()?.busy;
  const issue = () =>
    coreStatus()?.busy
      ? t("proxies.switching")
      : coreStatus()?.source === "repair"
        ? t("proxies.repair")
        : proxiesError() || (!isBackendConnected() && !loadingProxies())
          ? t("proxies.failed")
          : "";
  return (
    <div class="pico-proxies h-full flex flex-col overflow-hidden">
      <ProxyToolbar
        configured={configured()}
        disabled={disabled()}
        names={visibleGroupNames()}
        expanded={allExpanded()}
        anyExpanded={anyExpanded()}
      />
      <div ref={scrollRef} class="flex-1 overflow-y-auto min-h-0 px-5 py-4 space-y-3">
        <Show
          when={coreStatus()?.source !== "unconfigured"}
          fallback={
            <div class="flex flex-col items-center gap-3 py-12">
              <h2 class="text-section font-semibold">{t("proxies.unconfigured")}</h2>
              <button class="pico-btn" data-primary="true" onClick={() => setActivePage("profiles")}>
                {t("proxies.go")}
              </button>
              <button
                class="cursor-pointer text-[var(--accent)]"
                onClick={() => openSettings("connection")}
              >
                {t("proxies.connect")}
              </button>
            </div>
          }
        >
          <Show when={issue()}>
            <div class="pico-note" role="status">
              {issue()}
              <Show when={!coreStatus()?.busy}>
                <Show when={configured()}>
                  <button class="pico-btn" onClick={() => void loadProxiesSnapshot(true)}>
                    {t("overview.retry")}
                  </button>
                </Show>
                <button class="pico-btn" onClick={() => openSettings("connection")}>
                  {t("proxies.settings")}
                </button>
              </Show>
            </div>
          </Show>
          <Show when={!issue() && coreStatus()?.statisticsOffline}>
            <div class="pico-note" role="status">
              <span>{t("core.offline")}</span>
            </div>
          </Show>
          <Show when={proxyNotice()}>
            {(n) => (
              <div class="pico-note" role="status">
                {n().msg()}
              </div>
            )}
          </Show>
          <SwitchCheckPanel />
          <Show when={showSkeleton()}>{t("profile.loading")}</Show>
          <For
            each={visibleGroupNames()}
            fallback={
              <Show when={!issue() && !loadingProxies()}>
                <div class="text-center py-8">
                  {proxiesSnapshot()?.groups.length
                    ? t("proxies.emptyFiltered")
                    : t("proxies.emptyGroups")}
                </div>
              </Show>
            }
          >
            {(groupName) => (
              <ProxyGroupSection
                groupName={groupName}
                entry={() => groupIndexByName()[groupName]}
                nodes={snapshotNodes}
                mode={snapshotMode}
                disabled={disabled()}
                showDetails={setDetail}
                needle={searchNeedle}
                hideUnavailable={hideUnavailable}
                favoritesOnly={favoritesOnly}
                favoriteNodesSet={favoriteNodesSet}
                locatedCardKey={locatedCardKey}
                locateRequest={locateRequest}
                onLocateActive={locateActiveNode}
                onClearLocateRequest={clearLocateRequest}
                onHighlightCard={highlightCard}
              />
            )}
          </For>
        </Show>
      </div>
      <Show when={detail()}>
        {(name) => (
          <Sheet
            title={t("proxies.details")}
            subtitle={maskProxyNode(name())}
            close={() => setDetail(undefined)}
            footer={
              <button class="pico-btn" data-initial onClick={() => setDetail(undefined)}>
                {t("bucket.close")}
              </button>
            }
          >
            <div class="macos-card pico-list-group">
              <div class="pico-field">
                <span class="text-[var(--label-secondary)]">{t("profiles.ruleType")}</span>
                <span class="font-medium">{snapshotNodes()[name()]?.nodeType || "—"}</span>
              </div>
              <div class="pico-field">
                <span class="text-[var(--label-secondary)]">UDP</span>
                <span class="font-medium">{snapshotNodes()[name()]?.udp ? "✓" : "–"}</span>
              </div>
              <Show when={resolveFinalNodeName(name(), snapshotNodes())}>
                {(node) => (
                  <div class="pico-field">
                    <span class="text-[var(--label-secondary)]">→</span>
                    <span class="truncate font-medium">{maskProxyNode(node())}</span>
                  </div>
                )}
              </Show>
            </div>
          </Sheet>
        )}
      </Show>
    </div>
  );
}
