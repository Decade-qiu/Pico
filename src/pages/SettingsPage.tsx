import { CoreSettings, formatSettingsError } from "../components/settings/CoreSettings";
import { createEffect, lazy, on, createSignal, For, Match, onMount, Show, Suspense, Switch } from "solid-js";
import "../styles/profileControls.css";
import {
  CompactIcon,
  EyeIcon,
  EyeOffIcon,
  FolderIcon,
  RefreshIcon,
  TrashIcon,
} from "../components/common/Icons";
import { AppearanceSettings } from "../components/settings/AppearanceSettings";
import { UpdateSettings } from "../components/settings/UpdateSettings";
import { usePageVisible } from "../components/layout/pageLifecycle";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { t, type I18nKey, type Locale } from "../i18n";
import {
  clearIconCache,
  compactDatabase,
  discoverControllers,
  getSettings,
  getStorageStats,
  openDataDir,
  testControllerConnection,
} from "../ipc/commands";
import type {
  AppSettings,
  DiscoveredBackend,
  SettingsTab,
  StorageStats,
} from "../ipc/types";
import {
  appSettings,
  canControlCore, latestTick, coreStatus,
  setAppSettings,
  setSettingsTab,
  settingsTab,
  updateAppSettingsPatch,
} from "../stores/appStore";
import { maskUrl, privacyMode } from "../stores/privacyStore";
import { formatBytes } from "../utils/format";

const MonitorPreferences = lazy(() => import("../components/system/MonitorSettings"));
const REFRESH_OPTIONS = [1, 3, 5, 15, 0] as const;
const DELAY_TIMEOUT_OPTIONS = [3000, 5000, 8000] as const;
const DELAY_URL_PRESETS = [
  { label: "Google 204", url: "http://www.gstatic.com/generate_204" },
  { label: "Cloudflare 204", url: "https://cp.cloudflare.com/generate_204" },
] as const;

const SETTINGS_TABS: { id: SettingsTab; labelKey: I18nKey }[] = [
  { id: "general", labelKey: "settings.tab.general" },
  { id: "connection", labelKey: "settings.tab.connection" },
  { id: "menubar", labelKey: "settings.tab.menubar" },
  { id: "appearance", labelKey: "settings.tab.appearance" },
  { id: "storage", labelKey: "settings.tab.storage" },
];

export function SettingsPage() {
  const [form, setForm] = createSignal<AppSettings>({ ...appSettings() });
  const [fromDiscovery, setFromDiscovery] = createSignal(false);
  const [discovered, setDiscovered] = createSignal<DiscoveredBackend[]>([]);
  const [scanning, setScanning] = createSignal(false);
  const [showSecret, setShowSecret] = createSignal(false);
  const [testing, setTesting] = createSignal(false);
  const [testResult, setTestResult] = createSignal<{ ok: boolean; msg: string } | null>(null);
  const [savedToast, setSavedToast] = createSignal<string | null>(null);
  const [saveError, setSaveError] = createSignal<string | null>(null);

  // Storage Tab state
  const [storage, setStorage] = createSignal<StorageStats | null>(null);
  const [loadingStorage, setLoadingStorage] = createSignal(false);
  const [compacting, setCompacting] = createSignal(false);
  const [clearingIcons, setClearingIcons] = createSignal(false);
  const [storageNotice, setStorageNotice] = createSignal<string | null>(null);

  const flashToast = (msg: string) => {
    setSavedToast(msg);
    setTimeout(() => setSavedToast(null), 2400);
  };

  const loadStorage = async () => {
    if (loadingStorage()) return;
    setLoadingStorage(true);
    try {
      setStorage(await getStorageStats());
    } catch (err) {
      setSaveError(formatSettingsError(err));
    } finally {
      setLoadingStorage(false);
    }
  };

  onMount(async () => {
    try {
      const current = await getSettings();
      setForm(current);
      setAppSettings(current);
    } catch {
      // ignore
    }
  });

  // Load disk/WAL/icon stats lazily only when entering the Storage tab.
  const pageVisible = usePageVisible();
  createEffect(on([pageVisible, settingsTab], ([visible, tab]) => {
    if (visible && tab === "storage" && !storage()) void loadStorage();
  }));

  const handleScan = async () => {
    setScanning(true);
    try {
      setDiscovered(await discoverControllers());
    } finally {
      setScanning(false);
    }
  };

  const applyDiscovered = (item: DiscoveredBackend) => {
    if (item.unixOnly || !item.controllerUrl) return;
    setFromDiscovery(true);
    setTestResult(null);
    setForm((prev) => ({
      ...prev,
      controllerUrl: item.controllerUrl,
      socketPath: item.socketPath ?? "",
      secret: "",
    }));
  };

  const handleTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const ver = await testControllerConnection(form().controllerUrl, form().secret, fromDiscovery());
      setTestResult({ ok: true, msg: `${t("settings.testOk")} (${ver})` });
    } catch (e) {
      setTestResult({ ok: false, msg: `${t("settings.testFail")}: ${formatSettingsError(e)}` });
    } finally {
      setTesting(false);
    }
  };

  const handleImmediatePatch = async (patch: Partial<AppSettings>) => {
    setForm((prev) => ({ ...prev, ...patch }));
    setSaveError(null);
    try {
      const updated = await updateAppSettingsPatch(patch);
      setForm(updated);
    } catch (e) {
      setSaveError(formatSettingsError(e));
    }
  };

  const handleSaveConnection = async () => {
    setSaveError(null);
    try {
      const updated = await updateAppSettingsPatch({
        controllerUrl: form().controllerUrl,
        socketPath: form().socketPath,
        secret: form().secret,
      }, fromDiscovery());
      setFromDiscovery(false);
      setForm(updated);
      flashToast(t("settings.saved"));
    } catch (e) {
      setSaveError(formatSettingsError(e));
    }
  };

  const handleSaveDelayUrl = async () => {
    setSaveError(null);
    try {
      const updated = await updateAppSettingsPatch({
        delayTestUrl: form().delayTestUrl,
      });
      setForm(updated);
      flashToast(t("settings.saved"));
    } catch (e) {
      setSaveError(formatSettingsError(e));
    }
  };

  const handleSaveRetention = async () => {
    setSaveError(null);
    try {
      const updated = await updateAppSettingsPatch({
        retentionMinuteDays: form().retentionMinuteDays,
        retentionHourDays: form().retentionHourDays,
      });
      setForm(updated);
      flashToast(t("settings.saved"));
    } catch (e) {
      setSaveError(formatSettingsError(e));
    }
  };

  const handleCompactDb = async () => {
    setCompacting(true);
    setStorageNotice(null);
    try {
      const updated = await compactDatabase();
      setStorage(updated);
      setStorageNotice(t("storage.compactDone"));
      setTimeout(() => setStorageNotice(null), 3000);
    } catch (e) {
      setSaveError(formatSettingsError(e));
    } finally {
      setCompacting(false);
    }
  };

  const handleClearIcons = async () => {
    setClearingIcons(true);
    setStorageNotice(null);
    try {
      const updated = await clearIconCache();
      setStorage(updated);
      setStorageNotice(t("storage.clearIconsDone"));
      setTimeout(() => setStorageNotice(null), 3000);
    } catch (e) {
      setSaveError(formatSettingsError(e));
    } finally {
      setClearingIcons(false);
    }
  };

  const formatEarliest = (ts?: number) => {
    if (!ts) return t("storage.noData");
    const d = new Date(ts * 1000);
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(
      d.getDate()
    ).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}:${String(
      d.getMinutes()
    ).padStart(2, "0")}`;
  };

  const totalFootprint = () => {
    const s = storage();
    return s ? s.dbMainBytes + s.dbWalBytes + s.iconsBytes : 0;
  };

  const totalBuckets = () => {
    const s = storage();
    return s ? s.minuteRows + s.hourRows + s.dayRows + s.processRows : 0;
  };

  const footprintShare = (bytes: number) => {
    const tot = totalFootprint();
    if (tot <= 0 || bytes <= 0) return 0;
    return Math.max(1.5, (bytes / tot) * 100);
  };

  return (
    <div class="h-full flex flex-col overflow-hidden">
      {/* Pinned 52px Unified macOS Preferences Toolbar with Centered Segmented Control */}
      <UnifiedToolbar
        title={t("settings.title")}
        center={
          <div class="macos-segmented">
            <For each={SETTINGS_TABS}>
              {(tab) => (
                <button
                  type="button"
                  data-active={settingsTab() === tab.id}
                  onClick={() => {
                    setSettingsTab(tab.id);
                  }}
                  class="macos-segmented-btn lg:!px-3.5"
                >
                  {t(tab.labelKey)}
                </button>
              )}
            </For>
          </div>
        }
        right={
          <span
            class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-micro font-medium"
            style={{
              background: canControlCore()
                ? "var(--status-ok-soft)"
                : "var(--status-warn-soft)",
              color: canControlCore()
                ? "var(--status-ok)"
                : "var(--status-warn)",
            }}
          >
            <span
              class="w-1.5 h-1.5 rounded-full"
              style={{
                background: canControlCore()
                  ? "var(--status-ok)"
                  : "var(--status-warn)",
              }}
            />
            {canControlCore()
              ? `${t("settings.status.connected")} · ${latestTick().backendMode}`
              : t("settings.status.disconnected")}
          </span>
        }
      />

      {/* Tab Content */}
      <div class="flex-1 overflow-y-auto px-6 py-6">
        <div class="max-w-2xl mx-auto space-y-5">
          <Switch>
            {/* TAB 1: GENERAL */}
            <Match when={settingsTab() === "general"}>
              <section class="space-y-2">
                <h2 class="px-1 text-section font-semibold">{t("settings.section.general")}</h2>

                <div class="macos-settings-group text-control">
                  {/* Language */}
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("settings.language")}</div>
                    <div class="macos-segmented shrink-0">
                      <For
                        each={[
                          { id: "zh" as Locale, label: "简体中文" },
                          { id: "en" as Locale, label: "English" },
                        ]}
                      >
                        {(opt) => (
                          <button
                            type="button"
                            data-active={form().language === opt.id}
                            onClick={() => void handleImmediatePatch({ language: opt.id })}
                            class="macos-segmented-btn !px-3"
                          >
                            {opt.label}
                          </button>
                        )}
                      </For>
                    </div>
                  </div>

                  {/* Launch at Login */}
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("settings.autoStart")}</div>
                    <button
                      type="button"
                      role="switch"
                      aria-label={t("settings.autoStart")}
                      aria-checked={form().autoStart}
                      onClick={() =>
                        void handleImmediatePatch({ autoStart: !form().autoStart })
                      }
                      class="macos-switch"
                    >
                      <span class="macos-switch-thumb" />
                    </button>
                  </div>

                  {/* Screenshot Privacy Mode */}
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("settings.privacyMode")}</div>
                    <button
                      type="button"
                      role="switch"
                      aria-label={t("settings.privacyMode")}
                      aria-checked={privacyMode()}
                      onClick={() =>
                        void handleImmediatePatch({
                          privacyMode: !privacyMode(),
                        })
                      }
                      class="macos-switch"
                    >
                      <span class="macos-switch-thumb" />
                    </button>
                  </div>

                  {/* Overview Auto-Refresh */}
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("settings.refreshInterval")}</div>
                    <div class="macos-segmented shrink-0 tabular-nums">
                      <For each={REFRESH_OPTIONS}>
                        {(sec) => (
                          <button
                            type="button"
                            data-active={form().overviewRefreshSec === sec}
                            onClick={() =>
                              void handleImmediatePatch({ overviewRefreshSec: sec })
                            }
                            class="macos-segmented-btn"
                          >
                            {sec === 0 ? t("filter.manual") : `${sec}s`}
                          </button>
                        )}
                      </For>
                    </div>
                  </div>
                </div>
                <Show when={saveError()}>
                  <div class="px-1 text-control font-medium" style={{ color: "var(--status-danger)" }}>
                    {privacyMode() ? t("privacy.error") : saveError()}
                  </div>
                </Show>
              </section>
              <UpdateSettings />
            </Match>

            {/* TAB 2: CORE & PROXY */}
            <Match when={settingsTab() === "connection"}>
              <CoreSettings />

              {/* Latency Test */}
              <section class="space-y-2">
                <h2 class="px-1 text-section font-semibold">{t("settings.section.proxies")}</h2>

                <div class="macos-settings-group text-control">
                  {/* Delay Test URL */}
                  <div class="macos-settings-row !items-start">
                    <div class="font-medium text-body pt-1">{t("settings.delayTestUrl")}</div>
                    <div class="w-80 shrink-0 space-y-2">
                      <div class="flex items-center gap-2">
                        <input
                          type="text"
                          value={maskUrl(form().delayTestUrl)}
                          readOnly={privacyMode()}
                          onInput={(e) =>
                            setForm({ ...form(), delayTestUrl: e.currentTarget.value })
                          }
                          onKeyDown={(e) => {
                            if (!privacyMode() && e.key === "Enter") {
                              void handleSaveDelayUrl();
                            }
                          }}
                          placeholder="http://www.gstatic.com/generate_204"
                          class="macos-input flex-1 min-w-0 h-7 px-2.5 font-mono text-control"
                        />
                        <button
                          type="button"
                          disabled={privacyMode()}
                          onClick={() => void handleSaveDelayUrl()}
                          class="pico-btn"
                          data-primary="true"
                        >
                          {t("settings.save")}
                        </button>
                      </div>
                      <div class="flex items-center gap-1.5 flex-wrap">
                        <For each={DELAY_URL_PRESETS}>
                          {(preset) => (
                            <button
                              type="button"
                              disabled={privacyMode()}
                              onClick={() =>
                                void handleImmediatePatch({ delayTestUrl: preset.url })
                              }
                              class="pico-btn !h-6 !px-2"
                              data-active={form().delayTestUrl === preset.url}
                            >
                              {preset.label}
                            </button>
                          )}
                        </For>
                      </div>
                    </div>
                  </div>

                  {/* Delay Timeout */}
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("settings.delayTimeout")}</div>
                    <div class="macos-segmented shrink-0 tabular-nums">
                      <For each={DELAY_TIMEOUT_OPTIONS}>
                        {(ms) => (
                          <button
                            type="button"
                            data-active={form().delayTestTimeoutMs === ms}
                            onClick={() =>
                              void handleImmediatePatch({ delayTestTimeoutMs: ms })
                            }
                            class="macos-segmented-btn"
                          >
                            {ms} ms
                          </button>
                        )}
                      </For>
                    </div>
                  </div>
                </div>

                <Show when={saveError() || savedToast()}>
                  <div class="flex items-center justify-end gap-3 px-1">
                    <Show when={saveError()}>
                      <span
                        class="text-control font-medium"
                        style={{ color: "var(--status-danger)" }}
                      >
                        {privacyMode() ? t("privacy.error") : saveError()}
                      </span>
                    </Show>
                    <Show when={savedToast()}>
                      <span
                        class="text-control font-medium"
                        style={{ color: "var(--status-ok)" }}
                      >
                        {savedToast()}
                      </span>
                    </Show>
                  </div>
                </Show>
              </section>

              {/* External Controller (when not running built-in managed core) */}
              <Show when={coreStatus()?.source !== "managed" && coreStatus()?.source !== "repair"}>
                <section class="space-y-2">
                  <h2 class="px-1 text-section font-semibold">{t("settings.section.connection")}</h2>

                  <div class="macos-settings-group text-control">
                    {/* Auto-Discovery */}
                    <div class="macos-settings-row">
                      <div class="font-medium text-body">{t("settings.scan")}</div>
                      <button
                        type="button"
                        onClick={handleScan}
                        disabled={scanning()}
                        class="pico-btn"
                      >
                        {scanning() ? t("settings.scanning") : t("settings.scan")}
                      </button>
                    </div>

                    <Show when={discovered().length > 0}>
                      <div
                        class="px-4 py-3 space-y-1.5 border-t"
                        style={{
                          "border-color": "var(--separator)",
                          background: "var(--surface-subtle)",
                        }}
                      >
                        <For each={discovered()}>
                          {(item) => (
                            <div
                              class="flex items-center justify-between gap-3 px-3 py-2 rounded-[10px]"
                              style={{ background: "var(--surface-elevated)" }}
                            >
                              <div class="min-w-0">
                                <div class="font-medium flex items-center gap-2 flex-wrap">
                                  <span>{item.name}</span>
                                  <span
                                    class="px-1.5 py-0.5 rounded text-micro font-medium"
                                    style={{
                                      background: item.reachable
                                        ? "var(--status-ok-soft)"
                                        : item.unixOnly
                                          ? "var(--status-warn-soft)"
                                          : "var(--surface-control)",
                                      color: item.reachable
                                        ? "var(--status-ok)"
                                        : item.unixOnly
                                          ? "var(--status-warn)"
                                          : "var(--label-secondary)",
                                    }}
                                  >
                                    {item.reachable
                                      ? t("settings.reachable")
                                      : item.unixOnly
                                        ? t("settings.unixOnly")
                                        : t("settings.unreachable")}
                                  </span>
                                </div>
                                <div
                                  class="text-micro font-mono truncate mt-0.5"
                                  style={{ color: "var(--label-secondary)" }}
                                >
                                  {privacyMode()
                                    ? maskUrl(item.controllerUrl || item.socketPath || "")
                                    : item.controllerUrl || item.socketPath}{" "}
                                  · {item.source}
                                </div>
                              </div>
                              <button
                                type="button"
                                disabled={item.unixOnly || !item.controllerUrl}
                                onClick={() => applyDiscovered(item)}
                                class="pico-btn"
                                data-active="true"
                              >
                                {t("settings.fillConfig")}
                              </button>
                            </div>
                          )}
                        </For>
                      </div>
                    </Show>

                    {/* Controller URL */}
                    <div class="macos-settings-row">
                      <div class="font-medium text-body">{t("settings.controllerUrl")}</div>
                      <div class="flex items-center gap-2 shrink-0 w-72">
                        <input
                          type="text"
                          value={
                            privacyMode()
                              ? maskUrl(form().controllerUrl)
                              : form().controllerUrl
                          }
                          readOnly={privacyMode()}
                          onInput={(e) => {
                            if (privacyMode()) return;
                            setTestResult(null);
                            setFromDiscovery(false);
                            setForm({ ...form(), controllerUrl: e.currentTarget.value });
                          }}
                          placeholder="http://127.0.0.1:9090"
                          class="macos-input flex-1 min-w-0 h-7 px-2.5 font-mono text-control"
                        />
                        <button
                          type="button"
                          onClick={handleTest}
                          disabled={testing()}
                          class="pico-btn"
                        >
                          {testing() ? t("settings.testing") : t("settings.testConn")}
                        </button>
                      </div>
                    </div>

                    {/* Secret Row */}
                    <div class="macos-settings-row">
                      <div class="font-medium text-body">{t("settings.secret")}</div>
                      <div class="flex items-center gap-2 shrink-0 w-72">
                        <input
                          type={showSecret() && !privacyMode() ? "text" : "password"}
                          value={form().secret}
                          onInput={(e) => {
                            setTestResult(null);
                            setForm({ ...form(), secret: e.currentTarget.value });
                          }}
                          placeholder={t("core.secret")}
                          class="macos-input flex-1 min-w-0 h-7 px-2.5 font-mono text-control"
                        />
                        <button
                          type="button"
                          disabled={privacyMode()}
                          onClick={() => setShowSecret(!showSecret())}
                          title={
                            showSecret()
                              ? t("settings.hideSecret")
                              : t("settings.showSecret")
                          }
                          class="macos-icon-btn shrink-0 disabled:opacity-40"
                          style={{ background: "var(--surface-control)" }}
                        >
                          <Show when={showSecret() && !privacyMode()} fallback={<EyeIcon />}>
                            <EyeOffIcon />
                          </Show>
                        </button>
                      </div>
                    </div>

                    <Show when={testResult()}>
                      {(res) => (
                        <div
                          class="px-4 py-2 text-control border-t"
                          style={{
                            "border-color": "var(--separator)",
                            background: res().ok
                              ? "var(--status-ok-soft)"
                              : "var(--status-danger-soft)",
                            color: res().ok ? "var(--status-ok)" : "var(--status-danger)",
                          }}
                        >
                          {privacyMode() && !res().ok ? t("settings.testFail") : res().msg}
                        </div>
                      )}
                    </Show>
                  </div>

                  <div class="flex items-center justify-end gap-3 pt-1">
                    <button
                      type="button"
                      onClick={handleSaveConnection}
                      class="pico-btn"
                      data-primary="true"
                    >
                      {t("settings.save")}
                    </button>
                  </div>
                </section>
              </Show>
            </Match>

            {/* TAB 3: MENU BAR */}
            <Match when={settingsTab() === "menubar"}>
              <Suspense>
                <MonitorPreferences />
              </Suspense>
            </Match>

            {/* TAB 4: APPEARANCE */}
            <Match when={settingsTab() === "appearance"}>
              <AppearanceSettings />
            </Match>

            {/* TAB 5: STORAGE */}
            <Match when={settingsTab() === "storage"}>
              {/* Disk Footprint Bar & Summary */}
              <section class="space-y-2">
                <div class="flex items-center justify-between px-1">
                  <h2 class="text-section font-semibold">{t("storage.section.overview")}</h2>
                  <button
                    type="button"
                    onClick={() => void loadStorage()}
                    disabled={loadingStorage()}
                    class="inline-flex items-center gap-1 text-control font-medium cursor-pointer disabled:opacity-50"
                    style={{ color: "var(--label-secondary)" }}
                  >
                    <RefreshIcon
                      class={`w-3 h-3 ${loadingStorage() ? "animate-spin" : ""}`}
                    />
                    <span>{t("filter.refresh")}</span>
                  </button>
                </div>

                <div class="macos-card p-4 space-y-3.5 tabular-nums">
                  <div class="flex flex-wrap items-baseline justify-between gap-2">
                    <div>
                      <div
                        class="text-control"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.totalFootprint")}
                      </div>
                      <div class="text-kpi font-semibold tracking-tight mt-0.5">
                        {formatBytes(totalFootprint())}
                      </div>
                    </div>
                    <div
                      class="text-control text-right space-y-0.5"
                      style={{ color: "var(--label-secondary)" }}
                    >
                      <div>
                        {t("storage.records")}:{" "}
                        <strong style={{ color: "var(--label-primary)" }}>
                          {totalBuckets().toLocaleString()}
                        </strong>
                      </div>
                      <div>
                        {t("storage.since")}: {formatEarliest(storage()?.earliestTs)}
                      </div>
                    </div>
                  </div>

                  {/* macOS Storage-style composition bar */}
                  <div
                    class="w-full h-2.5 rounded-full overflow-hidden flex gap-[2px]"
                    style={{ background: "var(--rank-track)" }}
                  >
                    <div
                      class="h-full rounded-l-full transition-all duration-300"
                      style={{
                        width: `${footprintShare(storage()?.dbMainBytes ?? 0)}%`,
                        background: "var(--metric-down)",
                      }}
                    />
                    <div
                      class="h-full transition-all duration-300"
                      style={{
                        width: `${footprintShare(storage()?.dbWalBytes ?? 0)}%`,
                        background: "#7a95bd",
                      }}
                    />
                    <div
                      class="h-full rounded-r-full transition-all duration-300"
                      style={{
                        width: `${footprintShare(storage()?.iconsBytes ?? 0)}%`,
                        background: "var(--label-tertiary)",
                        opacity: 0.55,
                      }}
                    />
                  </div>

                  <div class="grid grid-cols-3 gap-2 text-control">
                    <div class="flex items-center gap-1.5">
                      <span
                        class="w-2 h-2 rounded-full shrink-0"
                        style={{ background: "var(--metric-down)" }}
                      />
                      <span style={{ color: "var(--label-secondary)" }}>
                        {t("storage.dbMain")}:
                      </span>
                      <span class="font-medium">
                        {formatBytes(storage()?.dbMainBytes ?? 0)}
                      </span>
                    </div>
                    <div class="flex items-center gap-1.5">
                      <span
                        class="w-2 h-2 rounded-full shrink-0"
                        style={{ background: "#7a95bd" }}
                      />
                      <span style={{ color: "var(--label-secondary)" }}>
                        {t("storage.dbWal")}:
                      </span>
                      <span class="font-medium">
                        {formatBytes(storage()?.dbWalBytes ?? 0)}
                      </span>
                    </div>
                    <div class="flex items-center gap-1.5">
                      <span
                        class="w-2 h-2 rounded-full shrink-0"
                        style={{ background: "var(--label-tertiary)", opacity: 0.6 }}
                      />
                      <span style={{ color: "var(--label-secondary)" }}>
                        {t("storage.iconCache")}:
                      </span>
                      <span class="font-medium">
                        {formatBytes(storage()?.iconsBytes ?? 0)} ({storage()?.iconsCount ?? 0})
                      </span>
                    </div>
                  </div>
                </div>
              </section>

              {/* Tiered Table Breakdown */}
              <section class="space-y-2">
                <h2 class="px-1 text-section font-semibold">{t("storage.tierTitle")}</h2>

                <div class="macos-settings-group text-control tabular-nums">
                  <div class="macos-settings-row">
                    <span class="font-medium text-body">{t("storage.table.minute")}</span>
                    <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
                      {(storage()?.minuteRows ?? 0).toLocaleString()}
                    </span>
                  </div>
                  <div class="macos-settings-row">
                    <span class="font-medium text-body">{t("storage.table.hour")}</span>
                    <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
                      {(storage()?.hourRows ?? 0).toLocaleString()}
                    </span>
                  </div>
                  <div class="macos-settings-row">
                    <span class="font-medium text-body">{t("storage.table.day")}</span>
                    <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
                      {(storage()?.dayRows ?? 0).toLocaleString()}
                    </span>
                  </div>
                  <div class="macos-settings-row">
                    <span class="font-medium text-body">{t("storage.table.process")}</span>
                    <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
                      {(storage()?.processRows ?? 0).toLocaleString()}
                    </span>
                  </div>

                  <div
                    class="px-4 py-2.5 border-t flex flex-wrap items-center gap-4 text-control"
                    style={{
                      "border-color": "var(--separator)",
                      background: "var(--surface-subtle)",
                      color: "var(--label-secondary)",
                    }}
                  >
                    <span>
                      {t("storage.apps")}{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.appCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.processes")}{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.processCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.domains")}{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.domainCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.proxies")}{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.proxyCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.rules")}{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.ruleCount ?? 0}
                      </strong>
                    </span>
                  </div>
                </div>
              </section>

              {/* Retention Policy */}
              <section class="space-y-2">
                <h2 class="px-1 text-section font-semibold">{t("storage.retentionTitle")}</h2>

                <div class="macos-settings-group text-control">
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("storage.retentionMinute")}</div>
                    <div class="flex items-center gap-2 shrink-0">
                      <input
                        type="number"
                        min={1}
                        max={30}
                        value={form().retentionMinuteDays}
                        onInput={(e) =>
                          setForm({
                            ...form(),
                            retentionMinuteDays: Number(e.currentTarget.value) || 7,
                          })
                        }
                        class="macos-input w-20 h-7 px-2.5 text-right tabular-nums"
                      />
                      <span
                        class="w-8 text-control"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.daysUnit")}
                      </span>
                    </div>
                  </div>

                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("storage.retentionHour")}</div>
                    <div class="flex items-center gap-2 shrink-0">
                      <input
                        type="number"
                        min={7}
                        max={365}
                        value={form().retentionHourDays}
                        onInput={(e) =>
                          setForm({
                            ...form(),
                            retentionHourDays: Number(e.currentTarget.value) || 90,
                          })
                        }
                        class="macos-input w-20 h-7 px-2.5 text-right tabular-nums"
                      />
                      <span
                        class="w-8 text-control"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.daysUnit")}
                      </span>
                    </div>
                  </div>
                </div>

                <div class="flex items-center justify-end gap-3 pt-1">
                  <Show when={savedToast()}>
                    <span
                      class="text-control font-medium"
                      style={{ color: "var(--status-ok)" }}
                    >
                      {savedToast()}
                    </span>
                  </Show>
                  <button
                    type="button"
                    onClick={handleSaveRetention}
                    class="pico-btn"
                    data-primary="true"
                  >
                    {t("settings.save")}
                  </button>
                </div>
              </section>

              {/* Maintenance */}
              <section class="space-y-2">
                <h2 class="px-1 text-section font-semibold">{t("storage.maintTitle")}</h2>

                <div class="macos-settings-group text-control">
                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("storage.openDir")}</div>
                    <button
                      type="button"
                      onClick={() => void openDataDir()}
                      class="pico-btn"
                    >
                      <FolderIcon class="size-3.5" />
                      <span>{t("storage.openDir")}</span>
                    </button>
                  </div>

                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("storage.compact")}</div>
                    <button
                      type="button"
                      onClick={handleCompactDb}
                      disabled={compacting()}
                      class="pico-btn"
                    >
                      <CompactIcon class="size-3.5" />
                      <span>
                        {compacting() ? t("storage.compacting") : t("storage.compact")}
                      </span>
                    </button>
                  </div>

                  <div class="macos-settings-row">
                    <div class="font-medium text-body">{t("storage.clearIcons")}</div>
                    <button
                      type="button"
                      onClick={handleClearIcons}
                      disabled={clearingIcons()}
                      class="pico-btn"
                    >
                      <TrashIcon class="size-3.5" />
                      <span>
                        {clearingIcons()
                          ? t("storage.clearingIcons")
                          : t("storage.clearIcons")}
                      </span>
                    </button>
                  </div>

                  <Show when={storageNotice()}>
                    {(msg) => (
                      <div
                        class="px-4 py-2 text-control border-t"
                        style={{
                          "border-color": "var(--separator)",
                          background: "var(--status-ok-soft)",
                          color: "var(--status-ok)",
                        }}
                      >
                        {msg()}
                      </div>
                    )}
                  </Show>
                </div>
              </section>
            </Match>
          </Switch>
        </div>
      </div>
    </div>
  );
}
