import { createEffect, createSignal, For, type JSX, on, onCleanup, Show } from "solid-js";
import { Portal } from "solid-js/web";
import picoLogoUrl from "../../assets/pico-logo.png";
import { t, type I18nKey } from "../../i18n";
import type { NavPage, RoutingMode } from "../../ipc/types";
import {
  activePage,
  canControlCore,
  coreStatus,
  latestTick,
  routingMode,
  routingModeError,
  setActivePage,
  sidebarCollapsed,
  switchingRoutingMode,
  switchingSysproxy,
  switchRoutingMode,
  sysproxyStatus,
  toggleSystemProxyFromBar,
} from "../../stores/appStore";
import { privacyMode, togglePrivacyMode } from "../../stores/privacyStore";
import { formatBytes, formatCompactBytes, formatRate } from "../../utils/format";
import { nextQuickToggleMode } from "../../utils/proxies";
import {
  CheckIcon,
  ChevronDownIcon,
  ConnectionsIcon,
  LogsIcon,
  OverviewIcon,
  ProxiesIcon,
  RouteIcon,
  RoutingModeIcon,
  SettingsIcon,
  SubscriptionIcon,
  SystemIcon,
  SystemProxyIcon,
  ShieldIcon,
} from "../common/Icons";

interface NavDef {
  id: NavPage;
  labelKey: I18nKey;
  badge?: () => number;
  icon: (collapsed: boolean) => JSX.Element;
}

const PRIMARY_NAV: NavDef[] = [
  {
    id: "overview",
    labelKey: "nav.overview",
    icon: (collapsed) => (
      <OverviewIcon class={collapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
    ),
  },
  {
    id: "audit",
    labelKey: "nav.audit",
    icon: (collapsed) => (
      <RouteIcon class={collapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
    ),
  },
  {
    id: "connections",
    labelKey: "nav.connections",
    badge: () => latestTick().activeConns,
    icon: (collapsed) => (
      <ConnectionsIcon class={collapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
    ),
  },
  {
    id: "proxies",
    labelKey: "nav.proxies",
    icon: (collapsed) => (
      <ProxiesIcon class={collapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
    ),
  },
  {
    id: "profiles",
    labelKey: "nav.profiles",
    icon: (collapsed) => (
      <SubscriptionIcon class={collapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
    ),
  },
  {
    id: "system",
    labelKey: "nav.system",
    icon: (collapsed) => <SystemIcon class={collapsed ? "size-5" : "size-4"} />,
  },
  {
    id: "logs",
    labelKey: "nav.logs",
    icon: (collapsed) => <LogsIcon class={collapsed ? "size-5" : "size-4"} />,
  },
];

interface RoutingModeOption {
  id: RoutingMode;
  fullKey: I18nKey;
  descKey: I18nKey;
  accentColor: string;
  softBg: string;
}

const ROUTING_MODE_OPTIONS: RoutingModeOption[] = [
  {
    id: "rule",
    fullKey: "mode.ruleFull",
    descKey: "mode.ruleDesc",
    accentColor: "var(--mode-rule)",
    softBg: "var(--mode-rule-soft)",
  },
  {
    id: "direct",
    fullKey: "mode.directFull",
    descKey: "mode.directDesc",
    accentColor: "var(--label-primary)",
    softBg: "var(--surface-control)",
  },
  {
    id: "global",
    fullKey: "mode.globalFull",
    descKey: "mode.globalDesc",
    accentColor: "var(--mode-global)",
    softBg: "var(--mode-global-soft)",
  },
];

export function VibrancySidebar() {
  const collapsed = () => sidebarCollapsed();
  const [modeMenuOpen, setModeMenuOpen] = createSignal(false);
  const [modeMenuPos, setModeMenuPos] = createSignal<{
    left: number;
    bottom: number;
    width: number;
  }>({
    left: 10,
    bottom: 140,
    width: 204,
  });
  let expandedModeRowRef: HTMLDivElement | undefined;
  let collapsedModeBtnRef: HTMLButtonElement | undefined;
  let modeMenuRef: HTMLDivElement | undefined;

  const activeModeOption = () =>
    ROUTING_MODE_OPTIONS.find((opt) => opt.id === routingMode()) ?? ROUTING_MODE_OPTIONS[0];

  const canSwitchMode = () => {
    const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
    return (!inTauri || canControlCore()) && switchingRoutingMode() === null;
  };

  const openModeMenuFromAnchor = (anchor: HTMLElement | undefined, side: "above" | "right") => {
    if (!canSwitchMode()) return;
    if (anchor) {
      const rect = anchor.getBoundingClientRect();
      const width = side === "above" ? Math.max(204, Math.round(rect.width)) : 212;
      const rawLeft = side === "above" ? Math.round(rect.left) : Math.round(rect.right + 10);
      const clampedLeft = Math.max(8, Math.min(rawLeft, window.innerWidth - width - 8));
      const bottom =
        side === "above"
          ? Math.max(12, Math.round(window.innerHeight - rect.top + 6))
          : Math.max(12, Math.round(window.innerHeight - rect.bottom));
      setModeMenuPos({ left: clampedLeft, bottom, width });
    }
    setModeMenuOpen(true);
  };

  const toggleModeMenu = (side: "above" | "right") => {
    if (!canSwitchMode()) return;
    if (modeMenuOpen()) {
      setModeMenuOpen(false);
      return;
    }
    openModeMenuFromAnchor(side === "above" ? expandedModeRowRef : collapsedModeBtnRef, side);
  };

  createEffect(
    on(
      collapsed,
      () => {
        setModeMenuOpen(false);
      },
      { defer: true }
    )
  );

  createEffect(() => {
    if (!canSwitchMode() && modeMenuOpen()) {
      setModeMenuOpen(false);
    }
  });

  createEffect(() => {
    if (!modeMenuOpen()) return;
    const onPointerDown = (ev: MouseEvent) => {
      const target = ev.target as Node | null;
      if (!target) return;
      if (
        modeMenuRef?.contains(target) ||
        expandedModeRowRef?.contains(target) ||
        collapsedModeBtnRef?.contains(target)
      ) {
        return;
      }
      setModeMenuOpen(false);
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.stopPropagation();
        setModeMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    onCleanup(() => {
      window.removeEventListener("mousedown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    });
  });

  const handleSelectMode = (mode: RoutingMode) => {
    setModeMenuOpen(false);
    void switchRoutingMode(mode);
  };

  const handleQuickToggleMode = () => {
    if (!canSwitchMode()) return;
    setModeMenuOpen(false);
    void switchRoutingMode(nextQuickToggleMode(routingMode()));
  };

  const quickToggleTooltip = () => {
    if (!canControlCore()) return t("mode.disconnectedHint");
    const cur = routingMode();
    if (cur === "rule") return t("mode.quickToggleToDirect");
    return t("mode.quickToggleToRule").replace("{mode}", t(activeModeOption().fullKey));
  };

  const renderNavButton = (item: NavDef) => {
    const isActive = () => activePage() === item.id;
    const count = () => item.badge?.() ?? 0;

    return (
      <button
        type="button"
        data-active={isActive()}
        title={collapsed() ? t(item.labelKey) : undefined}
        onClick={() => setActivePage(item.id)}
        class={`macos-nav-btn flex items-center text-body font-medium transition-colors cursor-pointer ${
          collapsed()
            ? "w-[42px] h-[42px] shrink-0 mx-auto justify-center rounded-[10px] relative"
            : "w-full justify-between px-2.5 py-1.5 rounded-lg"
        }`}
      >
        <div class={`flex items-center ${collapsed() ? "" : "gap-2.5 min-w-0"}`}>
          <span class={isActive() ? "opacity-100" : collapsed() ? "opacity-80" : "opacity-75"}>
            {item.icon(collapsed())}
          </span>
          <Show when={!collapsed()}>
            <span class="truncate">{t(item.labelKey)}</span>
          </Show>
        </div>

        <Show when={!collapsed() && item.badge}>
          <span
            class="text-micro min-w-[22px] text-center px-1.5 py-0.2 rounded-full tabular-nums shrink-0"
            style={{
              background: isActive() ? "rgba(255,255,255,0.22)" : "var(--surface-control)",
              color: isActive() ? "var(--accent-fg)" : "var(--label-secondary)",
            }}
          >
            {count()}
          </span>
        </Show>

        <Show when={collapsed() && item.badge && count() > 0}>
          <span
            class="absolute top-0.5 right-0.5 min-w-[16px] h-[16px] px-1 rounded-full text-micro leading-[16px] text-center tabular-nums font-semibold"
            style={{
              background: isActive() ? "#ffffff" : "var(--accent)",
              color: isActive() ? "var(--accent)" : "var(--accent-fg)",
            }}
          >
            {count() > 99 ? "99" : count()}
          </span>
        </Show>
      </button>
    );
  };

  return (
    <aside
      data-collapsed={collapsed()}
      style={{ "border-color": "var(--separator)" }}
      class="vibrancy-sidebar app-sidebar shrink-0 h-full flex flex-col border-r select-none"
    >
      {/* Brand Identity */}
      <div
        data-tauri-drag-region
        class={`flex items-center ${
          collapsed() ? "justify-center px-0 pt-3 pb-3" : "gap-2.5 px-3 pt-1 pb-3.5"
        }`}
      >
        <div
          class="relative shrink-0"
          title={
            collapsed()
              ? canControlCore()
                ? `Pico · Mihomo (${latestTick().backendMode})`
                : `Pico · ${t("sidebar.waiting")}`
              : undefined
          }
        >
          <img
            src={picoLogoUrl}
            alt="Pico"
            class={`shadow-2xs ring-1 ring-black/8 dark:ring-white/15 shrink-0 pointer-events-none transition-[width,height] duration-200 ${
              collapsed() ? "w-8 h-8 rounded-[8px]" : "w-7 h-7 rounded-[7px]"
            }`}
          />
          <Show when={collapsed()}>
            <span
              class="absolute -bottom-0.5 -right-0.5 w-2.5 h-2.5 rounded-full border-[1.5px] border-white/90 dark:border-[#1c1c1e]/90"
              style={{
                background: canControlCore()
                  ? "var(--status-ok)"
                  : "var(--status-warn)",
              }}
            />
          </Show>
        </div>
        <Show when={!collapsed()}>
          <div class="min-w-0 pointer-events-none">
            <div class="text-section font-semibold tracking-tight leading-none">Pico</div>
            <div
              class="text-micro mt-1 flex items-center gap-1.5 leading-none"
              style={{ color: "var(--label-secondary)" }}
            >
              <span
                class="w-1.5 h-1.5 rounded-full shrink-0"
                style={{
                  background: canControlCore()
                    ? "var(--status-ok)"
                    : "var(--status-warn)",
                }}
              />
              <span class="truncate">
                {canControlCore()
                  ? `Mihomo · ${latestTick().backendMode}`
                  : t("sidebar.waiting")}
              </span>
            </div>
          </div>
        </Show>
      </div>

      {/* Core Workspaces Navigation */}
      <nav
        class={`flex-1 overflow-y-auto no-scrollbar px-2 py-0.5 ${
          collapsed() ? "space-y-1.5 flex flex-col items-center" : "space-y-0.5"
        }`}
      >
        <For each={PRIMARY_NAV}>{(item) => renderNavButton(item)}</For>
      </nav>

      {/* Bottom Utility Zone: Routing Mode + Privacy Mode + Settings + Live Telemetry Card */}
      <div
        class={`px-2 pb-2.5 pt-2 space-y-2 ${
          collapsed() ? "flex flex-col items-center" : ""
        }`}
      >
        <div
          class={`border-t pt-2 space-y-1 ${collapsed() ? "w-[42px] flex flex-col items-center" : "w-full"}`}
          style={{ "border-color": "var(--separator)" }}
        >
          {/* System Proxy Row (shown in managed mode or when recovery/conflict exists) */}
          <Show
            when={
              coreStatus()?.source === "managed" ||
              sysproxyStatus()?.hasPendingRecovery ||
              sysproxyStatus()?.state === "externalModified"
            }
          >
            {(() => {
              const sp = () => sysproxyStatus();
              const st = () => sp()?.state ?? "off";
              const isActive = () => st() === "active" && !!sp()?.osMatchesPico;
              const isConflict = () => st() === "externalModified";
              const isRepair = () => st() === "needsRepair";
              const isBusy = () => st() === "busy" || switchingSysproxy();
              const isDisabled = () =>
                isBusy() || !sp()?.supported || (st() === "off" && !sp()?.canEnable);
              const pillText = () => {
                if (isRepair()) return t("sysproxy.repairBadge");
                if (isConflict()) return t("sysproxy.conflictBadge");
                if (isActive() && sp()?.simulated) return t("sysproxy.simBadge");
                return "";
              };
              const toneColor = () =>
                isRepair()
                  ? "var(--status-danger)"
                  : isConflict()
                    ? "var(--status-warn)"
                    : isActive()
                      ? "var(--mode-rule)"
                      : "var(--label-secondary)";
              const toneSoftBg = () =>
                isRepair()
                  ? "var(--status-danger-soft)"
                  : isConflict()
                    ? "var(--status-warn-soft)"
                    : isActive()
                      ? "var(--mode-rule-soft)"
                      : "transparent";
              const tooltip = () => {
                const label = t("sysproxy.label");
                if (!sp()?.supported) return t("sysproxy.status.unsupported");
                if (isRepair()) return `${label} · ${t("sysproxy.status.needsRepair")}`;
                if (isConflict()) return `${label} · ${t("sysproxy.status.externalModified")}`;
                if (isActive()) {
                  const port = !privacyMode() && sp()?.activePort ? ` (127.0.0.1:${sp()?.activePort})` : "";
                  return `${label} · ${t("sysproxy.on")}${port}`;
                }
                return `${label} · ${t("sysproxy.off")}`;
              };
              return (
                <button
                  type="button"
                  disabled={isDisabled()}
                  title={tooltip()}
                  onClick={() => void toggleSystemProxyFromBar()}
                  class={`flex items-center text-body font-medium transition-colors cursor-pointer hover:bg-black/[0.04] dark:hover:bg-white/[0.05] disabled:opacity-45 disabled:cursor-not-allowed ${
                    collapsed()
                      ? "w-[42px] h-[36px] shrink-0 mx-auto justify-center rounded-[10px] relative"
                      : "w-full justify-between px-2.5 py-1.5 rounded-lg"
                  }`}
                  style={{
                    background: toneSoftBg(),
                    color: toneColor(),
                  }}
                >
                  <div class={`flex items-center ${collapsed() ? "" : "gap-2 min-w-0"}`}>
                    <SystemProxyIcon class="w-4 h-4 shrink-0" />
                    <Show when={!collapsed()}>
                      <span class="truncate">{t("sysproxy.label")}</span>
                    </Show>
                  </div>
                  <Show when={!collapsed() && pillText()}>
                    <span
                      class="px-1.5 py-0.2 rounded text-micro font-semibold shrink-0"
                      style={{
                        background:
                          isConflict() || isRepair()
                            ? toneColor()
                            : "var(--surface-control)",
                        color:
                          isConflict() || isRepair()
                            ? "#ffffff"
                            : toneColor(),
                      }}
                    >
                      {pillText()}
                    </span>
                  </Show>
                  <Show when={collapsed() && (isConflict() || isRepair())}>
                    <span
                      class="absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full"
                      style={{ background: toneColor() }}
                    />
                  </Show>
                </button>
              );
            })()}
          </Show>

          {/* Routing Mode Row: 1-click Rule <-> Direct toggle + right-aligned mode badge picker */}
          <Show
            when={!collapsed()}
            fallback={
              <button
                ref={collapsedModeBtnRef}
                type="button"
                disabled={!canSwitchMode()}
                aria-haspopup="menu"
                aria-expanded={modeMenuOpen()}
                aria-label={`${t("mode.label")}: ${t(activeModeOption().fullKey)}`}
                title={
                  canControlCore()
                    ? `${t("mode.label")}: ${t(activeModeOption().fullKey)} · ${t(
                        activeModeOption().descKey
                      )}`
                    : t("mode.disconnectedHint")
                }
                onClick={() => toggleModeMenu("right")}
                onContextMenu={(ev) => {
                  ev.preventDefault();
                  openModeMenuFromAnchor(collapsedModeBtnRef, "right");
                }}
                class="w-[42px] h-[36px] shrink-0 mx-auto flex items-center justify-center rounded-[10px] relative transition-colors cursor-pointer hover:bg-black/[0.045] dark:hover:bg-white/[0.06] disabled:opacity-45 disabled:cursor-not-allowed"
                style={{
                  background:
                    routingMode() === "rule"
                      ? "var(--mode-rule-soft)"
                      : routingMode() === "global"
                        ? "var(--mode-global-soft)"
                        : modeMenuOpen()
                          ? "var(--surface-nav-hover)"
                          : "transparent",
                  color:
                    routingMode() === "rule"
                      ? "var(--mode-rule)"
                      : routingMode() === "global"
                        ? "var(--mode-global)"
                        : "var(--label-secondary)",
                }}
              >
                <RoutingModeIcon mode={routingMode()} class="w-4 h-4 shrink-0" />
                <Show when={routingMode() === "global"}>
                  <span
                    class="absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full"
                    style={{ background: "var(--mode-global)" }}
                  />
                </Show>
              </button>
            }
          >
            <div class="space-y-1">
              <div
                ref={expandedModeRowRef}
                onContextMenu={(ev) => {
                  ev.preventDefault();
                  openModeMenuFromAnchor(expandedModeRowRef, "above");
                }}
                class={`w-full flex items-center justify-between rounded-lg transition-colors ${
                  !canControlCore() ? "opacity-45" : ""
                } ${switchingRoutingMode() ? "opacity-75" : ""}`}
                style={{
                  background:
                    routingMode() === "rule"
                      ? "var(--mode-rule-soft)"
                      : routingMode() === "global"
                        ? "var(--mode-global-soft)"
                        : modeMenuOpen()
                          ? "var(--surface-nav-hover)"
                          : "transparent",
                  color:
                    routingMode() === "rule"
                      ? "var(--mode-rule)"
                      : routingMode() === "global"
                        ? "var(--mode-global)"
                        : "var(--label-secondary)",
                }}
              >
                <button
                  type="button"
                  disabled={!canSwitchMode()}
                  title={quickToggleTooltip()}
                  onClick={handleQuickToggleMode}
                  class="flex-1 min-w-0 flex items-center gap-2 pl-2.5 pr-1 py-1.5 rounded-l-lg text-body font-medium text-left transition-colors cursor-pointer hover:bg-black/[0.04] dark:hover:bg-white/[0.05] disabled:cursor-not-allowed"
                >
                  <RoutingModeIcon mode={routingMode()} class="w-4 h-4 shrink-0" />
                  <span class="truncate">{t(activeModeOption().fullKey)}</span>
                </button>

                <button
                  type="button"
                  disabled={!canSwitchMode()}
                  aria-haspopup="menu"
                  aria-expanded={modeMenuOpen()}
                  aria-label={t("mode.chooseTooltip")}
                  title={canControlCore() ? t("mode.chooseTooltip") : t("mode.disconnectedHint")}
                  onClick={() => toggleModeMenu("above")}
                  class="shrink-0 self-stretch flex items-center justify-center pl-2 pr-2.5 rounded-r-lg transition-colors cursor-pointer hover:bg-black/[0.05] dark:hover:bg-white/[0.07] disabled:cursor-not-allowed"
                >
                  <ChevronDownIcon
                    class={`w-3 h-3 shrink-0 transition-transform duration-150 ${
                      modeMenuOpen() ? "rotate-180 opacity-100" : "opacity-75"
                    }`}
                  />
                </button>
              </div>
              <Show when={routingModeError()}>
                {(err) => (
                  <div
                    class="px-2.5 py-1 rounded-md text-micro leading-tight truncate"
                    title={privacyMode() ? t("privacy.error") : err()}
                    style={{
                      background: "var(--status-danger-soft)",
                      color: "var(--status-danger)",
                    }}
                  >
                    {privacyMode() ? t("privacy.error") : t("mode.switchFailed")}
                  </div>
                )}
              </Show>
            </div>
          </Show>

          {/* Privacy Mode Toggle */}
          <button
            type="button"
            onClick={togglePrivacyMode}
            title={`${t("privacy.toggleTooltip")} (⇧⌘P)`}
            class={`flex items-center text-body font-medium transition-colors cursor-pointer ${
              collapsed()
                ? "w-[42px] h-[36px] shrink-0 mx-auto justify-center rounded-[10px]"
                : "w-full justify-between px-2.5 py-1.5 rounded-lg"
            }`}
            style={{
              background: privacyMode() ? "var(--accent-soft)" : "transparent",
              color: privacyMode() ? "var(--accent)" : "var(--label-secondary)",
            }}
          >
            <div class={`flex items-center ${collapsed() ? "" : "gap-2 min-w-0"}`}>
              <ShieldIcon class="w-4 h-4 shrink-0" />
              <Show when={!collapsed()}>
                <span class="truncate">{t("privacy.badge")}</span>
              </Show>
            </div>
            <Show when={!collapsed()}>
              <span
                class="px-1.5 py-0.2 rounded text-micro font-semibold"
                style={{
                  background: privacyMode() ? "var(--accent)" : "var(--surface-control)",
                  color: privacyMode() ? "var(--accent-fg)" : "var(--label-tertiary)",
                }}
              >
                {privacyMode() ? t("privacy.on") : t("privacy.off")}
              </span>
            </Show>
          </button>

          {renderNavButton({
            id: "settings",
            labelKey: "nav.settings",
            icon: (isCollapsed) => (
              <SettingsIcon class={isCollapsed ? "w-5 h-5 shrink-0" : "w-4 h-4 shrink-0"} />
            ),
          })}
        </div>

        {/* Sole persistent live-speed widget (clicking jumps to Live Connections) */}
        <Show
          when={!collapsed()}
          fallback={
            <button
              type="button"
              onClick={() => setActivePage("connections")}
              style={{
                background: "var(--surface-subtle)",
                "box-shadow": "inset 0 0 0 0.5px var(--separator)",
              }}
              class="w-full py-2 px-2 rounded-[11px] flex flex-col gap-1.5 tabular-nums cursor-pointer hover:bg-black/[0.045] dark:hover:bg-white/[0.06] transition-colors"
              title={`${t("sidebar.downRate")}: ${formatRate(latestTick().downRate)} · ${t(
                "sidebar.upRate"
              )}: ${formatRate(latestTick().upRate)} · ${t("sidebar.todayProxy")}: ${formatBytes(
                latestTick().todayProxyDown + latestTick().todayProxyUp
              )}`}
            >
              <div class="w-full flex items-center justify-between gap-1 leading-none">
                <span
                  class="w-[5px] h-[5px] rounded-full shrink-0"
                  style={{ background: "var(--metric-down)" }}
                />
                <span
                  class="text-micro font-semibold tracking-tight truncate"
                  style={{ color: "var(--metric-down)" }}
                >
                  {formatCompactBytes(latestTick().downRate)}
                </span>
              </div>
              <div class="w-full flex items-center justify-between gap-1 leading-none">
                <span
                  class="w-[5px] h-[5px] rounded-full shrink-0"
                  style={{ background: "var(--metric-up)" }}
                />
                <span
                  class="text-micro font-medium tracking-tight truncate opacity-90"
                  style={{ color: "var(--metric-up)" }}
                >
                  {formatCompactBytes(latestTick().upRate)}
                </span>
              </div>
            </button>
          }
        >
          <button
            type="button"
            onClick={() => setActivePage("connections")}
            style={{
              background: "var(--surface-subtle)",
            }}
            class="w-full text-left p-2.5 rounded-xl space-y-1.5 cursor-pointer hover:bg-black/[0.045] dark:hover:bg-white/[0.055] transition-colors"
          >
            <div class="space-y-1 tabular-nums text-micro">
              <div class="flex items-center justify-between gap-1">
                <span
                  class="flex items-center gap-1.5 text-micro"
                  style={{ color: "var(--label-secondary)" }}
                >
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: "var(--metric-down)" }}
                  />
                  {t("sidebar.downRate")}
                </span>
                <span
                  class="font-semibold text-right min-w-[74px]"
                  style={{ color: "var(--metric-down)" }}
                >
                  {formatRate(latestTick().downRate)}
                </span>
              </div>
              <div class="flex items-center justify-between gap-1">
                <span
                  class="flex items-center gap-1.5 text-micro"
                  style={{ color: "var(--label-secondary)" }}
                >
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: "var(--metric-up)" }}
                  />
                  {t("sidebar.upRate")}
                </span>
                <span
                  class="font-semibold text-right min-w-[74px]"
                  style={{ color: "var(--metric-up)" }}
                >
                  {formatRate(latestTick().upRate)}
                </span>
              </div>
            </div>

            <div
              class="flex items-center justify-between pt-1.5 border-t text-micro tabular-nums"
              style={{
                "border-color": "var(--separator)",
                color: "var(--label-secondary)",
              }}
            >
              <span>{t("sidebar.todayProxy")}</span>
              <span class="font-medium" style={{ color: "var(--label-primary)" }}>
                {formatBytes(latestTick().todayProxyDown + latestTick().todayProxyUp)}
              </span>
            </div>
          </button>
        </Show>
      </div>

      <Show when={modeMenuOpen()}>
        <Portal>
          <div
            ref={modeMenuRef}
            role="menu"
            aria-label={t("mode.label")}
            class="fixed z-50 p-1.5 rounded-xl border space-y-0.5 select-none"
            style={{
              left: `${modeMenuPos().left}px`,
              bottom: `${modeMenuPos().bottom}px`,
              width: `${modeMenuPos().width}px`,
              background: "var(--surface-popover)",
              "border-color": "var(--popover-border)",
              "box-shadow": "var(--shadow-popover)",
              "backdrop-filter": "blur(20px)",
            }}
          >
            <div
              class="px-2 py-1 text-micro font-medium"
              style={{ color: "var(--label-tertiary)" }}
            >
              {t("mode.label")}
            </div>
            <For each={ROUTING_MODE_OPTIONS}>
              {(opt) => {
                const isActive = () => routingMode() === opt.id;
                return (
                  <button
                    type="button"
                    role="menuitemradio"
                    aria-checked={isActive()}
                    onClick={() => handleSelectMode(opt.id)}
                    class="w-full px-2 py-1.5 rounded-lg flex items-start justify-between gap-2 text-left transition-colors hover:bg-black/[0.05] dark:hover:bg-white/[0.08] cursor-pointer"
                    style={{
                      background: isActive() ? opt.softBg : undefined,
                    }}
                  >
                    <div class="flex items-start gap-2 min-w-0">
                      <span
                        class="mt-0.5 shrink-0"
                        style={{ color: isActive() ? opt.accentColor : "var(--label-secondary)" }}
                      >
                        <RoutingModeIcon mode={opt.id} class="w-3.5 h-3.5" />
                      </span>
                      <div class="min-w-0">
                        <div
                          class="text-body font-medium leading-snug"
                          style={{
                            color: isActive() ? opt.accentColor : "var(--label-primary)",
                          }}
                        >
                          {t(opt.fullKey)}
                        </div>
                        <div
                          class="text-micro leading-snug"
                          style={{ color: "var(--label-tertiary)" }}
                        >
                          {t(opt.descKey)}
                        </div>
                      </div>
                    </div>
                    <Show when={isActive()}>
                      <span class="mt-0.5 shrink-0" style={{ color: opt.accentColor }}>
                        <CheckIcon class="w-3.5 h-3.5" />
                      </span>
                    </Show>
                  </button>
                );
              }}
            </For>
          </div>
        </Portal>
      </Show>
    </aside>
  );
}
