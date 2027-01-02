import { createEffect, createSignal, onMount, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import { getCoreStatus, manageCoreService, restartCore } from "../../ipc/commands";
import type { CoreStatus, ServiceAction } from "../../ipc/types";
import { coreStatus, receiveCoreStatus, refreshCoreStatus, refreshSysProxyStatus } from "../../stores/appStore";
import { Sheet } from "../common/ActionMenu";
import "../../styles/profileControls.css";

type Change = Exclude<ServiceAction, "check">;
const [prompt, setPrompt] = createSignal<{ action: Change; resolve: (ok: boolean) => void }>();
const [failure, setFailure] = createSignal("");
const [working, setWorking] = createSignal(false);
const muted = { color: "var(--label-secondary)" };
const messages: Record<string, I18nKey> = {
  denied: "tun.denied", installFailed: "tun.installFailed", invalidBundle: "tun.invalidBundle",
  unavailable: "tun.unavailable", incompatible: "tun.incompatible", stale: "core.stale",
  sysproxy_restore_failed: "tun.restoreFailed", cleanup: "tun.cleanup",
};

function confirm(action: Change) {
  if (prompt()) return Promise.resolve(false);
  return new Promise<boolean>((resolve) => setPrompt({ action, resolve }));
}

async function change(action: ServiceAction) {
  setFailure("");
  if (action !== "check" && !(await confirm(action))) throw "denied";
  setWorking(true);
  try {
    const status = await manageCoreService(action);
    receiveCoreStatus(status);
    if (status.service.error) throw status.service.error;
    return status;
  } catch (error) {
    setFailure(String(error));
    await refreshCoreStatus().catch(() => {});
    throw error;
  } finally {
    setWorking(false);
    if (action !== "check") void refreshSysProxyStatus().catch(() => {});
  }
}

// Check before consuming a versioned preview token. Cancellation leaves the
// source, profile and active external connection unchanged.
export async function withCoreService(start: () => Promise<CoreStatus>) {
  let status = await getCoreStatus();
  receiveCoreStatus(status);
  if (!status.instance && status.service.state !== "unsupported") {
    status = await change("check");
    if (status.service.state === "missing") status = await change("install");
    else if (["incompatible", "unavailable"].includes(status.service.state)) status = await change("repair");
    if (status.service.state !== "ready") throw `service_${status.service.state}`;
  }
  return start();
}

async function run(action: ServiceAction) {
  if (working() || coreStatus()?.busy) return;
  try {
    const status = await change(action);
    if ((action === "repair" || action === "install") && status.service.state === "ready" &&
        status.source === "managed" && status.active && !status.instance) {
      receiveCoreStatus(await restartCore());
    }
  } catch {
    await refreshCoreStatus().catch(() => {});
  }
}

export function CoreServicePrompt() {
  let shown = false;
  createEffect(() => {
    const status = coreStatus();
    if (shown || !status || status.busy || working() || prompt()) return;
    if (status.source === "managed" && !status.instance && status.active &&
        (status.error === "service_missing" || status.error === "service_incompatible")) {
      shown = true;
      void run(status.error === "service_missing" ? "install" : "repair");
    }
  });
  function answer(ok: boolean) {
    const request = prompt();
    setPrompt(undefined);
    request?.resolve(ok);
  }
  return (
    <Show when={prompt()} keyed>
      {({ action }) => (
        <Sheet title={t(`tun.${action}`)} close={() => answer(false)} footer={<>
          <button class="pico-btn" data-initial onClick={() => answer(false)}>{t("sysproxy.cancel")}</button>
          <button class="pico-btn" data-primary="true" onClick={() => answer(true)}>{t(`tun.${action}`)}</button>
        </>}>
          <p class="leading-5">{t(action === "install" ? "tun.permission" : action === "repair" ? "tun.reauthorize" : "tun.remove")}</p>
          <Show when={coreStatus()?.service.simulated}><p style={muted}>{t("tun.sim")}</p></Show>
        </Sheet>
      )}
    </Show>
  );
}

export function CoreServiceSettings() {
  const service = () => coreStatus()!.service;
  const busy = () => working() || coreStatus()?.busy;
  const state = () => service().state;
  const error = () => failure() || service().error;
  onMount(() => { if (state() === "unchecked") void run("check"); });

  return (
    <section class="space-y-2 text-control">
      <h2 class="px-1 text-section font-semibold flex items-center gap-2 flex-wrap">
        {t("tun.service")}
        <Show when={service().simulated}>
          <span class="px-1.5 py-0.5 rounded text-micro font-medium"
            style={{ background: "var(--accent-soft)", color: "var(--accent)" }}>{t("tun.sim")}</span>
        </Show>
      </h2>
      <div class="macos-settings-group">
        <div class="macos-settings-row flex-wrap gap-3">
          <div class="flex-1 min-w-48 space-y-1">
            <div class="text-body font-medium flex items-center gap-2" aria-live="polite">
              <span class="w-2 h-2 rounded-full" style={{ background: state() === "ready" ? "var(--status-ok)" : "var(--label-tertiary)" }} />
              {working() ? t("core.working") : t(`tun.${state()}`)}
            </div>
            <p style={muted}>{t("tun.required")}</p>
          </div>
          <div class="flex gap-2 flex-wrap">
            <button class="pico-btn" disabled={busy()} onClick={() => void run("check")}>{t("tun.check")}</button>
            <Show when={state() === "missing"}>
              <button class="pico-btn" data-primary="true" disabled={busy()} onClick={() => void run("install")}>{t("tun.install")}</button>
            </Show>
            <Show when={["ready", "unavailable", "incompatible"].includes(state())}>
              <button class="pico-btn" data-primary={state() !== "ready"} disabled={busy()} onClick={() => void run("repair")}>{t("tun.repair")}</button>
            </Show>
            <Show when={["ready", "invalidBundle", "unavailable", "incompatible"].includes(state())}>
              <button class="pico-btn" disabled={busy()} onClick={() => void run("uninstall")}>{t("tun.uninstall")}</button>
            </Show>
          </div>
        </div>
        <Show when={error()}>{(code) =>
          <div role="alert" class="macos-settings-row" style={{ color: "var(--status-danger)" }}>{t(messages[code()] ?? "tun.failed")}</div>
        }</Show>
      </div>
    </section>
  );
}
