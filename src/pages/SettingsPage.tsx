import { createSignal, For, Match, onMount, Show, Switch } from "solid-js";
import {
  CompactIcon,
  EyeIcon,
  EyeOffIcon,
  FolderIcon,
  RefreshIcon,
  TrashIcon,
} from "../components/common/Icons";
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
  latestTick,
  setAppSettings,
  setSettingsTab,
  settingsTab,
  updateAppSettingsPatch,
} from "../stores/appStore";
import { maskUrl, privacyMode } from "../stores/privacyStore";
import { formatBytes } from "../utils/format";

const REFRESH_OPTIONS = [1, 3, 5, 15, 0] as const;
const DELAY_TIMEOUT_OPTIONS = [3000, 5000, 8000] as const;
const DELAY_URL_PRESETS = [
  { label: "Google 204", url: "http://www.gstatic.com/generate_204" },
  { label: "Cloudflare 204", url: "https://cp.cloudflare.com/generate_204" },
] as const;

const SETTINGS_TABS: { id: SettingsTab; labelKey: I18nKey }[] = [
  { id: "connection", labelKey: "settings.tab.connection" },
  { id: "general", labelKey: "settings.tab.general" },
  { id: "storage", labelKey: "settings.tab.storage" },
];

export function SettingsPage() {
  const [form, setForm] = createSignal<AppSettings>({ ...appSettings() });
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
    setLoadingStorage(true);
    try {
      setStorage(await getStorageStats());
    } finally {
      setLoadingStorage(false);
    }
  };

  onMount(async () => {
    void loadStorage();
    try {
      const current = await getSettings();
      setForm(current);
      setAppSettings(current);
    } catch {
      // ignore
    }
  });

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
    setTestResult(null);
    setForm((prev) => ({
      ...prev,
      controllerUrl: item.controllerUrl,
      socketPath: item.socketPath ?? "",
      secret: item.secret,
    }));
  };

  const handleTest = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const ver = await testControllerConnection(form().controllerUrl, form().secret);
      setTestResult({ ok: true, msg: `${t("settings.testOk")} (${ver})` });
    } catch (e) {
      setTestResult({ ok: false, msg: `${t("settings.testFail")}: ${String(e)}` });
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
      setSaveError(String(e));
    }
  };

  const handleSaveConnection = async () => {
    setSaveError(null);
    try {
      const updated = await updateAppSettingsPatch({
        controllerUrl: form().controllerUrl,
        socketPath: form().socketPath,
        secret: form().secret,
      });
      setForm(updated);
      flashToast(t("settings.saved"));
    } catch (e) {
      setSaveError(String(e));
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
      setSaveError(String(e));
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
      setSaveError(String(e));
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
      setSaveError(String(e));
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
      setSaveError(String(e));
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
      {/* Pinned 52px Unified macOS Preferences Toolbar with Centered 3-Tab Segmented Control */}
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
                    if (tab.id === "storage") void loadStorage();
                  }}
                  class="macos-segmented-btn !px-3.5"
                >
                  {t(tab.labelKey)}
                </button>
              )}
            </For>
          </div>
        }
        right={
          <span
            class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-[11px] font-medium"
            style={{
              background: latestTick().connected
                ? "var(--status-ok-soft)"
                : "var(--status-warn-soft)",
              color: latestTick().connected
                ? "var(--status-ok)"
                : "var(--status-warn)",
            }}
          >
            <span
              class="w-1.5 h-1.5 rounded-full"
              style={{
                background: latestTick().connected
                  ? "var(--status-ok)"
                  : "var(--status-warn)",
              }}
            />
            {latestTick().connected
              ? `${t("settings.status.connected")} · ${latestTick().backendMode}`
              : t("settings.status.disconnected")}
          </span>
        }
      />

      {/* Tab Content */}
      <div class="flex-1 overflow-y-auto px-6 py-6">
        <div class="max-w-2xl mx-auto space-y-5">
          <Switch>
            {/* TAB 1: CONNECTION */}
            <Match when={settingsTab() === "connection"}>
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("settings.section.connection")}
                </div>

                <div class="macos-settings-group text-xs">
                  {/* Auto-Discovery */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("settings.scan")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.scanDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={handleScan}
                      disabled={scanning()}
                      class="px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer disabled:opacity-50 shrink-0 transition-colors"
                      style={{
                        background: "var(--surface-control)",
                        color: "var(--label-primary)",
                      }}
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
                            style={{
                              background: "var(--surface-elevated)",
                            }}
                          >
                            <div class="min-w-0">
                              <div class="font-medium flex items-center gap-2 flex-wrap">
                                <span>{item.name}</span>
                                <span
                                  class="px-1.5 py-0.2 rounded text-[10px] font-medium"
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
                                class="text-[11px] font-mono truncate mt-0.5"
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
                              class="px-2.5 py-1 rounded-md font-medium cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed shrink-0"
                              style={{
                                background: "var(--accent-soft)",
                                color: "var(--accent)",
                              }}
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
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("settings.controllerUrl")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.controllerUrlDesc")}
                      </div>
                    </div>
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
                          setForm({ ...form(), controllerUrl: e.currentTarget.value });
                        }}
                        placeholder="http://127.0.0.1:9090"
                        class="macos-input flex-1 min-w-0 px-2.5 py-1.5 font-mono text-xs"
                      />
                      <button
                        type="button"
                        onClick={handleTest}
                        disabled={testing()}
                        class="px-2.5 py-1.5 rounded-lg font-medium cursor-pointer disabled:opacity-50 shrink-0 transition-colors"
                        style={{
                          background: "var(--accent-soft)",
                          color: "var(--accent)",
                        }}
                      >
                        {testing() ? t("settings.testing") : t("settings.testConn")}
                      </button>
                    </div>
                  </div>

                  {/* Secret Row — Linear SVG Eye Icon (ZERO Emoji!) */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("settings.secret")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.secretDesc")}
                      </div>
                    </div>
                    <div class="flex items-center gap-2 shrink-0 w-72">
                      <input
                        type={showSecret() && !privacyMode() ? "text" : "password"}
                        value={form().secret}
                        onInput={(e) => {
                          setTestResult(null);
                          setForm({ ...form(), secret: e.currentTarget.value });
                        }}
                        placeholder="Secret"
                        class="macos-input flex-1 min-w-0 px-2.5 py-1.5 font-mono text-xs"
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
                        class="macos-icon-btn !w-8 !h-8 shrink-0 disabled:opacity-40"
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
                        class="px-4 py-2 text-xs border-t"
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
                  <Show when={saveError()}>
                    <span
                      class="text-xs font-medium"
                      style={{ color: "var(--status-danger)" }}
                    >
                      {privacyMode() ? t("privacy.error") : saveError()}
                    </span>
                  </Show>
                  <Show when={savedToast()}>
                    <span
                      class="text-xs font-medium"
                      style={{ color: "var(--status-ok)" }}
                    >
                      {savedToast()}
                    </span>
                  </Show>
                  <button
                    type="button"
                    onClick={handleSaveConnection}
                    class="px-4 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer transition-opacity hover:opacity-90"
                    style={{ background: "var(--accent)" }}
                  >
                    {t("settings.save")}
                  </button>
                </div>
              </section>
            </Match>

            {/* TAB 2: GENERAL */}
            <Match when={settingsTab() === "general"}>
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("settings.section.general")}
                </div>

                <div class="macos-settings-group text-xs">
                  {/* Language */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("settings.language")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.languageDesc")}
                      </div>
                    </div>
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

                  {/* Auto-Refresh Cadence (Single Source of Truth!) */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("settings.refreshInterval")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.refreshIntervalDesc")}
                      </div>
                    </div>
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

                  {/* Launch at Login */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("settings.autoStart")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.autoStartDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={form().autoStart}
                      onClick={() =>
                        void handleImmediatePatch({ autoStart: !form().autoStart })
                      }
                      class="macos-switch"
                    >
                      <span class="macos-switch-thumb" />
                    </button>
                  </div>

                  {/* Menu Bar Speed */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("settings.showTraySpeed")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.showTraySpeedDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      role="switch"
                      aria-checked={form().showTraySpeed}
                      onClick={() =>
                        void handleImmediatePatch({
                          showTraySpeed: !form().showTraySpeed,
                        })
                      }
                      class="macos-switch"
                    >
                      <span class="macos-switch-thumb" />
                    </button>
                  </div>

                  {/* Screenshot Privacy Mode */}
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("settings.privacyMode")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.privacyModeDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      role="switch"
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
                </div>

                <p
                  class="px-1 text-[11.5px]"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("settings.bgTip")}
                </p>
              </section>

              {/* Proxies & Latency Test Settings */}
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("settings.section.proxies")}
                </div>

                <div class="macos-settings-group text-xs">
                  {/* Delay Test URL */}
                  <div class="macos-settings-row !items-start">
                    <div class="min-w-0 pt-0.5">
                      <div class="font-medium text-[13px]">
                        {t("settings.delayTestUrl")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.delayTestUrlDesc")}
                      </div>
                    </div>
                    <div class="w-80 shrink-0 space-y-1.5">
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
                          class="macos-input flex-1 min-w-0 px-2.5 py-1.5 font-mono text-xs"
                        />
                        <button
                          type="button"
                          disabled={privacyMode()}
                          onClick={() => void handleSaveDelayUrl()}
                          class="px-2.5 py-1.5 rounded-lg font-medium cursor-pointer shrink-0 transition-colors"
                          style={{
                            background: "var(--accent-soft)",
                            color: "var(--accent)",
                          }}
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
                              class="px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
                              style={{
                                background:
                                  form().delayTestUrl === preset.url
                                    ? "var(--accent-soft)"
                                    : "var(--surface-control)",
                                color:
                                  form().delayTestUrl === preset.url
                                    ? "var(--accent)"
                                    : "var(--label-secondary)",
                              }}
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
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("settings.delayTimeout")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("settings.delayTimeoutDesc")}
                      </div>
                    </div>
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
                        class="text-xs font-medium"
                        style={{ color: "var(--status-danger)" }}
                      >
                        {privacyMode() ? t("privacy.error") : saveError()}
                      </span>
                    </Show>
                    <Show when={savedToast()}>
                      <span
                        class="text-xs font-medium"
                        style={{ color: "var(--status-ok)" }}
                      >
                        {savedToast()}
                      </span>
                    </Show>
                  </div>
                </Show>
              </section>
            </Match>

            {/* TAB 3: DATA & STORAGE */}
            <Match when={settingsTab() === "storage"}>
              {/* Disk Footprint Bar & Summary */}
              <section class="space-y-2">
                <div class="flex items-center justify-between px-1">
                  <span
                    class="text-[11px] font-semibold uppercase tracking-wider"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("storage.section.overview")}
                  </span>
                  <button
                    type="button"
                    onClick={() => void loadStorage()}
                    disabled={loadingStorage()}
                    class="inline-flex items-center gap-1 text-[11px] font-medium cursor-pointer disabled:opacity-50"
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
                        class="text-[11px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.totalFootprint")}
                      </div>
                      <div class="text-2xl font-semibold tracking-tight mt-0.5">
                        {formatBytes(totalFootprint())}
                      </div>
                    </div>
                    <div
                      class="text-[11px] text-right space-y-0.5"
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

                  <div class="grid grid-cols-3 gap-2 text-[11px]">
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
                        {formatBytes(storage()?.iconsBytes ?? 0)} (
                        {storage()?.iconsCount ?? 0})
                      </span>
                    </div>
                  </div>
                </div>
              </section>

              {/* Tiered Table Breakdown */}
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("storage.tierTitle")}
                </div>

                <div class="macos-settings-group text-xs">
                  <div
                    class="grid grid-cols-12 gap-2 px-4 py-2 text-[10.5px] font-medium border-b"
                    style={{
                      background: "var(--surface-subtle)",
                      "border-color": "var(--separator)",
                      color: "var(--label-tertiary)",
                    }}
                  >
                    <div class="col-span-5">{t("storage.col.table")}</div>
                    <div class="col-span-5">{t("storage.col.desc")}</div>
                    <div class="col-span-2 text-right">{t("storage.col.rows")}</div>
                  </div>

                  <div
                    class="divide-y tabular-nums"
                    style={{ "border-color": "var(--separator-subtle)" }}
                  >
                    <div
                      class="grid grid-cols-12 gap-2 px-4 py-2.5 items-center"
                      style={{ "border-color": "var(--separator-subtle)" }}
                    >
                      <div class="col-span-5 font-medium">{t("storage.table.minute")}</div>
                      <div
                        class="col-span-5"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.table.minuteDesc")}
                      </div>
                      <div class="col-span-2 text-right font-semibold">
                        {(storage()?.minuteRows ?? 0).toLocaleString()}
                      </div>
                    </div>
                    <div
                      class="grid grid-cols-12 gap-2 px-4 py-2.5 items-center"
                      style={{ "border-color": "var(--separator-subtle)" }}
                    >
                      <div class="col-span-5 font-medium">{t("storage.table.hour")}</div>
                      <div
                        class="col-span-5"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.table.hourDesc")}
                      </div>
                      <div class="col-span-2 text-right font-semibold">
                        {(storage()?.hourRows ?? 0).toLocaleString()}
                      </div>
                    </div>
                    <div
                      class="grid grid-cols-12 gap-2 px-4 py-2.5 items-center"
                      style={{ "border-color": "var(--separator-subtle)" }}
                    >
                      <div class="col-span-5 font-medium">{t("storage.table.day")}</div>
                      <div
                        class="col-span-5"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.table.dayDesc")}
                      </div>
                      <div class="col-span-2 text-right font-semibold">
                        {(storage()?.dayRows ?? 0).toLocaleString()}
                      </div>
                    </div>
                    <div
                      class="grid grid-cols-12 gap-2 px-4 py-2.5 items-center"
                      style={{ "border-color": "var(--separator-subtle)" }}
                    >
                      <div class="col-span-5 font-medium">{t("storage.table.process")}</div>
                      <div
                        class="col-span-5"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.table.processDesc")}
                      </div>
                      <div class="col-span-2 text-right font-semibold">
                        {(storage()?.processRows ?? 0).toLocaleString()}
                      </div>
                    </div>
                  </div>

                  <div
                    class="px-4 py-2.5 border-t flex flex-wrap items-center gap-4 text-[11px] tabular-nums"
                    style={{
                      "border-color": "var(--separator)",
                      background: "var(--surface-subtle)",
                      color: "var(--label-secondary)",
                    }}
                  >
                    <span>
                      {t("storage.apps")}:{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.appCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.processes")}:{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.processCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.domains")}:{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.domainCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.proxies")}:{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.proxyCount ?? 0}
                      </strong>
                    </span>
                    <span>
                      {t("storage.rules")}:{" "}
                      <strong style={{ color: "var(--label-primary)" }}>
                        {storage()?.ruleCount ?? 0}
                      </strong>
                    </span>
                  </div>
                </div>
              </section>

              {/* Retention Policy */}
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("storage.retentionTitle")}
                </div>

                <div class="macos-settings-group text-xs">
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("storage.retentionMinute")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.retentionMinuteDesc")}
                      </div>
                    </div>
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
                        class="macos-input w-20 px-2.5 py-1.5 text-right tabular-nums"
                      />
                      <span
                        class="w-8 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.daysUnit")}
                      </span>
                    </div>
                  </div>

                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">
                        {t("storage.retentionHour")}
                      </div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.retentionHourDesc")}
                      </div>
                    </div>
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
                        class="macos-input w-20 px-2.5 py-1.5 text-right tabular-nums"
                      />
                      <span
                        class="w-8 text-[11.5px]"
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
                      class="text-xs font-medium"
                      style={{ color: "var(--status-ok)" }}
                    >
                      {savedToast()}
                    </span>
                  </Show>
                  <button
                    type="button"
                    onClick={handleSaveRetention}
                    class="px-4 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer transition-opacity hover:opacity-90"
                    style={{ background: "var(--accent)" }}
                  >
                    {t("settings.save")}
                  </button>
                </div>
              </section>

              {/* Actionable Maintenance Operations */}
              <section class="space-y-2">
                <div
                  class="px-1 text-[11px] font-semibold uppercase tracking-wider"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("storage.maintTitle")}
                </div>

                <div class="macos-settings-group text-xs">
                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("storage.openDir")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.openDirDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={() => void openDataDir()}
                      class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer shrink-0 transition-colors"
                      style={{
                        background: "var(--surface-control)",
                        color: "var(--label-primary)",
                      }}
                    >
                      <FolderIcon />
                      <span>{t("storage.openDir")}</span>
                    </button>
                  </div>

                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("storage.compact")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.compactDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={handleCompactDb}
                      disabled={compacting()}
                      class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer disabled:opacity-50 shrink-0 transition-colors"
                      style={{
                        background: "var(--surface-control)",
                        color: "var(--label-primary)",
                      }}
                    >
                      <CompactIcon />
                      <span>
                        {compacting() ? t("storage.compacting") : t("storage.compact")}
                      </span>
                    </button>
                  </div>

                  <div class="macos-settings-row">
                    <div class="min-w-0">
                      <div class="font-medium text-[13px]">{t("storage.clearIcons")}</div>
                      <div
                        class="mt-0.5 text-[11.5px]"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("storage.clearIconsDesc")}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={handleClearIcons}
                      disabled={clearingIcons()}
                      class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer disabled:opacity-50 shrink-0 transition-colors"
                      style={{
                        background: "var(--surface-control)",
                        color: "var(--label-primary)",
                      }}
                    >
                      <TrashIcon />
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
                        class="px-4 py-2 text-xs border-t"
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
