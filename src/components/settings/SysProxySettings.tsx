import { createEffect, createSignal, For, Show } from "solid-js";
import { RefreshIcon } from "../common/Icons";
import { t, type I18nKey } from "../../i18n";
import {
  cancelSystemProxyPacConfirmation,
  getSettings,
  resetSysproxyBypass,
  restoreSystemProxy,
  setSystemProxy,
} from "../../ipc/commands";
import type { SysProxyStatus } from "../../ipc/types";
import {
  receiveSysProxyStatus,
  refreshSysProxyStatus,
  setAppSettings,
  sysproxyStatus,
  updateAppSettingsPatch,
} from "../../stores/appStore";
import { privacyMode } from "../../stores/privacyStore";

const GUARD_INTERVAL_PRESETS = [15, 30, 60, 120] as const;

export function describeSysProxyError(code: string): string {
  const map: Record<string, I18nKey> = {
    core_not_ready: "sysproxy.err.coreNotReady",
    no_network_service: "sysproxy.err.noService",
    service_missing: "sysproxy.err.noService",
    sysproxy_permission_denied: "sysproxy.err.permission",
    sysproxy_write_failed: "sysproxy.err.writeFailed",
    sysproxy_write_timeout: "sysproxy.err.writeFailed",
    sysproxy_readback_mismatch: "sysproxy.err.writeFailed",
    sysproxy_read_failed: "sysproxy.err.writeFailed",
    sysproxy_restore_failed: "sysproxy.err.restoreFailed",
    sysproxy_migrate_failed: "sysproxy.err.migrateFailed",
    invalid_bypass: "sysproxy.err.invalidBypass",
    sysproxy_pending_recovery: "sysproxy.err.pendingRecovery",
    sysproxy_journal_corrupt: "sysproxy.err.journalCorrupt",
    concurrent_modification: "sysproxy.err.concurrent",
    stale_confirmation: "sysproxy.err.staleConfirmation",
    unsupported_platform: "sysproxy.status.unsupported",
  };
  return map[code] ? t(map[code]) : t("core.failed");
}

function describeField(name: string): string {
  const map: Record<string, I18nKey> = {
    http: "sysproxy.field.http",
    https: "sysproxy.field.https",
    socks: "sysproxy.field.socks",
    pac: "sysproxy.field.pac",
    auto_discovery: "sysproxy.field.auto_discovery",
    bypass: "sysproxy.field.bypass",
    network_service: "sysproxy.field.network_service",
    service_removed: "sysproxy.field.service_removed",
    service_disabled: "sysproxy.field.service_disabled",
  };
  return map[name] ? t(map[name]) : name;
}

function describeNotice(code: string): string | null {
  const map: Record<string, I18nKey> = {
    startup_recovered: "sysproxy.notice.startup_recovered",
    core_exited_restored: "sysproxy.notice.core_exited_restored",
    rollback_failed_restored: "sysproxy.notice.rollback_failed_restored",
    port_migrated: "sysproxy.notice.port_migrated",
    owner_orphan_proxy_preserved: "sysproxy.notice.owner_orphan_proxy_preserved",
    restored: "sysproxy.notice.restored",
    guard_paused_after_wake: "sysproxy.notice.guard_paused_after_wake",
    guard_paused_network_change: "sysproxy.notice.guard_paused_network_change",
    guard_paused_conflict: "sysproxy.notice.guard_paused_conflict",
    auto_enable_skipped_unverified: "sysproxy.notice.auto_enable_skipped_unverified",
  };
  return map[code] ? t(map[code]) : null;
}

export function SysProxySettings() {
  const [working, setWorking] = createSignal(false);
  const [localError, setLocalError] = createSignal("");
  const [bypassText, setBypassText] = createSignal("");
  const [bypassDirty, setBypassDirty] = createSignal(false);
  const [bypassToast, setBypassToast] = createSignal(false);
  const [intervalInput, setIntervalInput] = createSignal("30");

  const sp = () => sysproxyStatus();
  const pending = () => working() || sp()?.state === "busy";
  const conflict = () => sp()?.conflict ?? null;

  createEffect(() => {
    const cur = sp();
    if (!cur) return;
    if (!bypassDirty()) {
      setBypassText(cur.bypass.join("\n"));
    }
    setIntervalInput(String(cur.guardIntervalSec));
  });

  const button =
    "shrink-0 inline-flex items-center gap-1.5 cursor-pointer rounded-lg px-3 py-1.5 font-medium disabled:opacity-45 disabled:cursor-default";
  const secondary = { background: "var(--surface-control)", color: "var(--label-primary)" };
  const primary = { background: "var(--accent-soft)", color: "var(--accent)" };
  const muted = { color: "var(--label-secondary)" };

  async function runAction(task: () => Promise<SysProxyStatus>): Promise<boolean> {
    if (pending()) return false;
    setWorking(true);
    setLocalError("");
    try {
      const next = await task();
      receiveSysProxyStatus(next);
      setAppSettings(await getSettings());
      return true;
    } catch (e) {
      const code = String(e);
      if (
        !["pac_conflict", "authenticated_proxy", "unreadable_pac", "ambiguous_recovery"].includes(
          code
        )
      ) {
        setLocalError(code);
      }
      await refreshSysProxyStatus().catch(() => {});
      await getSettings().then(setAppSettings).catch(() => {});
      return false;
    } finally {
      setWorking(false);
    }
  }

  async function patchPref(patch: {
    sysproxyGuard?: boolean;
    sysproxyGuardIntervalSec?: number;
    sysproxyAutoEnable?: boolean;
    sysproxyBypass?: string[];
  }): Promise<boolean> {
    if (pending()) return false;
    setWorking(true);
    setLocalError("");
    try {
      await updateAppSettingsPatch(patch);
      await refreshSysProxyStatus().catch(() => {});
      return true;
    } catch (e) {
      setLocalError(String(e));
      await refreshSysProxyStatus().catch(() => {});
      return false;
    } finally {
      setWorking(false);
    }
  }

  async function handleSaveBypass() {
    const parsed = bypassText()
      .split(/[\n,]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    const ok = await patchPref({ sysproxyBypass: parsed });
    if (ok) {
      setBypassDirty(false);
      setBypassToast(true);
      window.setTimeout(() => setBypassToast(false), 2000);
    }
  }

  async function handleResetBypass() {
    const ok = await runAction(() => resetSysproxyBypass());
    if (ok) {
      setBypassDirty(false);
      setBypassToast(true);
      window.setTimeout(() => setBypassToast(false), 2000);
    }
  }

  const parsedInterval = () => {
    const n = Number(intervalInput().trim());
    return Number.isInteger(n) && n >= 10 && n <= 300 ? n : null;
  };

  const stateTitle = () => {
    const st = sp()?.state;
    if (st === "active") return t("sysproxy.status.active");
    if (st === "busy") return t("sysproxy.status.busy");
    if (st === "externalModified") return t("sysproxy.status.externalModified");
    if (st === "needsRepair") return t("sysproxy.status.needsRepair");
    if (st === "unsupported") return t("sysproxy.status.unsupported");
    return t("sysproxy.status.off");
  };

  const pacConflictDetails = () => {
    const c = conflict();
    if (!c) return "";
    const parts: string[] = [];
    if (c.hasPac) parts.push(t("sysproxy.field.pac"));
    if (c.hasAutoDiscovery) parts.push(t("sysproxy.field.auto_discovery"));
    return parts.join(" / ");
  };

  const activeError = () => {
    const code = localError() || sp()?.error || "";
    if (!code) return "";
    // Errors already rendered in the dedicated conflict card do not need a duplicate alert row.
    if (
      conflict() &&
      [
        "pac_conflict",
        "authenticated_proxy",
        "unreadable_pac",
        "sysproxy_restore_failed",
        "ambiguous_recovery",
      ].includes(code)
    ) {
      return "";
    }
    return code;
  };

  return (
    <section class="space-y-2 text-xs">
      <div
        class="px-1 flex items-center justify-between text-[11px] font-semibold tracking-wider"
        style={{ color: "var(--label-tertiary)" }}
      >
        <span class="inline-flex items-center gap-2">
          <span>{t("sysproxy.title")}</span>
          <Show when={sp()?.simulated}>
            <span
              class="px-1.5 py-0.5 rounded text-[10px] font-medium normal-case tracking-normal"
              style={{ background: "var(--accent-soft)", color: "var(--accent)" }}
            >
              {t("sysproxy.simulated")}
            </span>
          </Show>
        </span>
        <Show when={pending()}>
          <span class="inline-flex items-center gap-1">
            <RefreshIcon class="w-3 h-3 animate-spin" />
            {t("core.working")}
          </span>
        </Show>
      </div>

      <div class="macos-settings-group">
        {/* Main Takeover Row */}
        <div class="macos-settings-row">
          <div class="min-w-0 space-y-1">
            <div class="text-[13px] font-medium flex items-center gap-2 flex-wrap tabular-nums">
              <span
                class="w-2 h-2 rounded-full shrink-0"
                style={{
                  background:
                    sp()?.state === "active"
                      ? "var(--status-ok)"
                      : sp()?.state === "externalModified"
                        ? "var(--status-warn)"
                        : sp()?.state === "needsRepair"
                          ? "var(--status-danger)"
                          : "var(--label-tertiary)",
                }}
              />
              <span>{stateTitle()}</span>
              <Show when={sp()?.state === "active" && sp()?.activePort && !privacyMode()}>
                <code class="text-xs select-text" style={{ color: "var(--accent)" }}>
                  127.0.0.1:{sp()?.activePort}
                </code>
              </Show>
              <Show when={sp()?.serviceName && !privacyMode()}>
                <span class="text-[11px] font-normal" style={muted}>
                  · {sp()?.serviceName}
                </span>
              </Show>
            </div>
            <div class="leading-4" style={muted}>
              {sp()?.supported ? t("sysproxy.desc") : t("sysproxy.unsupportedDesc")}
            </div>
            <Show when={sp()?.supported}>
              <div class="flex items-center gap-1.5 flex-wrap pt-0.5 text-[10.5px]">
                <span style={muted}>{t("sysproxy.osReadback")}:</span>
                <For
                  each={[
                    { label: "HTTP", on: !!sp()?.osHttpEnabled },
                    { label: "HTTPS", on: !!sp()?.osHttpsEnabled },
                    { label: "SOCKS", on: !!sp()?.osSocksEnabled },
                    { label: "PAC", on: !!sp()?.osPacEnabled },
                    { label: "Auto", on: !!sp()?.osAutoDiscovery },
                  ]}
                >
                  {(item) => (
                    <span
                      class="px-1.5 py-0.2 rounded font-medium"
                      style={{
                        background: item.on
                          ? "var(--status-ok-soft)"
                          : "var(--surface-control)",
                        color: item.on ? "var(--status-ok)" : "var(--label-tertiary)",
                      }}
                    >
                      {item.label}
                    </span>
                  )}
                </For>
              </div>
            </Show>
          </div>

          <Show when={sp()?.supported}>
            <button
              type="button"
              role="switch"
              aria-label={t("sysproxy.label")}
              aria-checked={sp()?.state === "active" && !!sp()?.osMatchesPico}
              disabled={
                pending() ||
                sp()?.state === "needsRepair" ||
                (sp()?.state === "off" && !sp()?.canEnable)
              }
              onClick={() => {
                const currentlyActive = sp()?.state === "active";
                void runAction(() => setSystemProxy(!currentlyActive, null));
              }}
              class="macos-switch shrink-0 disabled:opacity-45 disabled:cursor-not-allowed"
            >
              <span class="macos-switch-thumb" />
            </button>
          </Show>
        </div>

        {/* Conflict & Recovery Action Card */}
        <Show when={conflict()}>
          {(c) => (
            <div
              class="px-4 py-3 border-t space-y-2 leading-5"
              style={{
                "border-color": "var(--separator)",
                background:
                  c().kind === "restore_failed" ||
                  c().kind === "ambiguous_recovery" ||
                  c().kind === "authenticated_proxy" ||
                  c().kind === "unreadable_pac"
                    ? "var(--status-danger-soft)"
                    : "var(--status-warn-soft)",
              }}
            >
              <Show when={c().kind === "pac_conflict"}>
                <div class="font-medium" style={{ color: "var(--status-warn)" }}>
                  {t("sysproxy.confirmPacTitle")}
                </div>
                <div style={{ color: "var(--label-primary)" }}>
                  {t("sysproxy.confirmPacDesc")
                    .replace("{service}", privacyMode() ? "***" : c().serviceName)
                    .replace("{details}", pacConflictDetails())}
                </div>
                <div class="flex items-center gap-2 pt-0.5 flex-wrap">
                  <button
                    type="button"
                    class={button}
                    style={primary}
                    disabled={pending()}
                    onClick={() => void runAction(() => setSystemProxy(true, c().confirmToken ?? null))}
                  >
                    {t("sysproxy.confirmTakeover")}
                  </button>
                  <button
                    type="button"
                    class={button}
                    style={secondary}
                    disabled={pending()}
                    onClick={() => void runAction(() => cancelSystemProxyPacConfirmation())}
                  >
                    {t("sysproxy.cancel")}
                  </button>
                </div>
              </Show>

              <Show when={c().kind === "authenticated_proxy"}>
                <div style={{ color: "var(--status-danger)" }}>
                  {t("sysproxy.authBlocked").replace(
                    "{service}",
                    privacyMode() ? "***" : c().serviceName
                  )}
                </div>
              </Show>

              <Show when={c().kind === "unreadable_pac"}>
                <div style={{ color: "var(--status-danger)" }}>
                  {t("sysproxy.unreadablePac").replace(
                    "{service}",
                    privacyMode() ? "***" : c().serviceName
                  )}
                </div>
              </Show>

              <Show when={c().kind === "external_modified"}>
                <div class="font-medium" style={{ color: "var(--status-warn)" }}>
                  {t("sysproxy.externalTitle")}
                </div>
                <div style={{ color: "var(--label-primary)" }}>
                  {t("sysproxy.externalDesc")
                    .replace("{service}", privacyMode() ? "***" : c().serviceName)
                    .replace("{fields}", c().changedFields.map(describeField).join(", "))}
                </div>
                <div class="flex items-center gap-2 pt-0.5 flex-wrap">
                  <button
                    type="button"
                    class={button}
                    style={secondary}
                    disabled={pending()}
                    onClick={() => void runAction(() => setSystemProxy(false, null))}
                  >
                    {t("sysproxy.keepExternal")}
                  </button>
                  <button
                    type="button"
                    class={button}
                    style={primary}
                    disabled={pending() || !sp()?.canEnable}
                    onClick={() => void runAction(() => setSystemProxy(true, null))}
                  >
                    {t("sysproxy.retakeover")}
                  </button>
                </div>
              </Show>

              <Show when={c().kind === "network_changed"}>
                <div class="font-medium" style={{ color: "var(--status-warn)" }}>
                  {t("sysproxy.networkChangedTitle")}
                </div>
                <div style={{ color: "var(--label-primary)" }}>
                  {t("sysproxy.networkChangedDesc")
                    .replace("{service}", privacyMode() ? "***" : c().serviceName)
                    .replace(
                      "{next}",
                      privacyMode() ? "***" : (c().newServiceName ?? t("sysproxy.field.service_removed"))
                    )}
                </div>
                <div class="flex items-center gap-2 pt-0.5 flex-wrap">
                  <button
                    type="button"
                    class={button}
                    style={secondary}
                    disabled={pending()}
                    onClick={() => void runAction(() => setSystemProxy(false, null))}
                  >
                    {t("sysproxy.keepExternal")}
                  </button>
                  <button
                    type="button"
                    class={button}
                    style={primary}
                    disabled={pending() || !sp()?.canEnable}
                    onClick={() => void runAction(() => setSystemProxy(true, null))}
                  >
                    {t("sysproxy.retakeover")}
                  </button>
                </div>
              </Show>

              <Show when={c().kind === "restore_failed"}>
                <div class="font-medium" style={{ color: "var(--status-danger)" }}>
                  {t("sysproxy.restoreFailedTitle")}
                </div>
                <div style={{ color: "var(--label-primary)" }}>
                  {t("sysproxy.restoreFailedDesc").replace(
                    "{steps}",
                    c().failedSteps.map(describeField).join(", ")
                  )}
                </div>
                <div class="flex items-center gap-2 pt-0.5">
                  <button
                    type="button"
                    class={button}
                    style={primary}
                    disabled={pending()}
                    onClick={() => void runAction(() => restoreSystemProxy())}
                  >
                    {t("sysproxy.retryRestore")}
                  </button>
                </div>
              </Show>

              <Show when={c().kind === "ambiguous_recovery"}>
                <div class="font-medium" style={{ color: "var(--status-danger)" }}>
                  {t("sysproxy.ambiguousTitle")}
                </div>
                <div style={{ color: "var(--label-primary)" }}>
                  {t("sysproxy.ambiguousDesc").replace(
                    "{steps}",
                    c().failedSteps.map(describeField).join(", ")
                  )}
                </div>
                <div class="flex items-center gap-2 pt-0.5 flex-wrap">
                  <button
                    type="button"
                    class={button}
                    style={secondary}
                    disabled={pending()}
                    onClick={() => void runAction(() => restoreSystemProxy(false))}
                  >
                    {t("sysproxy.keepCurrentOs")}
                  </button>
                  <button
                    type="button"
                    class={button}
                    style={primary}
                    disabled={pending()}
                    onClick={() => void runAction(() => restoreSystemProxy(true))}
                  >
                    {t("sysproxy.forceRestoreOriginal")}
                  </button>
                </div>
              </Show>
            </div>
          )}
        </Show>

        {/* Notice Row */}
        <Show when={sp()?.lastNotice && describeNotice(sp()!.lastNotice!)}>
          {(msg) => (
            <div
              class="px-4 py-2 border-t leading-4"
              style={{
                "border-color": "var(--separator)",
                background: "var(--surface-subtle)",
                color: "var(--label-secondary)",
              }}
            >
              {msg()}
            </div>
          )}
        </Show>

        {/* Generic Error Row */}
        <Show when={activeError()}>
          {(code) => (
            <div
              role="alert"
              class="px-4 py-2 border-t leading-4"
              style={{
                "border-color": "var(--separator)",
                color: "var(--status-danger)",
              }}
            >
              {describeSysProxyError(code())}
            </div>
          )}
        </Show>

        <Show when={sp()?.supported}>
          {/* Proxy Guard Row */}
          <div class="macos-settings-row flex-wrap gap-3">
            <div class="min-w-0 flex-1 space-y-0.5">
              <div class="font-medium flex items-center gap-2">
                <span>{t("sysproxy.guard")}</span>
                <Show when={sp()?.guardPaused}>
                  <span
                    class="px-1.5 py-0.2 rounded text-[10px] font-medium"
                    style={{
                      background: "var(--status-warn-soft)",
                      color: "var(--status-warn)",
                    }}
                  >
                    {t("sysproxy.guardPaused")}
                  </span>
                </Show>
              </div>
              <div class="leading-4" style={muted}>
                {t("sysproxy.guardDesc")}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-label={t("sysproxy.guard")}
              aria-checked={!!sp()?.guardEnabled}
              disabled={pending()}
              onClick={() => void patchPref({ sysproxyGuard: !sp()?.guardEnabled })}
              class="macos-switch shrink-0 disabled:opacity-45"
            >
              <span class="macos-switch-thumb" />
            </button>
          </div>

          {/* Guard Interval Row (shown when Guard is enabled) */}
          <Show when={sp()?.guardEnabled}>
            <div class="macos-settings-row flex-wrap gap-3">
              <div class="min-w-0">
                <div class="font-medium">{t("sysproxy.guardInterval")}</div>
              </div>
              <div class="flex items-center gap-2 flex-wrap tabular-nums">
                <div class="macos-segmented">
                  <For each={GUARD_INTERVAL_PRESETS}>
                    {(sec) => (
                      <button
                        type="button"
                        data-active={sp()?.guardIntervalSec === sec}
                        disabled={pending()}
                        onClick={() => void patchPref({ sysproxyGuardIntervalSec: sec })}
                        class="macos-segmented-btn !px-2.5"
                      >
                        {sec}s
                      </button>
                    )}
                  </For>
                </div>
                <form
                  class="flex items-center gap-1.5"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const v = parsedInterval();
                    if (v !== null && v !== sp()?.guardIntervalSec) {
                      void patchPref({ sysproxyGuardIntervalSec: v });
                    }
                  }}
                >
                  <input
                    type="text"
                    inputMode="numeric"
                    aria-label={t("sysproxy.guardInterval")}
                    value={intervalInput()}
                    onInput={(e) => setIntervalInput(e.currentTarget.value)}
                    class="macos-input w-16 px-2 py-1 font-mono text-center tabular-nums"
                  />
                  <button
                    type="submit"
                    class={button}
                    style={secondary}
                    disabled={
                      pending() ||
                      parsedInterval() === null ||
                      parsedInterval() === sp()?.guardIntervalSec
                    }
                  >
                    {t("settings.save")}
                  </button>
                </form>
              </div>
            </div>
          </Show>

          {/* Auto-Enable on Launch Row */}
          <div class="macos-settings-row">
            <div class="min-w-0 space-y-0.5">
              <div class="font-medium">{t("sysproxy.autoEnable")}</div>
              <div class="leading-4" style={muted}>
                {t("sysproxy.autoEnableDesc")}
              </div>
            </div>
            <button
              type="button"
              role="switch"
              aria-label={t("sysproxy.autoEnable")}
              aria-checked={!!sp()?.autoEnableOnStart}
              disabled={pending()}
              onClick={() => void patchPref({ sysproxyAutoEnable: !sp()?.autoEnableOnStart })}
              class="macos-switch shrink-0 disabled:opacity-45"
            >
              <span class="macos-switch-thumb" />
            </button>
          </div>

          {/* Bypass Domains Row */}
          <div class="macos-settings-row !items-start flex-col gap-2">
            <div class="w-full flex items-center justify-between gap-2 flex-wrap">
              <div class="min-w-0 space-y-0.5">
                <div class="font-medium">{t("sysproxy.bypass")}</div>
                <div class="leading-4" style={muted}>
                  {t("sysproxy.bypassDesc")}
                </div>
              </div>
              <div class="flex items-center gap-2">
                <Show when={bypassToast()}>
                  <span class="text-[11px] font-medium" style={{ color: "var(--status-ok)" }}>
                    {t("sysproxy.bypassSaved")}
                  </span>
                </Show>
                <button
                  type="button"
                  class={button}
                  style={secondary}
                  disabled={pending()}
                  onClick={() => void handleResetBypass()}
                >
                  {t("sysproxy.resetBypass")}
                </button>
                <button
                  type="button"
                  class={button}
                  style={primary}
                  disabled={pending() || !bypassDirty()}
                  onClick={() => void handleSaveBypass()}
                >
                  {t("sysproxy.saveBypass")}
                </button>
              </div>
            </div>
            <textarea
              rows={3}
              aria-label={t("sysproxy.bypass")}
              value={bypassText()}
              spellcheck={false}
              onInput={(e) => {
                setBypassText(e.currentTarget.value);
                setBypassDirty(true);
              }}
              class="macos-input w-full px-2.5 py-1.5 font-mono text-[11px] leading-4 resize-y"
            />
          </div>
        </Show>
      </div>
    </section>
  );
}
