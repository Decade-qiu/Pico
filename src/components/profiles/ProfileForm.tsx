import { createSignal, For, Show } from "solid-js";
import { locale, t } from "../../i18n";
import { previewProfileChange, updateProfileMeta } from "../../ipc/commands";
import type {
  PreviewRuntime,
  ProfileDownloadPolicy,
  ProfileOptions,
  ProfileSummary,
} from "../../ipc/types";
import { coreStatus } from "../../stores/appStore";
import { privacyMode } from "../../stores/privacyStore";
import { currentUid, displayName, profiles, updateOne } from "../../stores/profilesStore";
import { isProxyDownloadError, validProfileUrl } from "../../utils/profiles";
import { Sheet } from "../common/ActionMenu";
import { confirmPreview, Preview, profileError } from "./Preview";

export function RouteSelect(props: {
  value: ProfileDownloadPolicy;
  change: (value: ProfileDownloadPolicy) => void;
  ref?: (el: HTMLSelectElement) => void;
}) {
  return (
    <select
      ref={props.ref}
      aria-label={t("profiles.download")}
      value={props.value}
      onChange={(e) => props.change(e.currentTarget.value as ProfileDownloadPolicy)}
    >
      <For each={["direct", "system", "pico"] as const}>
        {(id) => (
          <option value={id} selected={id === props.value}>
            {t(`profiles.${id}`)}
          </option>
        )}
      </For>
    </select>
  );
}

export function ProfileForm(props: {
  item?: ProfileSummary;
  url: string;
  download: ProfileDownloadPolicy;
  close: () => void;
  create: (url: string, options: ProfileOptions) => Promise<void>;
  done: (partial?: boolean) => void;
}) {
  const item = props.item;
  const [name, setName] = createSignal(item?.name ?? "");
  const [url, setUrl] = createSignal(item ? "" : props.url);
  const [download, setDownload] = createSignal(item?.download ?? props.download);
  const [auto, setAuto] = createSignal(item?.autoUpdate ?? true);
  const [custom, setCustom] = createSignal(!!item?.userIntervalMin);
  const [minutes, setMinutes] = createSignal(String(item?.userIntervalMin ?? 60));
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<unknown>();
  const [preview, setPreview] = createSignal<PreviewRuntime>();
  let link: HTMLInputElement | undefined;
  let routeEl: HTMLSelectElement | undefined;
  const remote = !item || item.kind === "remote";
  const latestItem = () => (item ? (profiles()?.find((p) => p.uid === item.uid) ?? item) : undefined);
  const interval = () => (custom() ? Number(minutes()) : 0);
  const dirty = () =>
    !item ||
    name().trim() !== item.name ||
    !!url().trim() ||
    download() !== item.download ||
    auto() !== item.autoUpdate ||
    interval() !== (item.userIntervalMin ?? 0);
  const date = (n: number | null) =>
    n
      ? new Date(n * 1000).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })
      : t("profiles.none");
  function cancel() {
    if (!busy()) {
      if (preview()) {
        setPreview(undefined);
        setError(undefined);
      } else props.close();
    }
  }
  async function submit() {
    if (busy()) return;
    if (!dirty()) {
      props.close();
      return;
    }
    if ((item && !name().trim()) || [...name().trim()].length > 80) return setError("invalid_name");
    if (remote && (!item || url().trim()) && !validProfileUrl(url())) {
      link?.focus();
      return setError("invalid_url");
    }
    if (auto() && custom() && (!Number.isInteger(interval()) || interval() < 1 || interval() > 43200))
      return setError("invalid_interval");
    const options = {
      name: name().trim() || undefined,
      download: download(),
      autoUpdate: auto(),
      userIntervalMin: auto() ? interval() : (item?.userIntervalMin ?? 0),
    };
    setBusy(true);
    setError(undefined);
    try {
      const candidate = preview();
      if (!item) await props.create(url().trim(), options);
      else if (candidate) props.done(await confirmPreview(candidate));
      else if (url().trim())
        setPreview(
          await previewProfileChange(item.uid, item.version, {
            kind: "replace",
            url: url().trim(),
            options,
          }),
        );
      else {
        await updateProfileMeta(item, options);
        props.done();
      }
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }
  async function retryUpdate() {
    const target = latestItem();
    if (!target || busy()) return;
    setBusy(true);
    setError(undefined);
    try {
      await updateOne(target.uid);
      props.done();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }
  return (
    <Sheet
      wide
      title={item ? t("profiles.info") : t("profiles.new")}
      subtitle={item ? displayName(item) : undefined}
      close={cancel}
      footer={
        <>
          <button class="pico-btn" disabled={busy()} onClick={cancel}>
            {preview() ? t("profiles.backToEditor") : t("time.cancel")}
          </button>
          <button
            class="pico-btn"
            data-primary="true"
            disabled={
              busy() || !dirty() || (!!preview() && !preview()?.canActivate && !preview()?.saveOnly)
            }
            onClick={() => void submit()}
          >
            {preview()
              ? t("profiles.confirmReplace")
              : item && url().trim()
                ? t("profiles.changes")
                : item
                  ? t("profiles.save")
                  : t("profiles.new")}
          </button>
        </>
      }
    >
      <Show
        when={!preview()}
        fallback={
          <>
            <p>{t("profiles.replaceWarning")}</p>
            <p class="pico-impact">
              {preview()?.saveOnly
                ? t("profiles.saveBeforeAuth")
                : currentUid() === item?.uid
                  ? t("profiles.applyLive")
                  : t("profiles.onlySaved")}
            </p>
            <Preview
              item={latestItem()}
              sourceLabel={validProfileUrl(url()) ? new URL(url().trim()).hostname : undefined}
              value={preview()!}
              busy={busy()}
              comparison="source"
            />
          </>
        }
      >
        <form
          class="profile-form"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <h3 class="pico-heading">{t("profiles.identity")}</h3>
          <fieldset class="macos-card min-w-0" disabled={busy()}>
            <label class="pico-field">
              {t("profiles.name")}
              <input
                class="macos-input"
                data-initial
                type={privacyMode() ? "password" : "text"}
                autocomplete="off"
                placeholder={item ? t("profiles.name") : t("profiles.suggested")}
                value={name()}
                onInput={(e) => setName(e.currentTarget.value)}
              />
            </label>
            <Show when={item}>
              <div class="pico-field">
                {t("profiles.source")}
                <span class="truncate">
                  {remote ? (privacyMode() ? "••••" : item?.urlHost || "—") : t("profiles.local")}
                </span>
              </div>
            </Show>
            <Show when={remote}>
              <label class="pico-field">
                {item ? t("profiles.replace") : t("profiles.url")}
                <input
                  ref={link}
                  class="macos-input"
                  type={privacyMode() ? "password" : "text"}
                  autocomplete="off"
                  autocorrect="off"
                  spellcheck={false}
                  placeholder={item ? t("profiles.replacePlaceholder") : "https://"}
                  value={url()}
                  onInput={(e) => setUrl(e.currentTarget.value)}
                />
              </label>
            </Show>
          </fieldset>
          <Show when={remote}>
            <h3 class="pico-heading">{t("profiles.options")}</h3>
            <fieldset class="macos-card min-w-0" disabled={busy()}>
              <label class="pico-field">
                {t("profiles.download")}
                <RouteSelect
                  ref={(el) => {
                    routeEl = el;
                  }}
                  value={download()}
                  change={setDownload}
                />
              </label>
              <div class="pico-field">
                {t("profiles.auto")}
                <button
                  type="button"
                  role="switch"
                  aria-label={t("profiles.auto")}
                  aria-checked={auto()}
                  class="macos-switch"
                  onClick={() => setAuto(!auto())}
                >
                  <span class="macos-switch-thumb" />
                </button>
              </div>
              <Show when={auto()}>
                <label class="pico-field">
                  {t("profiles.interval")}
                  <select
                    value={custom() ? "custom" : "server"}
                    onChange={(e) => setCustom(e.currentTarget.value === "custom")}
                  >
                    <option value="server">
                      {t("profiles.server")}
                      {item?.serverIntervalMin
                        ? ` (${item.serverIntervalMin} ${t("profiles.minutes")})`
                        : ""}
                    </option>
                    <option value="custom">{t("profiles.custom")}</option>
                  </select>
                </label>
                <Show
                  when={custom()}
                  fallback={
                    <Show when={item && !item.serverIntervalMin}>
                      <div class="pico-field">
                        <span>{t("profiles.none")}</span>
                        <button type="button" class="pico-btn" onClick={() => setCustom(true)}>
                          {t("profiles.custom")}
                        </button>
                      </div>
                    </Show>
                  }
                >
                  <label class="pico-field">
                    {t("profiles.minutes")}
                    <input
                      class="macos-input"
                      type="number"
                      min="1"
                      max="43200"
                      value={minutes()}
                      onInput={(e) => setMinutes(e.currentTarget.value)}
                    />
                  </label>
                </Show>
              </Show>
            </fieldset>
          </Show>
          <button hidden type="submit" />
        </form>
        <Show when={latestItem()}>
          {(p) => (
            <>
              <Show when={p().lastError}>
                {(errCode) => (
                  <div class="pico-note">
                    <span class="pico-error flex-1">{profileError(errCode())}</span>
                    <Show when={isProxyDownloadError(errCode())}>
                      <button type="button" class="pico-btn" onClick={() => routeEl?.focus()}>
                        {t("profiles.changeRoute")}
                      </button>
                    </Show>
                    <Show when={remote}>
                      <button
                        type="button"
                        class="pico-btn"
                        disabled={busy()}
                        onClick={() => void retryUpdate()}
                      >
                        {t("overview.retry")}
                      </button>
                    </Show>
                  </div>
                )}
              </Show>
              <div>
                <h3 class="pico-heading">
                  {t("profiles.detailsHeading")}
                  <Show when={p().needsAuth || p().conflict}>
                    <span class="ml-2 text-[var(--status-warn)]">
                      {p().conflict ? t("profiles.incoming") : t("profiles.auth")}
                    </span>
                  </Show>
                </h3>
                <div class="macos-card profile-facts">
                  <div class="pico-field">
                    {t("profiles.nodes")}
                    <span>{p().nodes}</span>
                  </div>
                  <div class="pico-field">
                    {t("profiles.rules")}
                    <span>{p().rules}</span>
                  </div>
                  <div class="pico-field">
                    {remote ? t("profiles.last") : t("profiles.importedAt")}
                    <span>{date(p().updatedAt)}</span>
                  </div>
                  <Show when={remote}>
                    <div class="pico-field">
                      {t("profiles.next")}
                      <span>{date(p().nextAttemptAt)}</span>
                    </div>
                  </Show>
                  <Show when={currentUid() === p().uid}>
                    <div class="pico-field">
                      {t("profiles.appliedAt")}
                      <span>{p().appliedAt ? date(p().appliedAt) : "—"}</span>
                    </div>
                    <div class="pico-field">
                      {t("profiles.runtime")}
                      <span class="truncate">
                        {!coreStatus()?.instance
                          ? t("profiles.stopped")
                          : p().runtimeOutdated || p().conflict || p().deferred
                            ? t("profiles.previous")
                            : p().lastError
                              ? t("profiles.lastWorking")
                              : t("profiles.currentVersion")}
                      </span>
                    </div>
                  </Show>
                </div>
              </div>
            </>
          )}
        </Show>
      </Show>
      <Show when={error()}>
        <div class="pico-note">
          <p class="pico-error flex-1" role="alert">
            {profileError(error())}
          </p>
          <Show when={isProxyDownloadError(String(error()))}>
            <button type="button" class="pico-btn" onClick={() => routeEl?.focus()}>
              {t("profiles.changeRoute")}
            </button>
          </Show>
        </div>
      </Show>
    </Sheet>
  );
}
