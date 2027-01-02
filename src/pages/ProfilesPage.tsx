import { createEffect, createSignal, For, lazy, onCleanup, onMount, Show, Suspense } from "solid-js";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import {
  CheckIcon,
  ChevronRightIcon,
  CommandIcon,
  CopyIcon,
  EyeIcon,
  PlusIcon,
  RefreshIcon,
  RouteIcon,
  SettingsIcon,
} from "../components/common/Icons";
import { Sheet } from "../components/common/ActionMenu";
import { ProfileCard, type ProfileAction } from "../components/profiles/ProfileCard";
import { ProfileForm, RouteSelect } from "../components/profiles/ProfileForm";
import { confirmPreview, Preview, profileError } from "../components/profiles/Preview";
import { t } from "../i18n";
import {
  authorizeProfileScript,
  deleteProfile,
  importRemoteProfile,
  previewRuntimeConfig,
  readActiveRuntimeYaml,
  revokeProfileScriptAuthorization,
  testProfileScript,
} from "../ipc/commands";
import type {
  ActiveRuntimeYaml,
  EditorScope,
  EditorTab,
  PicoRule,
  PreviewRuntime,
  ProfileDownloadPolicy,
  ProfileOptions,
  ProfileSummary,
} from "../ipc/types";
import { coreStatus, setActivePage } from "../stores/appStore";
import { privacyMode } from "../stores/privacyStore";
import {
  profiles,
  currentUid,
  globalSummary,
  displayName,
  reloadProfiles,
  watchProfiles,
  readError,
  targetUid,
  setTargetUid,
  editorIntent,
  setEditorIntent,
  batching,
  batchResult,
  setBatchResult,
  updateOne,
  updateMany,
} from "../stores/profilesStore";
import {
  isDownloadRecoverableError,
  isProxyDownloadError,
  validProfileUrl,
} from "../utils/profiles";

const ProfileEditor = lazy(() => import("../components/profiles/ProfileEditor"));
const ReadOnlyCodeEditor = lazy(() =>
  import("../components/profiles/CodeEditor").then((m) => ({ default: m.CodeEditor })),
);

type SheetState =
  | { action: "new" }
  | { action: "finalConfig" }
  | { action: "info" | "activate" | "preview" | "current" | "delete"; item: ProfileSummary }
  | {
      action: "editor";
      scope: EditorScope;
      tab: EditorTab;
      item?: ProfileSummary;
      prefillRule?: Omit<PicoRule, "id">;
    };

type LastFailedOp =
  | { kind: "import"; url: string; options: ProfileOptions }
  | { kind: "update"; uid: string };

export function ProfilesPage() {
  watchProfiles("profiles");
  const [url, setUrl] = createSignal("");
  const [route, setRoute] = createSignal<ProfileDownloadPolicy>("direct");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<unknown>();
  const [failedOp, setFailedOp] = createSignal<LastFailedOp>();
  const [duplicate, setDuplicate] = createSignal<{
    uid: string;
    url: string;
    options: ProfileOptions;
  }>();
  const [sheet, setSheet] = createSignal<SheetState>();
  const [tested, setTested] = createSignal(false);
  const [preview, setPreview] = createSignal<PreviewRuntime>();
  const [finalYaml, setFinalYaml] = createSignal<ActiveRuntimeYaml>();
  const [copiedYaml, setCopiedYaml] = createSignal(false);
  const [notice, setNotice] = createSignal<
    "activated" | "partial" | "saved" | "unchanged" | "incoming" | "changed"
  >();
  const [offer, setOffer] = createSignal<string>();
  const [now, setNow] = createSignal(Date.now() / 1000);
  const remote = () => profiles()?.filter((p) => p.kind === "remote") ?? [];
  let input!: HTMLInputElement;
  let routeSelectEl: HTMLSelectElement | undefined;
  let focused = false;
  let copyTimer: number | undefined;

  onMount(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 60000);
    onCleanup(() => {
      clearInterval(timer);
      if (copyTimer) window.clearTimeout(copyTimer);
    });
  });

  createEffect(() => {
    const items = profiles();
    const uid = targetUid();
    if (!items) return;
    if (!items.length && !focused) {
      focused = true;
      input.focus();
    }
    if (uid && items.some((p) => p.uid === uid)) {
      setTargetUid(undefined);
      requestAnimationFrame(() => {
        const el = document.getElementById("profile-" + uid);
        el?.scrollIntoView({
          behavior: matchMedia("(prefers-reduced-motion:reduce)").matches ? "auto" : "smooth",
          block: "nearest",
        });
        el?.focus({ preventScroll: true });
      });
    }
  });

  // Handle direct navigation intents from CommandPalette or CopyRuleMenu
  createEffect(() => {
    const intent = editorIntent();
    if (!intent) return;
    if (intent.scope === "global") {
      setEditorIntent(undefined);
      clear();
      setSheet({ action: "editor", scope: "global", tab: intent.tab });
      return;
    }
    const items = profiles();
    if (!items) return;
    const item = items.find((p) => p.uid === intent.uid);
    setEditorIntent(undefined);
    if (item) {
      clear();
      setSheet({
        action: "editor",
        scope: "profile",
        tab: intent.tab,
        item,
        prefillRule: intent.prefillRule,
      });
    }
  });

  function clear() {
    setError(undefined);
    setFailedOp(undefined);
    setNotice(undefined);
    setOffer(undefined);
    setBatchResult(undefined);
  }

  function close() {
    if (!busy()) {
      setSheet(undefined);
      setPreview(undefined);
      setFinalYaml(undefined);
      setCopiedYaml(false);
      setError(undefined);
    }
  }

  function done(partial = false, uid?: string) {
    setSheet(undefined);
    setPreview(undefined);
    setDuplicate(undefined);
    clear();
    setNotice(partial ? "partial" : "saved");
    if (uid) {
      setOffer(uid);
      setTargetUid(uid);
    }
    void reloadProfiles();
  }

  async function create(link: string, options: ProfileOptions, copy = false) {
    if (busy()) return;
    clear();
    if (!validProfileUrl(link)) {
      setError("invalid_url");
      input.focus();
      return;
    }
    setBusy(true);
    try {
      const uid = await importRemoteProfile(link.trim(), options, copy);
      setUrl("");
      setRoute(options.download);
      done(false, uid);
    } catch (e) {
      const message = String(e);
      if (message.startsWith("duplicate:")) {
        setSheet(undefined);
        setDuplicate({ uid: message.slice(10), url: link, options });
      } else if (sheet()?.action === "new" && !copy) {
        throw e;
      } else {
        setError(e);
        if (isDownloadRecoverableError(message)) {
          setFailedOp({ kind: "import", url: link, options });
        }
      }
    } finally {
      setBusy(false);
    }
  }

  async function run(task: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    setError(undefined);
    try {
      await task();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }

  async function update(uid: string) {
    clear();
    try {
      const result = await updateOne(uid);
      if (result) setNotice(result);
    } catch (e) {
      setError(e);
      if (isDownloadRecoverableError(String(e))) {
        setFailedOp({ kind: "update", uid });
      }
    }
  }

  function open(item: ProfileSummary, action: ProfileAction) {
    if (action === "update") {
      void update(item.uid);
      return;
    }
    if (busy()) return;
    clear();
    if (action === "file" || action === "rules" || action === "merge" || action === "script") {
      setSheet({ action: "editor", scope: "profile", tab: action, item });
      return;
    }
    setTested(false);
    setSheet({ item, action });
    setPreview(undefined);
    if (action === "activate" || action === "preview" || action === "current") {
      void run(async () => {
        setPreview(await previewRuntimeConfig(item.uid, action === "current"));
      });
    }
  }

  function openGlobal(tab: EditorTab) {
    if (busy()) return;
    clear();
    setSheet({ action: "editor", scope: "global", tab });
  }

  function openFinalConfig() {
    if (busy()) return;
    clear();
    setFinalYaml(undefined);
    setCopiedYaml(false);
    setSheet({ action: "finalConfig" });
    void run(async () => {
      setFinalYaml(await readActiveRuntimeYaml());
    });
  }

  function feedback() {
    const err = error();
    if (!err) return null;
    const code = String(err);
    const op = failedOp();
    const proxyErr = isProxyDownloadError(code);
    return (
      <div class="pico-note" role="alert">
        <span class="pico-error flex-1">{profileError(err)}</span>
        <Show when={!sheet() && !duplicate() && op}>
          {(failed) => (
            <>
              <Show when={proxyErr}>
                <button
                  type="button"
                  class="pico-btn"
                  onClick={() => {
                    const f = failed();
                    if (f.kind === "import") {
                      routeSelectEl?.focus();
                    } else {
                      const target = profiles()?.find((p) => p.uid === f.uid);
                      if (target) open(target, "info");
                    }
                  }}
                >
                  {t("profiles.changeRoute")}
                </button>
              </Show>
              <button
                type="button"
                class="pico-btn"
                disabled={busy()}
                onClick={() => {
                  const f = failed();
                  if (f.kind === "import") {
                    void create(f.url, { ...f.options, download: route() });
                  } else {
                    void update(f.uid);
                  }
                }}
              >
                {t("overview.retry")}
              </button>
            </>
          )}
        </Show>
      </div>
    );
  }

  const gSum = () => globalSummary();
  const canViewFinalConfig = () =>
    coreStatus()?.source === "managed" && Boolean(coreStatus()?.revision);

  return (
    <div class="pico-profiles h-full flex flex-col overflow-hidden">
      <UnifiedToolbar
        title={t("nav.profiles")}
        right={
          <>
            <Show when={canViewFinalConfig()}>
              <button class="pico-btn" disabled={busy()} onClick={openFinalConfig}>
                <EyeIcon class="size-3.5" />
                {t("profiles.finalConfig")}
              </button>
            </Show>
            <Show when={remote().length >= 2}>
              <button
                class="pico-btn"
                disabled={batching()}
                onClick={() => {
                  clear();
                  void updateMany(remote().map((p) => p.uid));
                }}
              >
                <RefreshIcon class={"size-3.5 " + (batching() ? "animate-spin" : "")} />
                {t("profiles.updateAll")}
              </button>
            </Show>
          </>
        }
      />
      <div class="px-5">
        <form
          class="sub-width sub-import"
          onSubmit={(e) => {
            e.preventDefault();
            void create(url(), { download: route(), autoUpdate: true, userIntervalMin: 0 });
          }}
        >
          <div class="macos-input">
            <input
              ref={input}
              type={privacyMode() ? "password" : "text"}
              autocomplete="off"
              autocorrect="off"
              spellcheck={false}
              disabled={busy()}
              placeholder={t("profiles.url")}
              aria-label={t("profiles.url")}
              value={url()}
              onInput={(e) => setUrl(e.currentTarget.value)}
            />
            <div class="sub-route-wrap">
              <RouteSelect
                ref={(el) => {
                  routeSelectEl = el;
                }}
                value={route()}
                change={setRoute}
              />
            </div>
          </div>
          <button
            class="pico-btn"
            type="submit"
            data-primary="true"
            disabled={!url().trim() || busy()}
          >
            {t("profiles.import")}
          </button>
          <button
            type="button"
            class="pico-btn"
            disabled={busy()}
            onClick={() => {
              clear();
              setSheet({ action: "new" });
            }}
          >
            <PlusIcon class="size-3.5" />
            {t("profiles.new")}
          </button>
        </form>
      </div>
      <div class="px-5 pb-5 overflow-y-auto flex-1 min-h-0">
        <div class="sub-width">
          <div aria-live="polite">
            <Show when={!sheet() && !duplicate()}>{feedback()}</Show>
            <Show when={notice()}>
              {(n) => (
                <div class="pico-note">
                  <span>{t(`profiles.${n()}`)}</span>
                  <Show when={profiles()?.find((p) => p.uid === offer())}>
                    {(p) => (
                      <button class="pico-btn" onClick={() => open(p(), "activate")}>
                        {t("profiles.activate")}
                      </button>
                    )}
                  </Show>
                  <Show when={n() === "activated" || n() === "partial"}>
                    <button class="pico-btn" onClick={() => setActivePage("proxies")}>
                      {t("profiles.view")}
                    </button>
                  </Show>
                </div>
              )}
            </Show>
            <Show when={batchResult()}>
              {(r) => (
                <div class="pico-note">
                  <span>
                    {t("profiles.summary")
                      .replace("{n}", String(r().success))
                      .replace("{f}", String(r().failed.length))}
                    {r().unchanged > 0 && " · " + t("profiles.unchanged") + " " + r().unchanged}
                    {r().incoming > 0 && " · " + t("profiles.incoming") + " " + r().incoming}
                    {r().partial && " · " + t("profiles.partial")}
                  </span>
                  <Show when={r().failed.length}>
                    <button class="pico-btn" onClick={() => void updateMany(r().failed)}>
                      {t("profiles.retry")}
                    </button>
                  </Show>
                </div>
              )}
            </Show>
          </div>
          <Show
            when={!readError()}
            fallback={
              <div class="pico-note">
                <span>{t("profiles.failed")}</span>
                <button class="pico-btn" onClick={() => void reloadProfiles()}>
                  {t("overview.retry")}
                </button>
              </div>
            }
          >
            <Show when={profiles()} fallback={<p class="py-6 text-center">{t("profile.loading")}</p>}>
              <div class="sub-grid">
                <For
                  each={profiles()?.map((p) => p.uid)}
                  fallback={<p class="py-8 text-center col-span-full">{t("profiles.empty")}</p>}
                >
                  {(uid) => {
                    const entry = () => profiles()?.find((p) => p.uid === uid);
                    return (
                      <Show when={entry()}>
                        {(item) => (
                          <ProfileCard
                            item={item()}
                            now={now()}
                            act={(a) => open(item(), a)}
                          />
                        )}
                      </Show>
                    );
                  }}
                </For>
              </div>

              {/* Global Configuration Section */}
              <section class="pico-global-section" aria-label={t("profiles.globalSection")}>
                <h2 class="pico-global-heading">{t("profiles.globalSection")}</h2>
                <div class="macos-card pico-global-bar">
                  <button
                    type="button"
                    class="pico-global-item"
                    onClick={() => openGlobal("rules")}
                  >
                    <RouteIcon class="size-4 shrink-0" />
                    <span class="truncate">{t("profiles.tab.rules")}</span>
                    <Show when={(gSum()?.picoRulesCount ?? 0) > 0}>
                      <span class="text-control tabular-nums text-[var(--label-secondary)]">
                        {gSum()!.picoRulesCount}
                      </span>
                    </Show>
                    <Show when={gSum()?.hasRulesDraft}>
                      <span class="pico-dot" title={t("profiles.draft")} />
                    </Show>
                    <ChevronRightIcon class="size-3.5 shrink-0 ml-auto text-[var(--label-secondary)]" />
                  </button>
                  <button
                    type="button"
                    class="pico-global-item"
                    onClick={() => openGlobal("merge")}
                  >
                    <SettingsIcon class="size-4 shrink-0" />
                    <span class="truncate">{t("profiles.tab.merge")}</span>
                    <Show when={gSum()?.hasMerge}>
                      <span class="pico-dot pico-dot-active" />
                    </Show>
                    <Show when={gSum()?.hasMergeDraft}>
                      <span class="pico-dot" title={t("profiles.draft")} />
                    </Show>
                    <ChevronRightIcon class="size-3.5 shrink-0 ml-auto text-[var(--label-secondary)]" />
                  </button>
                  <button
                    type="button"
                    class="pico-global-item"
                    onClick={() => openGlobal("script")}
                  >
                    <CommandIcon class="size-4 shrink-0" />
                    <span class="truncate">{t("profiles.tab.script")}</span>
                    <Show when={gSum()?.scriptNeedsAuth}>
                      <span class="text-control font-medium" style={{ color: "var(--status-warn)" }}>
                        {t("profiles.auth")}
                      </span>
                    </Show>
                    <Show when={!gSum()?.scriptNeedsAuth && gSum()?.hasScript}>
                      <span class="pico-dot pico-dot-active" />
                    </Show>
                    <Show when={gSum()?.hasScriptDraft}>
                      <span class="pico-dot" title={t("profiles.draft")} />
                    </Show>
                    <ChevronRightIcon class="size-3.5 shrink-0 ml-auto text-[var(--label-secondary)]" />
                  </button>
                </div>
              </section>
            </Show>
          </Show>
        </div>
      </div>

      <Show when={sheet()} keyed>
        {(s) => {
          if (s.action === "new" || s.action === "info") {
            return (
              <ProfileForm
                item={s.action === "info" ? s.item : undefined}
                url={url()}
                download={route()}
                close={close}
                create={create}
                done={done}
              />
            );
          }
          if (s.action === "finalConfig") {
            const activeItem = () => profiles()?.find((p) => p.uid === currentUid());
            const subtitle = () => {
              const parts: string[] = [];
              const item = activeItem();
              if (item) parts.push(displayName(item));
              const doc = finalYaml();
              if (doc) {
                parts.push(`127.0.0.1:${doc.port}`);
                parts.push(doc.mode);
              }
              parts.push(t("profiles.readOnly"));
              return parts.join(" · ");
            };
            const copyYaml = () => {
              const text = finalYaml()?.yaml;
              if (!text || privacyMode()) return;
              void navigator.clipboard.writeText(text).then(() => {
                setCopiedYaml(true);
                if (copyTimer) window.clearTimeout(copyTimer);
                copyTimer = window.setTimeout(() => setCopiedYaml(false), 1800);
              });
            };
            return (
              <Sheet
                wide
                title={t("profiles.finalConfigTitle")}
                subtitle={subtitle()}
                close={close}
                headerRight={
                  <Show when={!privacyMode() && finalYaml()}>
                    <button class="pico-btn" onClick={copyYaml}>
                      <Show when={copiedYaml()} fallback={<CopyIcon class="size-3.5" />}>
                        <CheckIcon class="size-3.5 text-[var(--status-ok)]" />
                      </Show>
                      {copiedYaml() ? t("export.copied") : t("export.copy")}
                    </button>
                  </Show>
                }
                footer={
                  <>
                    <Show when={error()}>
                      <button
                        class="pico-btn"
                        disabled={busy()}
                        onClick={() =>
                          void run(async () => {
                            setFinalYaml(await readActiveRuntimeYaml());
                          })
                        }
                      >
                        {t("profiles.refresh")}
                      </button>
                    </Show>
                    <button class="pico-btn" data-initial disabled={busy()} onClick={close}>
                      {t("bucket.close")}
                    </button>
                  </>
                }
              >
                <Show
                  when={!privacyMode()}
                  fallback={<p class="py-12 text-center font-medium">{t("profiles.private")}</p>}
                >
                  <Show when={busy() && !finalYaml()}>
                    <p class="py-8 text-center text-[var(--label-secondary)]">
                      {t("profile.loading")}
                    </p>
                  </Show>
                  <Show when={finalYaml()}>
                    {(doc) => (
                      <Suspense
                        fallback={
                          <p class="py-8 text-center text-[var(--label-secondary)]">
                            {t("profile.loading")}
                          </p>
                        }
                      >
                        <ReadOnlyCodeEditor
                          lang="yaml"
                          readOnly
                          text={doc().yaml}
                          height="min(440px, calc(90vh - 190px))"
                          ariaLabel={t("profiles.finalConfigTitle")}
                        />
                      </Suspense>
                    )}
                  </Show>
                </Show>
                {feedback()}
              </Sheet>
            );
          }
          if (s.action === "editor") {
            return (
              <Suspense>
                <ProfileEditor
                  scope={s.scope}
                  item={s.item}
                  initialTab={s.tab}
                  prefillRule={s.prefillRule}
                  close={close}
                  done={done}
                />
              </Suspense>
            );
          }
          const item = s.item;
          const del = s.action === "delete";
          const activation = s.action === "activate";
          const read = () =>
            run(async () => {
              setPreview(await previewRuntimeConfig(item.uid, s.action === "current"));
            });
          return (
            <Sheet
              close={close}
              wide={!del}
              subtitle={del ? undefined : displayName(item)}
              title={
                del
                  ? t("profiles.delete")
                  : activation
                    ? t("profiles.confirm")
                    : s.action === "current"
                      ? t("profiles.current")
                      : t("profiles.preview")
              }
              footer={
                <>
                  <button class="pico-btn" data-initial disabled={busy()} onClick={close}>
                    {t("time.cancel")}
                  </button>
                  <Show when={del && !item.active}>
                    <button
                      class="pico-btn"
                      data-danger="true"
                      disabled={busy()}
                      onClick={() =>
                        void run(async () => {
                          await deleteProfile(item);
                          done();
                        })
                      }
                    >
                      {t("profiles.delete")}
                    </button>
                  </Show>
                  <Show when={!del && error()}>
                    <button class="pico-btn" disabled={busy()} onClick={read}>
                      {t("profiles.refresh")}
                    </button>
                  </Show>
                  <Show when={preview()?.scripts.length && preview()?.canActivate}>
                    <button
                      class="pico-btn"
                      disabled={busy()}
                      onClick={() =>
                        void run(async () => {
                          setPreview(await testProfileScript(item.uid));
                          setTested(true);
                        })
                      }
                    >
                      {t("profiles.test")}
                    </button>
                  </Show>
                  <Show when={activation}>
                    <button
                      class="pico-btn"
                      data-primary="true"
                      disabled={busy() || !!error() || !preview()?.canActivate || coreStatus()?.busy}
                      onClick={() =>
                        void run(async () => {
                          const partial = await confirmPreview(preview()!);
                          done(partial);
                          setNotice(partial ? "partial" : "activated");
                        })
                      }
                    >
                      {t("profiles.activate")}
                    </button>
                  </Show>
                </>
              }
            >
              <Show when={del}>
                <p>{item.active ? t("profiles.switch") : t("profiles.remove")}</p>
                <Show when={!item.active}>
                  <p class="font-medium">{displayName(item)}</p>
                </Show>
              </Show>
              <Show when={activation}>
                <p class="pico-impact">
                  {coreStatus()?.source === "external"
                    ? t("profiles.externalImpact")
                    : t("profiles.impact")}
                </p>
              </Show>
              <Show when={busy() && !preview()}>{t("profile.loading")}</Show>
              <Show when={tested() && !busy() && !error()}>
                <p class="text-[var(--status-ok)]" role="status">{t("profiles.testDone")}</p>
              </Show>
              <Show when={preview()}>
                {(p) => (
                  <Preview
                    item={item}
                    value={p()}
                    busy={busy()}
                    authorize={(scope, digest) =>
                      void run(async () => {
                        setTested(false);
                        await authorizeProfileScript(item, scope, digest);
                        await reloadProfiles();
                        setPreview(await previewRuntimeConfig(item.uid, s.action === "current"));
                      })
                    }
                    revoke={(scope, digest) =>
                      void run(async () => {
                        setTested(false);
                        await revokeProfileScriptAuthorization(
                          scope as EditorScope,
                          scope === "global" ? null : item.uid,
                          digest,
                        );
                        await reloadProfiles();
                        setPreview(await previewRuntimeConfig(item.uid, s.action === "current"));
                      })
                    }
                  />
                )}
              </Show>
              {feedback()}
            </Sheet>
          );
        }}
      </Show>

      <Show when={duplicate()}>
        {(d) => (
          <Sheet
            title={t("profiles.duplicate")}
            close={() => {
              if (!busy()) setDuplicate(undefined);
            }}
            footer={
              <>
                <button
                  class="pico-btn"
                  data-initial
                  disabled={busy()}
                  onClick={() => {
                    setDuplicate(undefined);
                    setError(undefined);
                  }}
                >
                  {t("time.cancel")}
                </button>
                <button
                  class="pico-btn"
                  disabled={busy()}
                  onClick={() => void create(d().url, d().options, true)}
                >
                  {t("profiles.copy")}
                </button>
                <button
                  class="pico-btn"
                  data-primary="true"
                  disabled={busy()}
                  onClick={() => {
                    const id = d().uid;
                    setDuplicate(undefined);
                    close();
                    setTargetUid(id);
                    void update(id);
                  }}
                >
                  {t("profiles.existing")}
                </button>
              </>
            }
          >
            <Show when={profiles()?.find((p) => p.uid === d().uid)}>
              {(p) => <p>{displayName(p())}</p>}
            </Show>
            {feedback()}
          </Sheet>
        )}
      </Show>
    </div>
  );
}
