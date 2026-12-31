import { createEffect, createSignal, Show } from "solid-js";
import { FolderIcon, RefreshIcon } from "../common/Icons";
import { t, type I18nKey } from "../../i18n";
import {
  activateProfile,
  clearCoreOwnerConflict,
  getSettings,
  importCoreProfile,
  leaveManagedCore,
  reclaimCoreOwnerConflict,
  restartCore,
} from "../../ipc/commands";
import type { CoreStatus } from "../../ipc/types";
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
import { describeSysProxyError, SysProxySettings } from "./SysProxySettings";

export function describeCoreError(code: string) {
  const [id, line] = code.split("@");
  const keys: Record<string, I18nKey> = {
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
    rollback_failed: "core.rollback", storage: "core.storage", stale: "core.stale",
    unverified: "core.unverified", rules_mismatch: "core.checkFailed", index_invalid: "core.storage", preflight: "core.checkFailed", preflight_timeout: "core.checkFailed",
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

export function CoreSettings() {
  const [url, setUrl] = createSignal("");
  const [portInput, setPortInput] = createSignal("");
  const [lastDraftId, setLastDraftId] = createSignal<string | null>(null);
  const [working, setWorking] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  const pending = () => working() || coreStatus()?.busy;
  const draft = () => coreStatus()?.draft;
  const managed = () => coreStatus()?.source === "managed";
  const error = () => failure() || coreStatus()?.error;
  const candidatePort = () => coreStatus()?.candidatePort ?? null;
  const ownerConflict = () => !!coreStatus()?.ownerConflict;
  const ownerOrphan = () => !!coreStatus()?.ownerOrphan;
  const button = "shrink-0 inline-flex items-center gap-1.5 cursor-pointer rounded-lg px-3 py-1.5 font-medium disabled:opacity-45 disabled:cursor-default";
  const secondary = { background: "var(--surface-control)", color: "var(--label-primary)" };
  const primary = { background: "var(--accent-soft)", color: "var(--accent)" };
  const muted = { color: "var(--label-secondary)" };
  createEffect(() => {
    const activePort = coreStatus()?.port;
    if (activePort) setPortInput(String(activePort));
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
      void perform(() => activateProfile(d.id, port));
    } else if (coreStatus()?.active) {
      void perform(() => restartCore(port));
    } else if (d && !d.issue) {
      void perform(() => activateProfile(d.id, port));
    }
  }
  function parsedPort() {
    const n = Number(portInput().trim());
    return Number.isInteger(n) && n >= 1024 && n <= 65535 ? n : null;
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
    <section class="space-y-2 text-xs">
      <div class="px-1 flex items-center justify-between text-[11px] font-semibold tracking-wider" style={{color:"var(--label-tertiary)"}}>
        <span>{t("core.title")}<Show when={coreStatus()?.version}>{v => ` · ${v()}`}</Show></span>
        <Show when={pending()}><span class="inline-flex items-center gap-1"><RefreshIcon class="w-3 h-3 animate-spin" />{t("core.working")}</span></Show>
      </div>
      <Show when={coreStatus()?.source !== "repair"} fallback={
        <div class="macos-settings-group p-4 leading-5" style={{color:"var(--status-danger)"}}>{t("core.repair")}</div>
      }>
        <div class="macos-settings-group">
          <div class="macos-settings-row">
            <div class="min-w-0 space-y-1">
              <div class="text-[13px] font-medium tabular-nums">
                {coreStatus()?.port ? t("core.active") : managed() ? t("core.inactive") : coreStatus()?.source === "external" ? t("core.external") : t("core.inactive")}
                <Show when={coreStatus()?.port && !privacyMode()}>
                  <code class="ml-2 select-text" style={{color:"var(--accent)"}}>127.0.0.1:{coreStatus()?.port}</code>
                </Show>
              </div>
              <div class="leading-4" style={muted}>{t("core.scope")}</div>
              <Show when={coreStatus()?.port}>
                <div class="leading-4" style={muted}>{coreStatus()?.localVerified ? t("core.verified") : t("core.limited")}</div>
              </Show>
              <Show when={coreStatus()?.statisticsOffline}><div style={{color:"var(--status-danger)"}}>{t("core.offline")}</div></Show>
            </div>
            <Show when={coreStatus()?.active}>
              <button class={button} style={secondary} disabled={pending()} onClick={() => {
                setLastDraftId(null);
                void perform(() => restartCore());
              }}>
                {managed() ? t("core.restart") : t("core.resume")}
              </button>
            </Show>
          </div>
          <Show when={coreStatus()?.active}>
            <div class="macos-settings-row flex-wrap">
              <div class="min-w-0 space-y-0.5">
                <div class="font-medium">{t("core.portLabel")}</div>
                <div style={muted}>
                  {sysproxyStatus()?.hasPendingRecovery
                    ? t("sysproxy.err.pendingRecovery")
                    : sysproxyStatus()?.state === "active"
                      ? t("core.portMigrateHint")
                      : t("core.portHint")}
                </div>
              </div>
              <form class="flex items-center gap-2" onSubmit={e => {
                e.preventDefault();
                const next = parsedPort();
                if (!next || pending() || next === coreStatus()?.port || sysproxyStatus()?.hasPendingRecovery) return;
                setLastDraftId(null);
                void perform(() => restartCore(next));
              }}>
                <input
                  type="text"
                  inputMode="numeric"
                  aria-label={t("core.portLabel")}
                  placeholder="1024–65535"
                  value={portInput()}
                  class="macos-input w-28 px-2.5 py-1.5 font-mono tabular-nums"
                  onInput={e => setPortInput(e.currentTarget.value)}
                />
                <button
                  class={button}
                  style={secondary}
                  disabled={pending() || !parsedPort() || parsedPort() === coreStatus()?.port || !!sysproxyStatus()?.hasPendingRecovery}
                >
                  {t("core.applyPort")}
                </button>
              </form>
            </div>
            <div class="macos-settings-row flex-wrap gap-3">
              <div class="min-w-0 space-y-0.5">
                <div class="font-medium">{t("core.processPref")}</div>
                <div style={muted}>
                  {t("core.processPrefDesc")}
                  <Show
                    when={
                      (appSettings().coreFindProcessMode ?? "always") === "profile" &&
                      coreStatus()?.active &&
                      coreStatus()!.active!.processMode !== "always"
                    }
                  >
                    <span class="ml-1.5" style={{ color: "var(--status-warn)" }}>
                      ({coreStatus()!.active!.processMode} · {t("core.processWarn")})
                    </span>
                  </Show>
                </div>
              </div>
              <div class="macos-segmented shrink-0">
                <button
                  type="button"
                  disabled={pending()}
                  data-active={(appSettings().coreFindProcessMode ?? "always") === "always"}
                  onClick={() => void setProcessModePref("always")}
                  class="macos-segmented-btn !px-2.5"
                >
                  {t("core.processAlways")}
                </button>
                <button
                  type="button"
                  disabled={pending()}
                  data-active={appSettings().coreFindProcessMode === "profile"}
                  onClick={() => void setProcessModePref("profile")}
                  class="macos-segmented-btn !px-2.5"
                >
                  {t("core.processFollowProfile")}
                </button>
              </div>
            </div>
          </Show>
          <div class="macos-settings-row flex-wrap">
            <button class={button} style={secondary} disabled={!coreStatus() || pending()} onClick={() => void perform(() => importCoreProfile())}>
              <FolderIcon class="w-3.5 h-3.5" />{t("core.file")}
            </button>
            <form class="flex items-center gap-2 flex-1 min-w-60" onSubmit={e => {
              e.preventDefault();
              const link = url().trim();
              if (!link || !coreStatus() || pending()) return;
              setUrl("");
              void perform(() => importCoreProfile(link));
            }}>
              <input type={privacyMode() ? "password" : "url"} aria-label={t("core.url")} placeholder={t("core.url")} value={url()} autocomplete="off" spellcheck={false}
                class="macos-input flex-1 min-w-0 px-2.5 py-1.5" onInput={e => setUrl(e.currentTarget.value)} />
              <button class={button} style={primary} disabled={!coreStatus() || !url().trim() || pending()}>{t("core.directDownload")}</button>
            </form>
          </div>
          <Show when={draft()}>
            {d => <div class="macos-settings-row">
              <div class="min-w-0 space-y-1.5 leading-4">
                <div class="font-medium tabular-nums">{t("core.draft")} · {d().source === "local" ? "YAML" : "URL"} · {d().nodes} {t("proxies.nodesCount")} · {d().groups} {t("proxies.groupsCount")} · {d().rules} {t("core.rules")} · {d().providers} Provider</div>
                <div style={muted}>
                  {t("core.process")} · {d().processMode}
                  <Show when={d().processMode !== "always"}>
                    <span class="ml-1.5" style={{color:"var(--status-warn)"}}>({t("core.processWarn")})</span>
                  </Show>
                </div>
                <Show when={d().overrides.length}><div class="break-words" style={muted}>{t("core.overrides")} · {d().overrides.join(", ")}</div></Show>
                <Show when={d().issue} fallback={<div style={muted}>{t("core.confirm")}</div>}>
                  {reason => <div style={{color:"var(--status-danger)"}}>{describeCoreError(reason())}</div>}
                </Show>
              </div>
              <button class={button} style={primary} disabled={pending() || !!d().issue} onClick={() => {
                setLastDraftId(d().id);
                void perform(() => activateProfile(d().id));
              }}>{t("core.activate")}</button>
            </div>}
          </Show>
          <Show when={error()}>
            {e => <div class="px-4 py-2.5 flex items-center justify-between gap-3 flex-wrap leading-5" role="alert" style={{color:"var(--status-danger)"}}>
              <span class="min-w-0 flex-1">{e() === "owner" && ownerOrphan() ? t("core.ownerOrphan") : describeCoreError(e())}</span>
              <div class="flex items-center gap-2">
                <Show when={candidatePort()}>
                  {port => <button type="button" class={button} style={primary} disabled={pending()} onClick={() => applyCandidatePort(port())}>
                    {t("core.usePort").replace("{port}", String(port()))}
                  </button>}
                </Show>
                <Show when={ownerConflict() && ownerOrphan()}>
                  <button type="button" class={button} style={primary} disabled={pending()} onClick={() => void perform(reclaimCoreOwnerConflict)}>
                    {t("core.reclaimOwner")}
                  </button>
                </Show>
                <Show when={ownerConflict() && !ownerOrphan()}>
                  <button type="button" class={button} style={secondary} disabled={pending()} onClick={() => void perform(clearCoreOwnerConflict)}>
                    {t("core.clearOwner")}
                  </button>
                </Show>
              </div>
            </div>}
          </Show>
          <Show when={managed()}>
            <div class="macos-settings-row flex-wrap">
              <span style={muted}>{t("core.leaveHint")}</span>
              <div class="flex gap-2">
                <Show when={coreStatus()?.canReturn}><button disabled={pending()} class={button} style={secondary} onClick={() => void perform(() => leaveManagedCore(true))}>{t("core.return")}</button></Show>
                <button disabled={pending()} class={button} style={secondary} onClick={() => void perform(() => leaveManagedCore(false))}>{t("core.stop")}</button>
              </div>
            </div>
          </Show>
        </div>
        <Show when={coreStatus()?.diagnostics.length}>
          <details class="px-1 text-[11px]" style={muted}>
            <summary class="cursor-pointer">{t("core.logs")}</summary>
            <pre class="mt-2 tabular-nums select-text">{coreStatus()?.diagnostics.join("\n")}</pre>
          </details>
        </Show>
      </Show>
      <Show when={managed() || sysproxyStatus()?.hasPendingRecovery || sysproxyStatus()?.state === "externalModified"}>
        <div class="pt-3">
          <SysProxySettings />
        </div>
      </Show>
    </section>
  );
}
