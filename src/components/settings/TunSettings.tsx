import { createSignal, onMount, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import { manageTun } from "../../ipc/commands";
import type { TunAction } from "../../ipc/types";
import { coreStatus, receiveCoreStatus, refreshCoreStatus } from "../../stores/appStore";

const muted = { color: "var(--label-secondary)" };
const errors: Record<string, I18nKey> = {
  installFailed: "tun.installFailed", invalidBundle: "tun.invalidBundle",
  conflict: "tun.conflict", network: "tun.network", owner: "tun.owner",
  cleanup: "tun.cleanup", denied: "tun.denied", core: "tun.core",
  listener: "tun.listener", fallback: "tun.fallback", unavailable: "tun.unavailable",
  incompatible: "tun.incompatible", stale: "core.stale", binary: "core.integrity",
  repair_settings: "core.repair",
};

export function TunSettings() {
  const tun = () => coreStatus()!.tun;
  const service = () => tun().service;
  const ready = () => coreStatus()?.source === "managed" && !!coreStatus()?.instance;
  const [pending, setPending] = createSignal(false);
  const [rejected, setRejected] = createSignal<string>();
  const [confirm, setConfirm] = createSignal<"install" | "enable" | "repair" | "uninstall">();
  const busy = () => pending() || coreStatus()?.busy;
  const error = () => {
    const code = rejected() ?? tun().error;
    return code && code !== service() ? t(errors[code] ?? "tun.failed") : "";
  };

  async function run(action: TunAction) {
    if (busy()) return;
    setConfirm(undefined);
    setRejected(undefined);
    setPending(true);
    try {
      receiveCoreStatus(await manageTun(action));
    } catch (error) {
      setRejected(String(error) || "unknown");
      await refreshCoreStatus().catch(() => {});
    } finally {
      setPending(false);
    }
  }
  onMount(() => {
    if (service() === "unchecked") void run("check");
  });

  return (
    <section class="space-y-2 text-control">
      <h2 class="px-1 text-section font-semibold flex items-center gap-2 flex-wrap">
        {t("tun.title")}
        <Show when={tun().simulated && service() !== "unsupported"}>
          <span class="px-1.5 py-0.5 rounded text-micro font-medium"
            style={{ background: "var(--accent-soft)", color: "var(--accent)" }}>
            {t("tun.sim")}
          </span>
        </Show>
      </h2>
      <div class="macos-settings-group">
        <Show when={service() !== "unsupported"}>
          <div class="macos-settings-row gap-4">
            <div class="space-y-1">
              <div class="text-body font-medium flex items-center gap-2" aria-live="polite">
                <span class="w-2 h-2 rounded-full" style={{ background: tun().active ? "var(--status-ok)" : "var(--label-tertiary)" }} />
                {t(tun().active ? "tun.on" : "tun.off")}
              </div>
              <p style={muted}>{t("tun.scope")}</p>
              <Show when={!ready()}><p style={muted}>{t("tun.core")}</p></Show>
            </div>
            <button type="button" role="switch" aria-label={t("tun.title")} aria-checked={tun().active}
              disabled={busy() || (!tun().active && (!ready() || service() !== "ready"))}
              class="macos-switch shrink-0 disabled:opacity-45 disabled:cursor-not-allowed"
              onClick={() => tun().active ? void run("disable") : setConfirm("enable")}>
              <span class="macos-switch-thumb" />
            </button>
          </div>
        </Show>
        <div class="macos-settings-row flex-wrap gap-3">
          <div class="flex-1 min-w-48 space-y-1">
            <div class="text-body font-medium">{t("tun.service")}</div>
            <div style={muted} aria-live="polite">{pending() ? t("core.working") : t(`tun.${service()}`)}</div>
          </div>
          <Show when={service() !== "unsupported"}>
            <div class="flex gap-2 flex-wrap">
              <button class="pico-btn" disabled={busy()} onClick={() => void run("check")}>{t("tun.check")}</button>
              <Show when={service() === "missing"}>
                <button class="pico-btn" data-primary="true" disabled={busy()} onClick={() => setConfirm("install")}>{t("tun.install")}</button>
              </Show>
              <Show when={["ready", "unavailable", "incompatible"].includes(service())}>
                <button class="pico-btn" disabled={busy()} onClick={() => setConfirm("repair")}>{t("tun.repair")}</button>
              </Show>
              <Show when={["ready", "invalidBundle", "unavailable", "incompatible"].includes(service())}>
                <button class="pico-btn" disabled={busy()} onClick={() => setConfirm("uninstall")}>{t("tun.uninstall")}</button>
              </Show>
            </div>
          </Show>
        </div>
        <Show when={confirm()}>
          {(action) => (
            <div class="macos-settings-row flex-wrap gap-3" role="group">
              <p class="min-w-48 flex-1" style={muted}>
                {t(action() === "install" ? "tun.permission" : action() === "enable" ? "tun.session" : action() === "repair" ? "tun.reauthorize" : "tun.remove")}
              </p>
              <div class="flex gap-2">
                <button class="pico-btn" onClick={() => setConfirm(undefined)}>{t("sysproxy.cancel")}</button>
                <button class="pico-btn" data-primary="true" disabled={busy()} onClick={() => void run(action())}>
                  {t(`tun.${action()}`)}
                </button>
              </div>
            </div>
          )}
        </Show>
        <Show when={error()}>
          <div role="alert" class="macos-settings-row" style={{ color: "var(--status-danger)" }}>{error()}</div>
        </Show>
      </div>
    </section>
  );
}
