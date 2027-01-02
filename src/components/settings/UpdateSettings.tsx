import { listen } from "@tauri-apps/api/event";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { locale, t } from "../../i18n";
import { appUpdate } from "../../ipc/commands";
import type { UpdateAction, UpdateStatus } from "../../ipc/types";
import { setSettingsTab } from "../../stores/appStore";
import { privacyMode } from "../../stores/privacyStore";

export function UpdateSettings() {
  const [status, setStatus] = createSignal<UpdateStatus>();
  const [failed, setFailed] = createSignal(false);
  const receive = (next: UpdateStatus) => {
    setStatus((old) => old && old.revision > next.revision ? old : next);
  };
  const run = async (action: UpdateAction) => {
    setFailed(false);
    try {
      receive(await appUpdate(action));
    } catch {
      setFailed(true);
    }
  };

  onMount(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let disposed = false;
    let stop: (() => void) | undefined;
    void listen<UpdateStatus>("pico://app-update", (ev) => receive(ev.payload))
      .then((unlisten) => {
        if (disposed) return unlisten();
        stop = unlisten;
        void run("status");
      }).catch(() => setFailed(true));
    onCleanup(() => {
      disposed = true;
      stop?.();
    });
  });

  const result = (s: UpdateStatus) => {
    if (s.phase === "downloading") return `${t("update.downloading")} ${s.progress}%`;
    if (s.phase !== "idle") return t(`update.${s.phase}`);
    if (s.error) return "";
    if (s.available) return t(s.deferred === s.available ? "update.deferred" : "update.found");
    return s.checkedAt ? t("update.latest") : "";
  };

  return (
    <section class="space-y-2 text-body">
      <div class="flex items-center justify-between px-1">
        <h2 class="text-section font-semibold">{t("update.title")}</h2>
        <button class="text-control text-[var(--accent)]" onClick={() => void run("releases")}>{t("update.releases")} ↗</button>
      </div>
      <Show when={status()}>
        {(s) => (
          <div class="macos-settings-group">
            <div class="macos-settings-row">
              <div class="font-medium">{t("update.auto")}</div>
              <button type="button" role="switch" aria-label={t("update.auto")} aria-checked={s().automatic}
                class="macos-switch shrink-0 disabled:opacity-45"
                disabled={!s().supported || s().phase === "installing"}
                onClick={() => void run(s().automatic ? "disable" : "enable")}>
                <span class="macos-switch-thumb" />
              </button>
            </div>
            <div class="macos-settings-row flex-wrap">
              <div class="flex items-center gap-2 flex-wrap font-medium tabular-nums">
                <span>Pico {s().current}<Show when={s().available}> → {s().available}</Show></span>
                <Show when={result(s())}>
                  <span aria-live="polite" class="text-control rounded-md px-2 py-0.5 bg-[var(--accent-soft)] text-[var(--accent)]">
                    {result(s())}
                  </span>
                </Show>
              </div>
              <div class="flex gap-2 flex-wrap">
                <Show when={s().phase === "ready" || s().phase === "downloading"}>
                  <button class="pico-btn" onClick={() => void run("defer")}>{t("update.defer")}</button>
                </Show>
                <Show when={s().phase === "ready"} fallback={
                  <button class="pico-btn" disabled={s().phase !== "idle"} onClick={() => void run("check")}>{t("update.check")}</button>
                }>
                  <button class="pico-btn" data-primary="true" onClick={() => void run("install")}>{t("update.restart")}</button>
                </Show>
                <Show when={s().phase === "idle" && s().supported && s().available}>
                  <button class="pico-btn" data-primary="true" onClick={() => void run("download")}>{t("update.download")}</button>
                </Show>
              </div>
            </div>
            <Show when={s().phase === "downloading"}>
              <progress class="block w-full h-1 accent-[var(--accent)]" max="100" value={s().progress} aria-label={t("update.downloading")} />
            </Show>
            <Show when={s().error}>
              {(error) => <div class="macos-settings-row" role="alert">
                <span class="text-[var(--status-danger)]">{t(`update.error.${error()}`)}</span>
                <Show when={error() === "restore"}>
                  <button class="pico-btn shrink-0" onClick={() => setSettingsTab("connection")}>{t("settings.tab.connection")}</button>
                </Show>
              </div>}
            </Show>
            <Show when={s().checkedAt}>
              {(when) => <div class="macos-settings-row">
                <span class="font-medium">{t("update.checked")}</span>
                <time class="tabular-nums">{new Date(when() * 1000).toLocaleString(
                  locale() === "zh" ? "zh-CN" : "en-US", { dateStyle: "medium", timeStyle: "short" },
                )}</time>
              </div>}
            </Show>
            <Show when={s().notes && !privacyMode()}>
              <div class="macos-settings-row">
                <details class="w-full min-w-0">
                  <summary class="cursor-pointer">{t("update.notes")}</summary>
                  <p class="whitespace-pre-wrap break-words max-h-48 overflow-auto pt-2 leading-5">{s().notes}</p>
                </details>
              </div>
            </Show>
            <Show when={s().available || s().previous || s().error}>
              <div class="macos-settings-row">
                <details class="w-full">
                  <summary class="cursor-pointer">{t("update.recovery")}</summary>
                  <p class="pt-2 leading-5">{t("update.help")}</p>
                  <button class="pt-2 text-[var(--accent)]" onClick={() => void run(s().previous ? "previous" : "releases")}>
                    {s().previous ? `${t("update.previous")} ${s().previous}` : t("update.releases")} ↗
                  </button>
                </details>
              </div>
            </Show>
          </div>
        )}
      </Show>
      <Show when={failed()}><p role="alert" class="text-[var(--status-danger)]">{t("update.actionFailed")}</p></Show>
    </section>
  );
}
