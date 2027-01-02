import { createEffect, createSignal, For, Show } from "solid-js";
import { locale, t } from "../../i18n";
import { coreStatus, appSettings, openSettings, updateAppSettingsPatch } from "../../stores/appStore";
import { maskSubscriptionName } from "../../stores/privacyStore";
import { profiles, currentUid, displayName, locateProfile } from "../../stores/profilesStore";
import {
  favoritesOnly,
  flashProxyNotice,
  setDefaultProxySort,
  proxySortOptions,
  handleUpdateProvider,
  loadingProxies,
  loadProxiesSnapshot,
  proxiesSnapshot,
  proxySearch,
  setAllGroupsExpanded,
  setFavoritesOnly,
  setProxySearch,
  updatingProviderId,
} from "../../stores/proxiesStore";
import { formatBytes } from "../../utils/format";
import { ActionMenu, Sheet, type MenuAction } from "../common/ActionMenu";
import {
  ChevronRightIcon,
  EyeOffIcon,
  MoreIcon,
  RefreshIcon,
  StarIcon,
} from "../common/Icons";
import { TrafficSearchInput } from "../common/TrafficSearchInput";
import { usePageVisible } from "../layout/pageLifecycle";
import { UnifiedToolbar, useToolbarWidth } from "../layout/UnifiedToolbar";

export function ProxyToolbar(props: {
  configured: boolean;
  disabled: boolean;
  names: string[];
  expanded: boolean;
  anyExpanded: boolean;
}) {
  const width = useToolbarWidth();
  const narrow = () => width() < (locale() === "en" ? 630 : 580);
  const compact = () => width() < (locale() === "en" ? 820 : 750);
  const [menu, setMenu] = createSignal(false);
  const [providersOpen, setProvidersOpen] = createSignal(false);
  const pageVisible = usePageVisible();
  createEffect(() => {
    if (!pageVisible()) {
      setMenu(false);
      setProvidersOpen(false);
    }
  });
  let more!: HTMLButtonElement;
  const bound = () => profiles()?.find((p) => p.uid === currentUid());
  const providers = () => proxiesSnapshot()?.subscriptions ?? [];
  const hide = () => appSettings().hideUnavailableNodes;
  const filtered = () => !!proxySearch().trim() || favoritesOnly() || hide();
  const toggleTimeouts = () => {
    void updateAppSettingsPatch((prev) => ({ hideUnavailableNodes: !prev.hideUnavailableNodes })).catch(
      () => flashProxyNotice(false, () => t("proxies.saveFailed")),
    );
  };
  const clear = () => {
    setFavoritesOnly(false);
    setProxySearch("");
    if (hide()) toggleTimeouts();
  };
  const moreActions = (): MenuAction[] => [
    {
      label: t("proxies.expandAll"),
      disabled: props.expanded || props.names.length === 0,
      run: () => setAllGroupsExpanded(true, props.names),
    },
    {
      label: t("proxies.collapseAll"),
      disabled: !props.anyExpanded || props.names.length === 0,
      run: () => setAllGroupsExpanded(false, props.names),
    },
    ...(filtered() ? [{ label: t("proxies.clear"), run: clear }] : []),
    ...proxySortOptions.map(([mode, label], index) => ({
      divider: index === 0,
      label: t("proxies.sort.all").replace("{mode}", t(label)),
      checked: appSettings().proxySortMode === mode,
      run: () => void setDefaultProxySort(mode),
    })),
    ...(compact()
      ? [
          {
            label: t("proxies.reload"),
            run: () => void loadProxiesSnapshot(true),
            disabled: loadingProxies(),
            divider: true,
          },
        ]
      : []),
    ...(providers().length ? [{ label: t("proxies.provider"), run: () => setProvidersOpen(true) }] : []),
    { divider: true, label: t("proxies.settings"), run: () => openSettings("connection") },
  ];
  const search = () => (
    <TrafficSearchInput
      class={
        "macos-input proxy-search-input h-7 px-2.5 text-body " +
        (narrow() ? "w-full" : "w-[clamp(160px,20vw,260px)]")
      }
      placeholder={t("proxies.searchPlaceholder")}
      value={proxySearch()}
      onInput={setProxySearch}
    />
  );
  return (
    <>
      <UnifiedToolbar
        title={t("nav.proxies")}
        leftExtra={
          <Show when={props.configured}>
            <Show
              when={bound()}
              fallback={
                <Show when={coreStatus()?.source === "external"}>
                  <span class="text-control truncate">{t("proxies.external")}</span>
                </Show>
              }
            >
              {(p) => (
                <button class="pico-btn min-w-0 max-w-[180px]" onClick={() => locateProfile(p().uid)}>
                  <span class="truncate">{displayName(p())}</span>
                  <ChevronRightIcon class="size-3 shrink-0" />
                </button>
              )}
            </Show>
          </Show>
        }
        right={
          <Show when={props.configured}>
            <Show when={!narrow()}>{search()}</Show>
            <button
              class={compact() ? "macos-icon-btn" : "pico-btn"}
              aria-pressed={hide()}
              data-active={hide()}
              title={t("proxies.hideUnavailable")}
              aria-label={t("proxies.hideUnavailable")}
              onClick={toggleTimeouts}
            >
              <EyeOffIcon class="size-4" />
              <Show when={!compact()}>{t("proxies.hideUnavailable")}</Show>
            </button>
            <button
              class="macos-icon-btn"
              data-active={favoritesOnly()}
              aria-pressed={favoritesOnly()}
              title={t("proxies.favorites.only")}
              aria-label={t("proxies.favorites.only")}
              onClick={() => setFavoritesOnly(!favoritesOnly())}
            >
              <StarIcon filled={favoritesOnly()} />
            </button>
            <Show when={!compact()}>
              <button
                class="macos-icon-btn"
                title={t("proxies.reload")}
                aria-label={t("proxies.reload")}
                disabled={loadingProxies()}
                onClick={() => void loadProxiesSnapshot(true)}
              >
                <RefreshIcon class={"size-4 " + (loadingProxies() ? "animate-spin" : "")} />
              </button>
            </Show>
            <button
              ref={more}
              class="macos-icon-btn"
              aria-expanded={menu()}
              title={t("profiles.more")}
              aria-label={t("profiles.more")}
              aria-haspopup="menu"
              onClick={() => setMenu(!menu())}
            >
              <MoreIcon />
            </button>
          </Show>
        }
      />
      <Show when={props.configured && narrow()}>
        <div class="px-5 pt-3">{search()}</div>
      </Show>
      <Show when={props.configured && filtered() && !props.names.length}>
        <div class="px-5 pt-3">
          <button class="pico-btn" onClick={clear}>
            {t("proxies.clear")}
          </button>
        </div>
      </Show>
      <Show when={menu()}>
        <ActionMenu anchor={more} items={moreActions()} close={() => setMenu(false)} />
      </Show>
      <Show when={providersOpen()}>
        <Sheet
          title={t("proxies.provider")}
          close={() => setProvidersOpen(false)}
          footer={
            <button class="pico-btn" data-initial onClick={() => setProvidersOpen(false)}>
              {t("bucket.close")}
            </button>
          }
        >
          <div class="macos-card pico-list-group">
            <For each={providers()}>
              {(provider) => (
                <div class="pico-list-row">
                  <div class="min-w-0">
                    <p class="truncate font-medium">{maskSubscriptionName(provider.name)}</p>
                    <Show when={provider.subscriptionInfo}>
                      {(info) => (
                        <span class="text-control text-[var(--label-secondary)] tabular-nums">
                          {formatBytes(info().upload + info().download)}
                          {info().total > 0 ? " / " + formatBytes(info().total) : ""}
                        </span>
                      )}
                    </Show>
                  </div>
                  <button
                    class="pico-btn shrink-0"
                    disabled={props.disabled || !!updatingProviderId()}
                    onClick={() => void handleUpdateProvider(provider.name)}
                  >
                    {updatingProviderId() === provider.name
                      ? t("profiles.updating")
                      : t("proxies.updateProvider")}
                  </button>
                </div>
              )}
            </For>
          </div>
        </Sheet>
      </Show>
    </>
  );
}
