import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { FolderIcon, RefreshIcon } from "../common/Icons";
import { diagnosticColor, startupDiagnostics } from "../../utils/coreDiagnostics";
import { locale, t, type I18nKey } from "../../i18n";
import {
  activateProfile,
  clearCoreOwnerConflict,
  getGeoStatus,
  getSettings,
  importCoreProfile,
  leaveManagedCore,
  reclaimCoreOwnerConflict,
  restartCore,
  updateGeo,
} from "../../ipc/commands";
import type { CoreStatus, GeoStatus } from "../../ipc/types";
import { formatBytes } from "../../utils/format";
import {
  appSettings,
  coreStatus,
  receiveCoreStatus,
  refreshCoreStatus,
  refreshSysProxyStatus,
  setAppSettings,
  sysproxyStatus,
  updateAppSettingsPatch,
} from "../../stores/appStore";
import { privacyMode } from "../../stores/privacyStore";
import { CoreServiceSettings, withCoreService } from "./CoreServiceSettings";
import { TunSettings } from "./TunSettings";
import { describeSysProxyError, SysProxySettings } from "./SysProxySettings";

export function describeCoreError(code: string) {
  const [id, line] = code.split("@");
  const keys: Record<string, I18nKey> = {
    service_missing: "tun.required", service_incompatible: "tun.incompatible", service_unavailable: "tun.unavailable",
    service_invalidBundle: "tun.invalidBundle", denied: "tun.denied", installFailed: "tun.installFailed",
    yaml: "core.invalid", yaml_merge: "core.invalid", yaml_tag: "core.invalid", yaml_key: "core.invalid",
    host_access: "core.host", file_access: "core.files", no_rules: "core.rulesMissing",
    empty_group: "core.empty", missing_group: "core.empty", missing_member: "core.empty",
    empty_provider: "core.empty", provider: "core.provider", provider_policy: "core.provider",
    global_target: "core.global", download: "core.download", invalid_url: "core.download", too_large: "core.size",
    external_offline: "core.unreachable", external_only: "core.externalOnly",
    repair_settings: "core.repair", owner: "core.owner", private_ipc: "core.permissions",
    permissions: "core.permissions", unsafe_path: "core.permissions", missing_file: "core.files",
    modified_file: "core.files", binary: "core.integrity", geo: "core.integrity",
    tcp_conflict: "core.portBusy", udp_conflict: "core.portBusy", port_owner: "core.portBusy",
    invalid_port: "core.portInvalid",
    script: "core.checkFailed", script_timeout: "core.checkFailed", script_unauthorized: "core.checkFailed",
    pico_proxy_unavailable: "core.download", system_proxy_unavailable: "core.download", proxy_download: "core.download",
    profile_active: "core.failed", local_profile: "core.failed",
    rollback_failed: "core.rollback", storage: "core.storage", stale: "core.stale",
    rules_mismatch: "core.checkFailed", index_invalid: "core.storage", preflight: "core.checkFailed", preflight_timeout: "core.checkFailed",
    geo_update: "core.geoFailed", geo_invalid: "core.geoInvalid", geo_core_required: "core.geoNeedCore",
    invalid_name: "profiles.invalidName", invalid_interval: "profiles.invalidInterval",
  };
  if (id.startsWith("sysproxy_") || id === "invalid_bypass") {
    return describeSysProxyError(id);
  }
  return keys[id] ? t(keys[id]) + (line ? ` · ${t("core.line")} ${line}` : "") : t("core.failed");
}

export function formatSettingsError(err: unknown) {
  const text = String(err);
  const [id] = text.split("@");
  if (["external_offline", "external_only", "repair_settings", "stale", "storage", "settings", "invalid_bypass"].includes(id) || id.startsWith("sysproxy_")) {
    return describeCoreError(text);
  }
  return text;
}

function StartupDiagnostics() {
  const items = createMemo(() => startupDiagnostics(coreStatus()?.diagnostics ?? []));
  const time = createMemo(() => new Intl.DateTimeFormat(locale(), {
    month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
  }));
  return (
    <details class="macos-settings-group">
      <summary class="px-4 py-3 cursor-pointer text-body font-medium">
        {t("diagnostics.title")}
        <span class="ml-2 text-control font-normal tabular-nums" style={{ color: "var(--label-secondary)" }}>
          {items().length} / 12
        </span>
      </summary>
      <ol class="px-4 pb-3 space-y-1.5 select-text">
        <For each={items()} fallback={<li style={{ color: "var(--label-secondary)" }}>{t("diagnostics.empty")}</li>}>
          {(item) => (
            <li class="flex items-center gap-3">
              <time class="tabular-nums shrink-0" style={{ color: "var(--label-secondary)" }} dateTime={item.date.toISOString()}>
                {time().format(item.date)}
              </time>
              <span class="size-1.5 rounded-full shrink-0" style={{ background: diagnosticColor(item.code) }} />
              {t(`diagnostics.${item.code}`)}
            </li>
          )}
        </For>
      </ol>
    </details>
  );
}

export function CoreSettings() {
  const [url, setUrl] = createSignal("");
  const [portInput, setPortInput] = createSignal("");
  const [lastDraftId, setLastDraftId] = createSignal<string | null>(null);
  const [working, setWorking] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  const [geo, setGeo] = createSignal<GeoStatus | null>(null);
  const pending = () => working() || coreStatus()?.busy;
  const draft = () => coreStatus()?.draft;
  const managed = () => coreStatus()?.source === "managed";
  const error = () => failure() || coreStatus()?.error;
  const candidatePort = () => coreStatus()?.candidatePort ?? null;
  const ownerConflict = () => !!coreStatus()?.ownerConflict;
  const ownerOrphan = () => !!coreStatus()?.ownerOrphan;
  const muted = { color: "var(--label-secondary)" };

  createEffect(() => {
    const activePort = coreStatus()?.port;
    if (activePort) setPortInput(String(activePort));
  });
  createEffect(() => {
    coreStatus()?.seq;
    if (coreStatus()?.source !== "managed") {
      setGeo(null);
      return;
    }
    void getGeoStatus().then(setGeo).catch(() => {});
  });
  async function perform(task: () => Promise<CoreStatus>) {
    if (pending()) return;
    setWorking(true);
    setFailure("");
    try {
      const result = await task();
      receiveCoreStatus(result);
      setAppSettings(await getSettings());
      await refreshSysProxyStatus().catch(() => {});
    } catch (e) {
      setFailure(String(e));
      await refreshCoreStatus().catch(() => {});
      await refreshSysProxyStatus().catch(() => {});
    } finally { setWorking(false); }
  }
  function applyCandidatePort(port: number) {
    const d = draft();
    if (lastDraftId() && d && d.id === lastDraftId() && !d.issue) {
      void perform(() => withCoreService(() => activateProfile(d.id, port)));
    } else if (coreStatus()?.active) {
      void perform(() => withCoreService(() => restartCore(port)));
    } else if (d && !d.issue) {
      void perform(() => withCoreService(() => activateProfile(d.id, port)));
    }
  }
  const minPort = () => coreStatus()?.service?.state === "ready" && !coreStatus()?.service.simulated ? 1 : 1024;
  function parsedPort() {
    const n = Number(portInput().trim());
    return Number.isInteger(n) && n >= minPort() && n <= 65535 ? n : null;
  }
  async function runGeoUpdate() {
    if (pending() || !geo()?.canUpdate) return;
    setWorking(true);
    setFailure("");
    try {
      setGeo(await updateGeo());
      await refreshCoreStatus().catch(() => {});
    } catch (e) {
      setFailure(String(e));
      await refreshCoreStatus().catch(() => {});
      await getGeoStatus().then(setGeo).catch(() => {});
    } finally {
      setWorking(false);
    }
  }
  async function setProcessModePref(mode: "always" | "profile") {
    if (pending() || (appSettings().coreFindProcessMode ?? "always") === mode) return;
    setWorking(true);
    setFailure("");
    try {
      await updateAppSettingsPatch({ coreFindProcessMode: mode });
      await refreshCoreStatus().catch(() => {});
    } catch (e) {
      setFailure(String(e));
      await refreshCoreStatus().catch(() => {});
    } finally {
      setWorking(false);
    }
  }
  return (
    <section class="space-y-5 text-control">
      <Show when={coreStatus()?.service && coreStatus()?.service.state !== "unsupported"}>
        <CoreServiceSettings />
      </Show>
      <div class="space-y-2">
        <div class="px-1 flex items-center justify-between">
          <h2 class="text-section font-semibold">
            {t("core.title")}
            <Show when={coreStatus()?.version}>
              {(v) => <span class="ml-1.5 font-normal text-control" style={muted}>{v()}</span>}
            </Show>
          </h2>
          <Show when={pending()}>
            <span class="inline-flex items-center gap-1 text-control" style={muted}>
              <RefreshIcon class="w-3 h-3 animate-spin" />
              {t("core.working")}
            </span>
          </Show>
        </div>
        <Show when={coreStatus()?.source !== "repair"} fallback={
          <div class="macos-settings-group p-4 leading-5" style={{ color: "var(--status-danger)" }}>
            {t("core.repair")}
          </div>
        }>
          <div class="macos-settings-group">
            {/* Core Status Row */}
            <div class="macos-settings-row flex-wrap gap-3">
              <div class="min-w-0 space-y-1">
                <div class="text-body font-medium flex items-center gap-2 flex-wrap tabular-nums">
                  <span
                    class="w-2 h-2 rounded-full shrink-0"
                    style={{
                      background: coreStatus()?.port
                        ? "var(--status-ok)"
                        : "var(--label-tertiary)",
                    }}
                  />
                  <span>
                    {coreStatus()?.port
                      ? t("core.active")
                      : managed()
                        ? t("core.inactive")
                        : coreStatus()?.source === "external"
                          ? t("core.external")
                          : t("core.inactive")}
                  </span>
                  <Show when={coreStatus()?.port && !privacyMode()}>
                    <code class="text-control select-text font-mono" style={{ color: "var(--accent)" }}>
                      127.0.0.1:{coreStatus()?.port}
                    </code>
                  </Show>
                </div>
                <Show when={coreStatus()?.statisticsOffline}>
                  <div class="text-control" style={{ color: "var(--status-danger)" }}>
                    {t("core.offline")}
                  </div>
                </Show>
              </div>
              <div class="flex items-center gap-2 shrink-0">
                <Show when={coreStatus()?.active}>
                  <button
                    class="pico-btn"
                    disabled={pending()}
                    onClick={() => {
                      setLastDraftId(null);
                      void perform(() => withCoreService(() => restartCore()));
                    }}
                  >
                    {managed() ? t("core.restart") : t("core.resume")}
                  </button>
                </Show>
                <Show when={managed() && coreStatus()?.canReturn}>
                  <button
                    class="pico-btn"
                    disabled={pending()}
                    onClick={() => void perform(() => leaveManagedCore(true))}
                  >
                    {t("core.return")}
                  </button>
                </Show>
                <Show when={managed()}>
                  <button
                    class="pico-btn"
                    disabled={pending()}
                    onClick={() => void perform(() => leaveManagedCore(false))}
                  >
                    {t("core.stop")}
                  </button>
                </Show>
              </div>
            </div>

            {/* Listening Port */}
            <Show when={coreStatus()?.active}>
              <div class="macos-settings-row flex-wrap gap-3">
                <div class="min-w-0">
                  <div class="text-body font-medium">{t("core.portLabel")}</div>
                  <Show when={sysproxyStatus()?.hasPendingRecovery}>
                    <div class="mt-0.5 text-control" style={{ color: "var(--status-danger)" }}>
                      {t("sysproxy.err.pendingRecovery")}
                    </div>
                  </Show>
                </div>
                <form
                  class="flex items-center gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const next = parsedPort();
                    if (!next || pending() || next === coreStatus()?.port || sysproxyStatus()?.hasPendingRecovery) return;
                    setLastDraftId(null);
                    void perform(() => withCoreService(() => restartCore(next)));
                  }}
                >
                  <input
                    type="text"
                    inputMode="numeric"
                    aria-label={t("core.portLabel")}
                    placeholder={`${minPort()}–65535`}
                    value={portInput()}
                    class="macos-input w-24 h-7 px-2.5 font-mono text-right tabular-nums"
                    onInput={(e) => setPortInput(e.currentTarget.value)}
                  />
                  <button
                    class="pico-btn"
                    disabled={pending() || !parsedPort() || parsedPort() === coreStatus()?.port || !!sysproxyStatus()?.hasPendingRecovery}
                  >
                    {t("core.applyPort")}
                  </button>
                </form>
              </div>

              {/* Process Attribution */}
              <div class="macos-settings-row flex-wrap gap-3">
                <div class="min-w-0">
                  <div class="text-body font-medium">{t("core.processPref")}</div>
                  <Show
                    when={
                      (appSettings().coreFindProcessMode ?? "always") === "profile" &&
                      coreStatus()?.active &&
                      coreStatus()!.active!.processMode !== "always"
                    }
                  >
                    <div class="mt-0.5 text-control" style={{ color: "var(--status-warn)" }}>
                      {coreStatus()!.active!.processMode} · {t("core.processWarn")}
                    </div>
                  </Show>
                </div>
                <div class="macos-segmented shrink-0">
                  <button
                    type="button"
                    disabled={pending()}
                    data-active={(appSettings().coreFindProcessMode ?? "always") === "always"}
                    onClick={() => void setProcessModePref("always")}
                    class="macos-segmented-btn !px-3"
                  >
                    {t("core.processAlways")}
                  </button>
                  <button
                    type="button"
                    disabled={pending()}
                    data-active={appSettings().coreFindProcessMode === "profile"}
                    onClick={() => void setProcessModePref("profile")}
                    class="macos-segmented-btn !px-3"
                  >
                    {t("core.processFollowProfile")}
                  </button>
                </div>
              </div>
            </Show>

            {/* Quick Import only when managed core is not yet running */}
            <Show when={!managed()}>
              <div class="macos-settings-row flex-wrap gap-2">
                <button
                  class="pico-btn"
                  disabled={!coreStatus() || pending()}
                  onClick={() => void perform(() => importCoreProfile())}
                >
                  <FolderIcon class="w-3.5 h-3.5" />
                  {t("core.file")}
                </button>
                <form
                  class="flex items-center gap-2 flex-1 min-w-60"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const link = url().trim();
                    if (!link || !coreStatus() || pending()) return;
                    setUrl("");
                    void perform(() => importCoreProfile(link));
                  }}
                >
                  <input
                    type={privacyMode() ? "password" : "url"}
                    aria-label={t("core.url")}
                    placeholder={t("core.url")}
                    value={url()}
                    autocomplete="off"
                    spellcheck={false}
                    class="macos-input flex-1 min-w-0 h-7 px-2.5"
                    onInput={(e) => setUrl(e.currentTarget.value)}
                  />
                  <button
                    class="pico-btn"
                    data-primary="true"
                    disabled={!coreStatus() || !url().trim() || pending()}
                  >
                    {t("core.directDownload")}
                  </button>
                </form>
              </div>
              <Show when={draft()}>
                {(d) => (
                  <div class="macos-settings-row gap-3">
                    <div class="min-w-0 space-y-0.5">
                      <div class="font-medium tabular-nums">
                        {t("core.draft")} · {d().nodes} {t("proxies.nodesCount")} · {d().groups} {t("proxies.groupsCount")} · {d().rules} {t("core.rules")}
                      </div>
                      <Show when={d().issue}>
                        {(reason) => (
                          <div class="text-control" style={{ color: "var(--status-danger)" }}>
                            {describeCoreError(reason())}
                          </div>
                        )}
                      </Show>
                    </div>
                    <button
                      class="pico-btn"
                      data-primary="true"
                      disabled={pending() || !!d().issue}
                      onClick={() => {
                        setLastDraftId(d().id);
                        void perform(() => withCoreService(() => activateProfile(d().id)));
                      }}
                    >
                      {t("core.activate")}
                    </button>
                  </div>
                )}
              </Show>
            </Show>

            {/* Error Banner */}
            <Show when={error()}>
              {(e) => (
                <div
                  class="px-4 py-2.5 border-t flex items-center justify-between gap-3 flex-wrap leading-5"
                  role="alert"
                  style={{
                    "border-color": "var(--separator)",
                    background: "var(--status-danger-soft)",
                    color: "var(--status-danger)",
                  }}
                >
                  <span class="min-w-0 flex-1">
                    {e() === "owner" && ownerOrphan() ? t("core.ownerOrphan") : describeCoreError(e())}
                  </span>
                  <div class="flex items-center gap-2">
                    <Show when={candidatePort()}>
                      {(port) => (
                        <button
                          type="button"
                          class="pico-btn"
                          data-primary="true"
                          disabled={pending()}
                          onClick={() => applyCandidatePort(port())}
                        >
                          {t("core.usePort").replace("{port}", String(port()))}
                        </button>
                      )}
                    </Show>
                    <Show when={ownerConflict() && ownerOrphan()}>
                      <button
                        type="button"
                        class="pico-btn"
                        data-primary="true"
                        disabled={pending()}
                        onClick={() => void perform(reclaimCoreOwnerConflict)}
                      >
                        {t("core.reclaimOwner")}
                      </button>
                    </Show>
                    <Show when={ownerConflict() && !ownerOrphan()}>
                      <button
                        type="button"
                        class="pico-btn"
                        disabled={pending()}
                        onClick={() => void perform(clearCoreOwnerConflict)}
                      >
                        {t("core.clearOwner")}
                      </button>
                    </Show>
                  </div>
                </div>
              )}
            </Show>

            {/* Geo Data */}
            <Show when={managed()}>
              <div class="macos-settings-row flex-wrap gap-3">
                <div class="min-w-0 space-y-0.5">
                  <div class="text-body font-medium">{t("core.geoTitle")}</div>
                  <Show when={geo()}>
                    {(status) => (
                      <div class="space-y-0.5 text-control tabular-nums" style={muted}>
                        <div class="flex flex-wrap gap-x-2.5 gap-y-0.5">
                          <For each={status().files.filter((file) => file.present)}>
                            {(file) => <span>{file.name} · {formatBytes(file.bytes)}</span>}
                          </For>
                          <Show when={status().updatedAt}>
                            {(ts) => <span>· {new Date(ts() * 1000).toLocaleDateString()}</span>}
                          </Show>
                        </div>
                        <Show when={status().lastError}>
                          {(err) => (
                            <div style={{ color: "var(--status-danger)" }}>
                              {describeCoreError(err())}
                            </div>
                          )}
                        </Show>
                      </div>
                    )}
                  </Show>
                </div>
                <button
                  class="pico-btn"
                  disabled={pending() || !geo()?.canUpdate}
                  onClick={() => void runGeoUpdate()}
                >
                  {t("core.geoUpdate")}
                </button>
              </div>
            </Show>
          </div>
        </Show>
        <StartupDiagnostics />
      </div>

      <Show when={managed() || sysproxyStatus()?.hasPendingRecovery || sysproxyStatus()?.state === "externalModified"}>
        <SysProxySettings />
      </Show>
      <Show when={coreStatus()?.tun && coreStatus()?.service?.state !== "unsupported"}>
        <TunSettings />
      </Show>
    </section>
  );
}
