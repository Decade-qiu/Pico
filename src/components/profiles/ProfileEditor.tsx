import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { t } from "../../i18n";
import { listen } from "@tauri-apps/api/event";
import {
  authorizeProfileScript,
  copyProfileLocal,
  previewProfileWorkspace,
  previewRuntimeConfig,
  readProfileWorkspace,
  revokeProfileScriptAuthorization,
  saveProfileWorkspaceDraft,
  setProfileEditing,
  testProfileWorkspaceScript,
} from "../../ipc/commands";
import type {
  EditorDocKind,
  EditorPayload,
  EditorPreview,
  EditorScope,
  EditorTab,
  EditorWorkspace,
  PicoRule,
  PreviewRuntime,
  ProfileSummary,
  RulePosition,
  ScriptTestResult,
} from "../../ipc/types";
import { coreStatus, setPendingProfileEdits } from "../../stores/appStore";
import { maskRule, privacyMode } from "../../stores/privacyStore";
import { displayName, globalSummary, profiles, reloadProfiles } from "../../stores/profilesStore";
import {
  COMMON_RULE_TYPES,
  computeSimpleLineDiff,
  hasFileConflict,
  isValidPicoRuleDraft,
  reorderList,
  supportsNoResolve,
} from "../../utils/profiles";
import { Sheet } from "../common/ActionMenu";
import {
  CheckIcon,
  ChevronRightIcon,
  CloseIcon,
  PlusIcon,
  SearchIcon,
  RouteIcon,
  SystemIcon,
  TrashIcon,
} from "../common/Icons";
import { CodeEditor } from "./CodeEditor";
import { confirmWorkspacePreview, Preview, profileError } from "./Preview";

function sameRules(a: PicoRule[], b: PicoRule[]): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

function makeLocalId(): string {
  return Date.now().toString(36) + "_" + Math.random().toString(36).slice(2, 7);
}

export default function ProfileEditor(props: {
  scope: EditorScope;
  item?: ProfileSummary;
  initialTab: EditorTab;
  prefillRule?: Omit<PicoRule, "id">;
  close: () => void;
  done: (partial?: boolean, copyUid?: string) => void;
}) {
  const isProfile = props.scope === "profile";
  const uid = props.item?.uid ?? null;
  const availableTabs: EditorTab[] = isProfile
    ? ["file", "rules", "merge", "script"]
    : ["rules", "merge", "script"];
  const startTab: EditorTab = availableTabs.includes(props.initialTab)
    ? props.initialTab
    : availableTabs[0];

  const [tab, setTab] = createSignal<EditorTab>(startTab);
  const [ws, setWs] = createSignal<EditorWorkspace>();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<unknown>();
  const [infoNotice, setInfoNotice] = createSignal<string>();

  // Editable state preserved across tab switches & privacy mode toggles
  const [fileText, setFileText] = createSignal("");
  const [fileSourceTag, setFileSourceTag] = createSignal<"default" | "incoming" | "kept" | "restored">(
    "default",
  );
  const [picoRules, setPicoRules] = createSignal<PicoRule[]>([]);
  const [legacyRulesText, setLegacyRulesText] = createSignal("");
  const [mergeText, setMergeText] = createSignal("");
  const [proxiesSeqText, setProxiesSeqText] = createSignal("");
  const [groupsSeqText, setGroupsSeqText] = createSignal("");
  const [scriptText, setScriptText] = createSignal("");

  // Rules tab UI state
  const [ruleSearch, setRuleSearch] = createSignal("");
  const [ruleFormOpen, setRuleFormOpen] = createSignal(Boolean(props.prefillRule));
  const [editingRuleId, setEditingRuleId] = createSignal<string | null>(null);
  const [rulePos, setRulePos] = createSignal<RulePosition>(props.prefillRule?.position ?? "top");
  const [ruleType, setRuleType] = createSignal(props.prefillRule?.ruleType ?? "DOMAIN-SUFFIX");
  const [ruleValue, setRuleValue] = createSignal(props.prefillRule?.value ?? "");
  const [ruleTarget, setRuleTarget] = createSignal(props.prefillRule?.target ?? "DIRECT");
  const [ruleNoResolve, setRuleNoResolve] = createSignal(Boolean(props.prefillRule?.noResolve));

  // Script tab state
  const [sampleUid, setSampleUid] = createSignal<string>(uid ?? "");
  const [authDialogOpen, setAuthDialogOpen] = createSignal(false);
  const [scriptTest, setScriptTest] = createSignal<ScriptTestResult>();

  // Preview / Effective config / Close prompt state
  const [preview, setPreview] = createSignal<EditorPreview>();
  const [selectedPreviewUid, setSelectedPreviewUid] = createSignal<string | null>(null);
  const [effectiveView, setEffectiveView] = createSignal<PreviewRuntime>();
  const [askClose, setAskClose] = createSignal(false);

  const currentItem = () => (uid ? (profiles()?.find((p) => p.uid === uid) ?? props.item) : undefined);
  const latestVersion = () => (isProfile ? currentItem()?.version : globalSummary()?.version);
  const stale = () => Boolean(ws() && latestVersion() && ws()!.version !== latestVersion());

  // Baseline getters (draft if saved draft exists, else saved)
  const baseFile = () => ws()?.file?.draft ?? ws()?.file?.saved ?? "";
  const basePicoRules = () => ws()?.picoRules.draft ?? ws()?.picoRules.saved ?? [];
  const baseLegacyRules = () => ws()?.legacyRules?.draft ?? ws()?.legacyRules?.saved ?? "";
  const baseMerge = () => ws()?.merge.draft ?? ws()?.merge.saved ?? "";
  const baseProxiesSeq = () => ws()?.proxiesSeq?.draft ?? ws()?.proxiesSeq?.saved ?? "";
  const baseGroupsSeq = () => ws()?.groupsSeq?.draft ?? ws()?.groupsSeq?.saved ?? "";
  const baseScript = () => ws()?.script.draft ?? ws()?.script.saved ?? "";

  const conflictingFile = () =>
    hasFileConflict(ws()?.file, fileText()) || fileSourceTag() !== "default";
  const dirtyFile = () => isProfile && Boolean(ws()) && fileText() !== baseFile();
  const dirtyPicoRules = () => Boolean(ws()) && !sameRules(picoRules(), basePicoRules());
  const dirtyLegacyRules = () => isProfile && Boolean(ws()) && legacyRulesText() !== baseLegacyRules();
  const dirtyMerge = () => Boolean(ws()) && mergeText() !== baseMerge();
  const dirtyProxiesSeq = () => isProfile && Boolean(ws()) && proxiesSeqText() !== baseProxiesSeq();
  const dirtyGroupsSeq = () => isProfile && Boolean(ws()) && groupsSeqText() !== baseGroupsSeq();
  const dirtyScript = () => Boolean(ws()) && scriptText() !== baseScript();
  const pendingRule = () => ruleFormOpen() && !!ruleValue().trim();

  const dirtyTab = (which: EditorTab) => {
    switch (which) {
      case "file":
        return dirtyFile();
      case "rules":
        return dirtyPicoRules() || dirtyLegacyRules() || pendingRule();
      case "merge":
        return dirtyMerge() || dirtyProxiesSeq() || dirtyGroupsSeq();
      case "script":
        return dirtyScript();
    }
  };

  const anyDirty = () =>
    pendingRule() ||
    dirtyFile() ||
    dirtyPicoRules() ||
    dirtyLegacyRules() ||
    dirtyMerge() ||
    dirtyProxiesSeq() ||
    dirtyGroupsSeq() ||
    dirtyScript();

  createEffect(() => setPendingProfileEdits(busy() || anyDirty()));
  onCleanup(() => setPendingProfileEdits(false));
  onMount(() => {
    const stop = listen("pico://resolve-draft", () => {
      if (anyDirty()) setAskClose(true);
    }).catch(() => undefined);
    onCleanup(() => void stop.then((unlisten) => unlisten?.()));
  });

  // Check if any doc differs from saved (including already-saved drafts) so Apply/Preview works
  const hasSavedDraftOnTab = (which: EditorTab) => {
    const w = ws();
    if (!w) return false;
    switch (which) {
      case "file":
        return w.file?.draft != null;
      case "rules":
        return w.picoRules.draft != null || w.legacyRules?.draft != null;
      case "merge":
        return w.merge.draft != null || w.proxiesSeq?.draft != null || w.groupsSeq?.draft != null;
      case "script":
        return w.script.draft != null;
    }
  };

  const subtitle = () => {
    const item = currentItem();
    if (item) return displayName(item);
    const count = ws()?.affectedCount ?? profiles()?.length ?? 0;
    return t("profiles.affectsCount").replace("{n}", String(count));
  };

  async function run(task: () => Promise<void>) {
    if (busy()) return;
    setBusy(true);
    setError(undefined);
    setInfoNotice(undefined);
    try {
      await task();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  }

  function hydrate(next: EditorWorkspace, forceReset = false) {
    const first = !ws();
    if (next.file?.incoming !== ws()?.file?.incoming) setFileSourceTag("default");
    if (first || forceReset || (!dirtyFile() && fileSourceTag() === "default")) {
      setFileText(next.file?.draft ?? next.file?.saved ?? "");
      setFileSourceTag("default");
    }
    if (first || forceReset || !dirtyPicoRules()) {
      setPicoRules(structuredClone(next.picoRules.draft ?? next.picoRules.saved));
    }
    if (first || forceReset || !dirtyLegacyRules()) {
      setLegacyRulesText(next.legacyRules?.draft ?? next.legacyRules?.saved ?? "");
    }
    if (first || forceReset || !dirtyMerge()) {
      setMergeText(next.merge.draft ?? next.merge.saved ?? "");
    }
    if (first || forceReset || !dirtyProxiesSeq()) {
      setProxiesSeqText(next.proxiesSeq?.draft ?? next.proxiesSeq?.saved ?? "");
    }
    if (first || forceReset || !dirtyGroupsSeq()) {
      setGroupsSeqText(next.groupsSeq?.draft ?? next.groupsSeq?.saved ?? "");
    }
    if (first || forceReset || !dirtyScript()) {
      setScriptText(next.script.draft ?? next.script.saved ?? "");
    }
    if (!sampleUid() && next.profileTargets.length > 0) {
      const active = next.profileTargets.find((p) => p.active);
      setSampleUid(active?.uid ?? next.profileTargets[0].uid);
    }
    if (
      !props.prefillRule &&
      next.commonTargets.length > 0 &&
      !next.commonTargets.includes(ruleTarget())
    ) {
      setRuleTarget(next.commonTargets[0]);
    }
    setWs(next);
  }

  function load(forceReset = false) {
    void run(async () => {
      const next = await readProfileWorkspace(props.scope, uid);
      hydrate(next, forceReset);
      setPreview(undefined);
      setSelectedPreviewUid(null);
      setScriptTest(undefined);
      await reloadProfiles();
    });
  }

  onMount(() => {
    if (isProfile && uid) {
      let disposed = false;
      const session = { uid, session: makeLocalId() };
      const ready = setProfileEditing(session, true);
      void ready
        .then(() => {
          if (!disposed) load(true);
        })
        .catch(setError);
      onCleanup(() => {
        disposed = true;
        void ready.then(() => setProfileEditing(session, false)).catch(() => reloadProfiles());
      });
    } else {
      load(true);
    }
  });

  // A background download can change the version while the user is reading.
  // Refresh only a pristine workspace, preserving edits and preview tokens.
  createEffect(
    on(
      () => currentItem()?.version,
      () => {
        if (
          currentItem()?.deferred &&
          stale() &&
          !busy() &&
          !anyDirty() &&
          !preview() &&
          !effectiveView() &&
          fileSourceTag() === "default"
        ) {
          load();
        }
      },
    ),
  );

  // Invalidate script test output when script text changes
  createEffect(() => {
    scriptText();
    sampleUid();
    setScriptTest(undefined);
  });

  async function persistDoc(kind: EditorDocKind, clear = false) {
    const w = ws();
    if (!w) return w;
    let body: string | null = null;
    let rules: PicoRule[] | null = null;
    if (!clear) {
      switch (kind) {
        case "file":
          body = fileText();
          break;
        case "picoRules":
          rules = picoRules();
          break;
        case "legacyRules":
          body = legacyRulesText();
          break;
        case "merge":
          body = mergeText();
          break;
        case "proxiesSeq":
          body = proxiesSeqText();
          break;
        case "groupsSeq":
          body = groupsSeqText();
          break;
        case "script":
          body = scriptText();
          break;
      }
    }
    const next = await saveProfileWorkspaceDraft(props.scope, uid, w.version, kind, body, rules);
    // Clearing a draft changes the baseline. Reset only its own document.
    if (clear) {
      switch (kind) {
        case "file":
          setFileText(next.file?.saved ?? "");
          break;
        case "picoRules":
          setPicoRules(next.picoRules.saved);
          break;
        case "legacyRules":
          setLegacyRulesText(next.legacyRules?.saved ?? "");
          break;
        case "merge":
          setMergeText(next.merge.saved);
          break;
        case "proxiesSeq":
          setProxiesSeqText(next.proxiesSeq?.saved ?? "");
          break;
        case "groupsSeq":
          setGroupsSeqText(next.groupsSeq?.saved ?? "");
          break;
        case "script":
          setScriptText(next.script.saved);
          break;
      }
    }
    setWs(next);
    return next;
  }

  async function saveDirtyTabs(onlyCurrentTab = false) {
    const tabsToSave: EditorTab[] = onlyCurrentTab ? [tab()] : availableTabs;
    if (tabsToSave.includes("rules") && ruleFormOpen() && !commitRuleForm()) {
      setAskClose(false);
      setTab("rules");
      throw "invalid_rule";
    }
    for (const which of tabsToSave) {
      if (which === "file" && dirtyFile()) await persistDoc("file");
      if (which === "rules") {
        if (dirtyPicoRules()) await persistDoc("picoRules");
        if (dirtyLegacyRules()) await persistDoc("legacyRules");
      }
      if (which === "merge") {
        if (dirtyMerge()) await persistDoc("merge");
        if (dirtyProxiesSeq()) await persistDoc("proxiesSeq");
        if (dirtyGroupsSeq()) await persistDoc("groupsSeq");
      }
      if (which === "script" && dirtyScript()) await persistDoc("script");
    }
    const latest = await readProfileWorkspace(props.scope, uid);
    hydrate(latest);
    await reloadProfiles();
  }

  function clearDraftOnCurrentTab() {
    void run(async () => {
      const which = tab();
      if (which === "file") {
        await persistDoc("file", true);
        setFileSourceTag("default");
      }
      if (which === "rules") {
        if (ws()?.picoRules.draft != null) await persistDoc("picoRules", true);
        if (ws()?.legacyRules?.draft != null) await persistDoc("legacyRules", true);
      }
      if (which === "merge") {
        if (ws()?.merge.draft != null) await persistDoc("merge", true);
        if (ws()?.proxiesSeq?.draft != null) await persistDoc("proxiesSeq", true);
        if (ws()?.groupsSeq?.draft != null) await persistDoc("groupsSeq", true);
      }
      if (which === "script") await persistDoc("script", true);
      const latest = await readProfileWorkspace(props.scope, uid);
      hydrate(latest);
      await reloadProfiles();
    });
  }

  function buildPayload(): EditorPayload {
    const w = ws();
    const payload: EditorPayload = {};
    if (!w) return payload;
    if (isProfile && w.file) {
      if (w.file.incoming != null && !conflictingFile()) {
        payload.file = w.file.incoming;
      } else {
        if (w.file.incoming != null && !["incoming", "kept"].includes(fileSourceTag())) {
          setTab("file");
          throw "choose_conflict";
        }
        if (fileText() !== w.file.saved || w.file.incoming != null || w.file.draft != null) {
          payload.file = fileText();
        }
      }
    }
    if (!sameRules(picoRules(), w.picoRules.saved) || w.picoRules.draft != null) {
      payload.picoRules = picoRules();
    }
    if (
      isProfile &&
      (legacyRulesText() !== (w.legacyRules?.saved ?? "") || w.legacyRules?.draft != null)
    ) {
      payload.legacyRules = legacyRulesText();
    }
    if (mergeText() !== w.merge.saved || w.merge.draft != null) {
      payload.merge = mergeText();
    }
    if (
      isProfile &&
      (proxiesSeqText() !== (w.proxiesSeq?.saved ?? "") || w.proxiesSeq?.draft != null)
    ) {
      payload.proxiesSeq = proxiesSeqText();
    }
    if (isProfile && (groupsSeqText() !== (w.groupsSeq?.saved ?? "") || w.groupsSeq?.draft != null)) {
      payload.groupsSeq = groupsSeqText();
    }
    if (scriptText() !== w.script.saved || w.script.draft != null) {
      payload.script = scriptText();
    }
    return payload;
  }

  function runPreview() {
    void run(async () => {
      const w = ws();
      if (!w) return;
      if (ruleFormOpen() && !commitRuleForm()) {
        setTab("rules");
        throw "invalid_rule";
      }
      const result = await previewProfileWorkspace(props.scope, uid, w.version, buildPayload());
      setPreview(result);
      const firstFail = result.targets.find((item) => !item.ok);
      setSelectedPreviewUid(firstFail?.uid ?? result.targets[0]?.uid ?? null);
    });
  }

  function runApply() {
    void run(async () => {
      const p = preview();
      if (!p || !p.canApply || !p.previewToken) return;
      const partial = await confirmWorkspacePreview(p.previewToken);
      props.done(partial);
    });
  }

  function handleClose() {
    if (busy()) return;
    if (askClose()) {
      setAskClose(false);
    } else if (authDialogOpen()) {
      setAuthDialogOpen(false);
    } else if (effectiveView()) {
      setEffectiveView(undefined);
    } else if (preview()) {
      setPreview(undefined);
      setSelectedPreviewUid(null);
    } else if (anyDirty()) {
      setAskClose(true);
    } else {
      props.close();
    }
  }

  function openRuleForm(existing?: PicoRule) {
    if (existing) {
      setEditingRuleId(existing.id);
      setRulePos(existing.position);
      setRuleType(existing.ruleType);
      setRuleValue(existing.value);
      setRuleTarget(existing.target);
      setRuleNoResolve(existing.noResolve);
    } else {
      setEditingRuleId(null);
      setRulePos("top");
      setRuleType("DOMAIN-SUFFIX");
      setRuleValue("");
      const targets = ws()?.commonTargets ?? [];
      setRuleTarget(targets.includes("DIRECT") ? "DIRECT" : (targets[0] ?? "DIRECT"));
      setRuleNoResolve(false);
    }
    setRuleFormOpen(true);
  }

  function commitRuleForm() {
    const draftRule = {
      ruleType: ruleType().trim().toUpperCase(),
      value: ruleValue().trim(),
      target: ruleTarget().trim(),
    };
    if (!isValidPicoRuleDraft(draftRule)) {
      setError("invalid_rule");
      return false;
    }
    setError(undefined);
    const id = editingRuleId();
    const nextEntry: PicoRule = {
      id: id ?? "r_" + makeLocalId(),
      position: rulePos(),
      ruleType: draftRule.ruleType,
      value: draftRule.value,
      target: draftRule.target,
      noResolve: supportsNoResolve(draftRule.ruleType) ? ruleNoResolve() : false,
      enabled: true,
    };
    setPicoRules((prev) =>
      id
        ? prev.map((r) => (r.id === id ? { ...nextEntry, enabled: r.enabled } : r))
        : [...prev, nextEntry],
    );
    setRuleFormOpen(false);
    setEditingRuleId(null);
    setRuleValue("");
    setRuleSearch("");
    return true;
  }

  const filteredRules = createMemo(() => {
    const q = ruleSearch().trim().toLowerCase();
    return picoRules().filter(
      (r) =>
        !q ||
        r.ruleType.toLowerCase().includes(q) ||
        r.value.toLowerCase().includes(q) ||
        r.target.toLowerCase().includes(q),
    );
  });

  const missingProfilesForTarget = (target: string) => {
    const w = ws();
    if (!w) return [];
    return w.profileTargets
      .filter((p) => !p.validTargets.includes(target))
      .map((p) => {
        const match = profiles()?.find((item) => item.uid === p.uid);
        return match ? displayName(match) : p.name;
      });
  };

  const incomingDiff = createMemo(() => {
    const file = ws()?.file;
    if (!file?.incoming) return [];
    return computeSimpleLineDiff(file.draft ?? file.saved, file.incoming, 120);
  });

  // Script authorization helpers
  const scriptModifiedFromSaved = () => {
    const w = ws();
    if (!w) return false;
    return scriptText() !== w.script.saved;
  };
  const scriptNeedsSaveBeforeAuth = () => {
    const w = ws();
    if (!w) return false;
    return dirtyScript() && scriptText() !== (w.script.draft ?? w.script.saved);
  };
  const scriptIsAuthorized = () => {
    const w = ws();
    if (!w) return false;
    if (dirtyScript()) return false;
    return w.script.activeAuthorized;
  };

  async function authorizeCurrentScript() {
    await run(async () => {
      let currentWs = ws();
      if (!currentWs) return;
      if (
        scriptNeedsSaveBeforeAuth() ||
        (scriptModifiedFromSaved() && currentWs.script.draft == null)
      ) {
        currentWs = (await persistDoc("script")) ?? currentWs;
      }
      const digest = currentWs.script.activeDigest;
      if (!digest) {
        setAuthDialogOpen(false);
        return;
      }
      await authorizeProfileScript({ uid, version: currentWs.version }, props.scope, digest);
      setAuthDialogOpen(false);
      const refreshed = await readProfileWorkspace(props.scope, uid);
      hydrate(refreshed);
      await reloadProfiles();
      setInfoNotice(t("profiles.authorized"));
    });
  }

  async function revokeCurrentScript(scopeOverride?: string, digestOverride?: string, targetUid = uid) {
    await run(async () => {
      const targetScope = (scopeOverride as EditorScope) ?? props.scope;
      await revokeProfileScriptAuthorization(
        targetScope,
        targetScope === "global" ? null : targetUid,
        digestOverride ?? null,
      );
      const refreshed = await readProfileWorkspace(props.scope, uid);
      hydrate(refreshed);
      setPreview(undefined);
      setEffectiveView(undefined);
      setScriptTest(undefined);
      await reloadProfiles();
      setInfoNotice(t("profiles.authRevoked"));
    });
  }

  function runScriptTest() {
    void run(async () => {
      const target = isProfile ? uid : sampleUid();
      if (!target) return;
      const res = await testProfileWorkspaceScript(props.scope, uid, target, scriptText());
      setScriptTest(res);
    });
  }

  const selectedTargetPreview = createMemo(() => {
    const p = preview();
    if (!p) return undefined;
    const id = selectedPreviewUid();
    return p.targets.find((item) => item.uid === id) ?? p.targets[0];
  });

  const canRunApply = () => {
    const p = preview();
    return Boolean(
      p && p.canApply && p.previewToken && !busy() && !stale() && !privacyMode() && !coreStatus()?.busy,
    );
  };

  return (
    <Sheet
      wide
      title={isProfile ? t("nav.profiles") : t("profiles.globalTitle")}
      subtitle={subtitle()}
      close={handleClose}
      headerRight={
        <>
          <Show when={isProfile && uid && !preview() && !askClose()}>
            <button
              class="pico-btn"
              disabled={busy()}
              onClick={() => {
                if (effectiveView()) {
                  setEffectiveView(undefined);
                  return;
                }
                if (!uid) return;
                void run(async () => {
                  setEffectiveView(await previewRuntimeConfig(uid, false));
                });
              }}
            >
              {effectiveView() ? t("profiles.backToEditor") : t("profiles.viewEffective")}
            </button>
          </Show>
          <button class="pico-btn" disabled={busy()} onClick={handleClose}>
            {t("bucket.close")}
          </button>
        </>
      }
      footer={
        <Show
          when={!askClose()}
          fallback={
            <>
              <button class="pico-btn" onClick={() => setAskClose(false)}>
                {t("profiles.continue")}
              </button>
              <button class="pico-btn" disabled={busy()} data-danger="true" onClick={props.close}>
                {t("profiles.discard")}
              </button>
              <button
                class="pico-btn"
                disabled={busy() || stale()}
                data-primary="true"
                onClick={() =>
                  void run(async () => {
                    await saveDirtyTabs(false);
                    props.close();
                  })
                }
              >
                {t("profiles.draft")}
              </button>
            </>
          }
        >
          <Show when={ws() && !preview() && !effectiveView()}>
            <button
              class="pico-btn"
              disabled={busy() || !dirtyTab(tab()) || stale()}
              onClick={() => void run(() => saveDirtyTabs(true))}
            >
              {t("profiles.draft")}
            </button>
            <Show when={hasSavedDraftOnTab(tab()) && !dirtyTab(tab())}>
              <button class="pico-btn" disabled={busy() || stale()} onClick={clearDraftOnCurrentTab}>
                {t("profiles.clearDraft")}
              </button>
            </Show>
            <Show when={isProfile && tab() === "file"}>
              <button
                class="pico-btn"
                disabled={busy() || stale() || privacyMode()}
                onClick={() =>
                  void run(async () => {
                    const newUid = await copyProfileLocal(uid!, ws()!.version, fileText());
                    props.done(false, newUid);
                  })
                }
              >
                {t("profiles.asLocal")}
              </button>
            </Show>
          </Show>

          <div class="ml-auto flex items-center gap-2">
            <Show when={preview()}>
              <button
                class="pico-btn"
                disabled={busy()}
                onClick={() => {
                  setPreview(undefined);
                  setSelectedPreviewUid(null);
                }}
              >
                {t("profiles.backToEditor")}
              </button>
            </Show>
            <Show when={!effectiveView() && !preview()}>
              <button
                class="pico-btn"
                data-primary="true"
                disabled={!ws() || busy() || stale() || privacyMode()}
                onClick={runPreview}
              >
                {t("profiles.changes")}
              </button>
            </Show>
            <Show when={preview()}>
              <button class="pico-btn" data-primary="true" disabled={!canRunApply()} onClick={runApply}>
                {t("time.apply")}
              </button>
            </Show>
          </div>
        </Show>
      }
    >
      <Show when={error()}>
        <p class="pico-error" role="alert">
          {profileError(error())}
        </p>
      </Show>
      <Show when={!askClose()} fallback={<p>{t("profiles.dirty")}</p>}>
        <Show
          when={!privacyMode()}
          fallback={
            <div class="py-12 text-center space-y-2">
              <p class="font-medium">{t("profiles.private")}</p>
              <Show when={anyDirty()}>
                <p class="text-control text-[var(--label-secondary)]">
                  {t("profiles.privateUnsavedPreserved")}
                </p>
              </Show>
            </div>
          }
        >
          <Show when={ws()} fallback={<p>{t("profile.loading")}</p>}>
            {(w) => (
              <div class="pico-stack">
                <Show when={stale()}>
                  <div class="pico-note">
                    <span>{t("profiles.stale")}</span>
                    <button
                      class="pico-btn"
                      onClick={() => {
                        setAskClose(false);
                        load(false);
                      }}
                    >
                      {t("profiles.refresh")}
                    </button>
                  </div>
                </Show>

                <Show when={!stale() && !preview() && w().file?.incoming && !conflictingFile()}>
                  <div class="pico-note">{t("profiles.deferred")}</div>
                </Show>
                <Show when={infoNotice()}>{(msg) => <div class="pico-note">{msg()}</div>}</Show>

                {/* Effective Config Quick View */}
                <Show when={effectiveView()}>
                  {(eff) => (
                    <Preview
                      item={currentItem()}
                      value={eff()}
                      busy={busy()}
                      authorize={(s, digest) =>
                        void run(async () => {
                          await authorizeProfileScript({ uid, version: w().version }, s, digest);
                          await reloadProfiles();
                          setEffectiveView(await previewRuntimeConfig(uid!, false));
                        })
                      }
                      revoke={(s, digest) => void revokeCurrentScript(s, digest)}
                    />
                  )}
                </Show>

                {/* Multi-Target / Single-Target Change Preview */}
                <Show when={!effectiveView() && preview()}>
                  {(p) => (
                    <div class="pico-stack">
                      <Show
                        when={p().targets.length > 0}
                        fallback={<div class="pico-note">{t("profiles.globalNeedProfile")}</div>}
                      >
                        <p class="text-control text-[var(--label-secondary)]">
                          {p().applyLive ? t("profiles.applyLive") : t("profiles.onlySaved")}
                        </p>

                        {/* Global Impact List */}
                        <Show when={props.scope === "global"}>
                          <div class="macos-card pico-list-group">
                            <For each={p().targets}>
                              {(target) => {
                                const profileObj = () =>
                                  profiles()?.find((item) => item.uid === target.uid);
                                const label = () =>
                                  profileObj() ? displayName(profileObj()!) : target.name;
                                const activeSel = () => selectedTargetPreview()?.uid === target.uid;
                                return (
                                  <button
                                    type="button"
                                    class="pico-list-row"
                                    disabled={busy()}
                                    style={{
                                      background: activeSel() ? "var(--accent-soft)" : undefined,
                                    }}
                                    onClick={() => setSelectedPreviewUid(target.uid)}
                                  >
                                    <span class="flex items-center gap-2 min-w-0">
                                      <Show when={target.active}>
                                        <CheckIcon class="size-3.5 text-[var(--accent)] shrink-0" />
                                      </Show>
                                      <span class="truncate font-medium">{label()}</span>
                                    </span>
                                    <span class="flex items-center gap-2 shrink-0 text-control tabular-nums">
                                      <Show when={target.ok && target.preview?.diff}>
                                        {(d) => (
                                          <span class="text-[var(--label-secondary)]">
                                            {t("profiles.rules")} +{d().rulesAdded.length}/−
                                            {d().rulesRemoved.length}
                                          </span>
                                        )}
                                      </Show>
                                      <span
                                        style={{
                                          color: target.ok
                                            ? "var(--status-ok)"
                                            : "var(--status-danger)",
                                        }}
                                      >
                                        {target.ok
                                          ? t("profiles.previewOk")
                                          : profileError(target.error ?? "failed")}
                                      </span>
                                    </span>
                                  </button>
                                );
                              }}
                            </For>
                          </div>
                        </Show>

                        {/* Detailed Target Preview */}
                        <Show when={selectedTargetPreview()}>
                          {(target) => (
                            <Show
                              when={target().preview}
                              fallback={
                                <p class="pico-error" role="alert">
                                  {profileError(target().error ?? "failed")}
                                </p>
                              }
                            >
                              {(detail) => (
                                <Preview
                                  item={profiles()?.find((x) => x.uid === target().uid)}
                                  value={detail()}
                                  busy={busy()}
                                  authorize={(s, digest) =>
                                    void run(async () => {
                                      const targetId = target().uid;
                                      // Persist script draft first if authorizing unsaved script
                                      let latestWs = w();
                                      if (s === props.scope && dirtyScript()) {
                                        latestWs = (await persistDoc("script")) ?? latestWs;
                                      }
                                      const useGlobalVersion =
                                        s === "global" && props.scope === "global";
                                      await authorizeProfileScript(
                                        {
                                          uid: useGlobalVersion ? null : targetId,
                                          version:
                                            s === props.scope
                                              ? latestWs.version
                                              : (profiles()?.find((x) => x.uid === targetId)?.version ??
                                                latestWs.version),
                                        },
                                        s,
                                        digest,
                                      );
                                      await reloadProfiles();
                                      const refreshed = await readProfileWorkspace(props.scope, uid);
                                      hydrate(refreshed);
                                      const nextPrev = await previewProfileWorkspace(
                                        props.scope,
                                        uid,
                                        refreshed.version,
                                        buildPayload(),
                                      );
                                      setPreview(nextPrev);
                                    })
                                  }
                                  comparison="saved"
                                  revoke={(s, digest) =>
                                    void revokeCurrentScript(s, digest, target().uid)
                                  }
                                />
                              )}
                            </Show>
                          )}
                        </Show>
                      </Show>
                    </div>
                  )}
                </Show>

                {/* Main Tabbed Editor */}
                <Show when={!effectiveView() && !preview()}>
                  <div class="macos-segmented w-full" role="tablist">
                    <For each={availableTabs}>
                      {(tabId) => (
                        <button
                          type="button"
                          role="tab"
                          disabled={busy()}
                          aria-selected={tab() === tabId}
                          data-active={tab() === tabId}
                          class="macos-segmented-btn flex-1 text-center"
                          onClick={() => {
                            setTab(tabId);
                            setAuthDialogOpen(false);
                            setError(undefined);
                          }}
                        >
                          <span class="pico-editor-tab-label">
                            {t(`profiles.tab.${tabId}`)}
                            <Show when={dirtyTab(tabId) || hasSavedDraftOnTab(tabId)}>
                              <span
                                class="pico-dot"
                                classList={{ "pico-dot-active": dirtyTab(tabId) }}
                                title={t(dirtyTab(tabId) ? "profiles.dirty" : "core.draft")}
                              >
                                <span class="sr-only">
                                  {t(dirtyTab(tabId) ? "profiles.dirty" : "core.draft")}
                                </span>
                              </span>
                            </Show>
                          </span>
                        </button>
                      )}
                    </For>
                  </div>

                  <p class="pico-guide">{t(`profiles.guide.${tab()}`)}</p>
                  {/* TAB 1: FILE (Single-Profile Only) */}
                  <Show when={tab() === "file" && isProfile && w().file}>
                    {(fileDoc) => (
                      <div class="pico-stack">
                        <div class="flex items-center flex-wrap gap-2">
                          <button
                            class="pico-btn"
                            disabled={busy()}
                            onClick={() => {
                              setFileText(fileDoc().baseline ?? fileDoc().saved);
                              setFileSourceTag("restored");
                            }}
                          >
                            {t("profiles.restore")}
                          </button>
                          <Show when={conflictingFile() && fileDoc().incoming}>
                            {(incoming) => (
                              <>
                                <strong style={{ color: "var(--status-warn)" }}>
                                  {t("profiles.incoming")}
                                </strong>
                                <button
                                  class="pico-btn"
                                  data-active={fileSourceTag() === "incoming"}
                                  disabled={busy()}
                                  onClick={() => {
                                    setFileText(incoming());
                                    setFileSourceTag("incoming");
                                  }}
                                >
                                  {t("profiles.use")}
                                </button>
                                <button
                                  class="pico-btn"
                                  data-active={fileSourceTag() === "kept"}
                                  disabled={busy()}
                                  onClick={() => {
                                    if (
                                      fileSourceTag() === "incoming" ||
                                      fileSourceTag() === "restored"
                                    ) {
                                      setFileText(fileDoc().draft ?? fileDoc().saved);
                                    }
                                    setFileSourceTag("kept");
                                  }}
                                >
                                  {t("profiles.keep")}
                                </button>
                              </>
                            )}
                          </Show>
                          <Show when={fileSourceTag() !== "default"}>
                            <span class="text-control text-[var(--accent)]">
                              {fileSourceTag() === "incoming"
                                ? t("profiles.loadedIncoming")
                                : fileSourceTag() === "kept"
                                  ? t("profiles.loadedLocal")
                                  : t("profiles.loadedBaseline")}
                            </span>
                          </Show>
                        </div>

                        <Show when={conflictingFile() && fileDoc().incoming}>
                          <p class="pico-guide">{t("profiles.conflict")}</p>
                          <div class="macos-card preview-list">
                            <Show when={incomingDiff().length > 0}>
                              <details open>
                                <summary>
                                  <ChevronRightIcon />
                                  {t("profiles.conflictDiff")}
                                </summary>
                                <div class="preview-content">
                                  <pre>
                                    {incomingDiff()
                                      .map((item) => (item.kind === "add" ? "+ " : "− ") + item.text)
                                      .join("\n")}
                                  </pre>
                                </div>
                              </details>
                            </Show>
                            <details>
                              <summary>
                                <ChevronRightIcon />
                                {t("profiles.remoteFile")}
                              </summary>
                              <div class="preview-content">
                                <pre>{fileDoc().incoming}</pre>
                              </div>
                            </details>
                          </div>
                        </Show>

                        <div class="macos-card preview-list">
                          <details>
                            <summary>
                              <ChevronRightIcon />
                              {t("profiles.baseline")}
                            </summary>
                            <div class="preview-content">
                              <pre>{fileDoc().baseline ?? fileDoc().saved}</pre>
                            </div>
                          </details>
                        </div>

                        <CodeEditor
                          lang="yaml"
                          text={fileText()}
                          change={setFileText}
                          locked={busy()}
                          ariaLabel={t("profiles.tab.file")}
                        />
                      </div>
                    )}
                  </Show>

                  {/* TAB 2: RULES (Single-Profile & Global) */}
                  <Show when={tab() === "rules"}>
                    <div class="pico-stack">
                      <div class="flex items-center gap-2 flex-wrap">
                        <div class="macos-input flex-1 min-w-[180px] flex items-center gap-1.5 px-2 h-8">
                          <SearchIcon class="size-3.5 shrink-0 text-[var(--label-secondary)]" />
                          <input
                            type="text"
                            class="flex-1 min-w-0 bg-transparent outline-none text-body"
                            aria-label={t("profiles.searchRules")}
                            placeholder={t("profiles.searchRules")}
                            value={ruleSearch()}
                            onInput={(e) => setRuleSearch(e.currentTarget.value)}
                          />
                          <Show when={ruleSearch()}>
                            <button
                              type="button"
                              class="macos-icon-btn !w-5 !h-5"
                              aria-label={t("proxies.clear")}
                              onClick={() => setRuleSearch("")}
                            >
                              <CloseIcon class="size-3" />
                            </button>
                          </Show>
                        </div>
                        <button
                          type="button"
                          class="pico-btn"
                          disabled={busy() || ruleFormOpen()}
                          onClick={() => openRuleForm()}
                        >
                          <PlusIcon class="size-3.5" />
                          {t("profiles.addRule")}
                        </button>
                      </div>

                      {/* Inline Add / Edit Rule Form */}
                      <Show when={ruleFormOpen()}>
                        <form
                          class="macos-card p-3 space-y-2.5"
                          onSubmit={(e) => {
                            e.preventDefault();
                            commitRuleForm();
                          }}
                        >
                          <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-2">
                            <label class="space-y-1 text-control">
                              <span class="block text-[var(--label-secondary)]">
                                {t("profiles.rulePosition")}
                              </span>
                              <select
                                class="macos-input w-full"
                                value={rulePos()}
                                onChange={(e) => setRulePos(e.currentTarget.value as RulePosition)}
                              >
                                <option value="top">{t("profiles.posTop")}</option>
                                <option value="beforeMatch">{t("profiles.posBeforeMatch")}</option>
                              </select>
                            </label>
                            <label class="space-y-1 text-control">
                              <span class="block text-[var(--label-secondary)]">
                                {t("profiles.ruleType")}
                              </span>
                              <select
                                class="macos-input w-full"
                                value={ruleType()}
                                onChange={(e) => setRuleType(e.currentTarget.value)}
                              >
                                <For each={COMMON_RULE_TYPES}>
                                  {(kind) => <option value={kind}>{kind}</option>}
                                </For>
                              </select>
                            </label>
                            <label class="space-y-1 text-control">
                              <span class="block text-[var(--label-secondary)]">
                                {t("profiles.ruleValue")}
                              </span>
                              <input
                                type="text"
                                class="macos-input w-full"
                                autocomplete="off"
                                spellcheck={false}
                                placeholder="example.org"
                                value={ruleValue()}
                                onInput={(e) => setRuleValue(e.currentTarget.value)}
                              />
                            </label>
                            <label class="space-y-1 text-control">
                              <span class="block text-[var(--label-secondary)]">
                                {t("profiles.ruleTarget")}
                              </span>
                              <select
                                class="macos-input w-full"
                                value={ruleTarget()}
                                onChange={(e) => setRuleTarget(e.currentTarget.value)}
                              >
                                <For each={w().commonTargets}>
                                  {(target) => <option value={target}>{target}</option>}
                                </For>
                              </select>
                            </label>
                          </div>

                          <div class="flex items-center justify-between gap-2 flex-wrap pt-1">
                            <Show when={supportsNoResolve(ruleType())} fallback={<span />}>
                              <label class="inline-flex items-center gap-1.5 text-control cursor-pointer">
                                <input
                                  type="checkbox"
                                  checked={ruleNoResolve()}
                                  onChange={(e) => setRuleNoResolve(e.currentTarget.checked)}
                                />
                                <span>no-resolve</span>
                              </label>
                            </Show>
                            <div class="flex items-center gap-2">
                              <button
                                type="button"
                                class="pico-btn"
                                onClick={() => {
                                  setRuleFormOpen(false);
                                  setEditingRuleId(null);
                                  setError(undefined);
                                }}
                              >
                                {t("time.cancel")}
                              </button>
                              <button type="submit" class="pico-btn" data-primary="true">
                                {editingRuleId() ? t("profiles.save") : t("profiles.addRule")}
                              </button>
                            </div>
                          </div>
                        </form>
                      </Show>

                      {/* Pico Rules Table */}
                      <div class="macos-card overflow-x-auto">
                        <Show
                          when={filteredRules().length > 0}
                          fallback={
                            <div class="pico-empty-rules" data-compact={ruleFormOpen()}>
                              <RouteIcon class="size-8 text-[var(--accent)]" />
                              <strong>
                                {picoRules().length === 0
                                  ? t("profiles.noPicoRules")
                                  : t("profiles.noMatchingRules")}
                              </strong>
                              <Show when={!picoRules().length && !ruleFormOpen()}>
                                <p>{t("profiles.emptyRules")}</p>
                              </Show>
                            </div>
                          }
                        >
                          <table class="pico-rules-table">
                            <thead>
                              <tr>
                                <th class="w-10" />
                                <th>{t("profiles.rulePosition")}</th>
                                <th>{t("profiles.ruleType")}</th>
                                <th>{t("profiles.ruleValue")}</th>
                                <th>{t("profiles.ruleTarget")}</th>
                                <th class="text-right">{t("profiles.ruleActions")}</th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={filteredRules()}>
                                {(rule) => {
                                  const actualIndex = () =>
                                    picoRules().findIndex((r) => r.id === rule.id);
                                  const missing = () =>
                                    rule.enabled ? missingProfilesForTarget(rule.target) : [];
                                  return (
                                    <tr class={!rule.enabled ? "opacity-55" : ""}>
                                      <td>
                                        <button
                                          type="button"
                                          role="switch"
                                          disabled={busy() || ruleFormOpen()}
                                          aria-checked={rule.enabled}
                                          aria-label={t("profiles.toggleRule")}
                                          class="macos-switch scale-75"
                                          onClick={() =>
                                            setPicoRules((prev) =>
                                              prev.map((r) =>
                                                r.id === rule.id ? { ...r, enabled: !r.enabled } : r,
                                              ),
                                            )
                                          }
                                        >
                                          <span class="macos-switch-thumb" />
                                        </button>
                                      </td>
                                      <td class="whitespace-nowrap">
                                        {rule.position === "top"
                                          ? t("profiles.posTop")
                                          : t("profiles.posBeforeMatch")}
                                      </td>
                                      <td class="font-mono whitespace-nowrap">{rule.ruleType}</td>
                                      <td class="font-mono">
                                        {maskRule(`${rule.ruleType},${rule.value}`).slice(
                                          rule.ruleType.length + 1,
                                        )}
                                        <Show when={rule.noResolve && supportsNoResolve(rule.ruleType)}>
                                          <span class="ml-1 text-control text-[var(--label-secondary)]">
                                            no-resolve
                                          </span>
                                        </Show>
                                      </td>
                                      <td>
                                        <span class="font-mono">{rule.target}</span>
                                        <Show when={missing().length > 0}>
                                          <span
                                            class="block text-control"
                                            style={{ color: "var(--status-danger)" }}
                                          >
                                            {t("profiles.missingOnProfiles").replace(
                                              "{names}",
                                              missing().join(", "),
                                            )}
                                          </span>
                                        </Show>
                                      </td>
                                      <td>
                                        <div class="flex items-center justify-end gap-1">
                                          <button
                                            type="button"
                                            class="macos-icon-btn"
                                            title={t("profiles.moveUp")}
                                            aria-label={t("profiles.moveUp")}
                                            disabled={busy() || ruleFormOpen() || actualIndex() <= 0}
                                            onClick={() =>
                                              setPicoRules((prev) =>
                                                reorderList(prev, actualIndex(), actualIndex() - 1),
                                              )
                                            }
                                          >
                                            <SystemIcon kind="up" class="size-3.5" />
                                          </button>
                                          <button
                                            type="button"
                                            class="macos-icon-btn"
                                            title={t("profiles.moveDown")}
                                            aria-label={t("profiles.moveDown")}
                                            disabled={
                                              busy() ||
                                              ruleFormOpen() ||
                                              actualIndex() >= picoRules().length - 1
                                            }
                                            onClick={() =>
                                              setPicoRules((prev) =>
                                                reorderList(prev, actualIndex(), actualIndex() + 1),
                                              )
                                            }
                                          >
                                            <SystemIcon kind="down" class="size-3.5" />
                                          </button>
                                          <button
                                            type="button"
                                            class="pico-btn !h-6 !px-2"
                                            disabled={busy() || ruleFormOpen()}
                                            onClick={() => openRuleForm(rule)}
                                          >
                                            {t("profiles.edit")}
                                          </button>
                                          <button
                                            type="button"
                                            class="macos-icon-btn"
                                            title={t("profiles.delete")}
                                            aria-label={t("profiles.delete")}
                                            disabled={busy() || ruleFormOpen()}
                                            onClick={() =>
                                              setPicoRules((prev) =>
                                                prev.filter((r) => r.id !== rule.id),
                                              )
                                            }
                                          >
                                            <TrashIcon class="size-3.5" />
                                          </button>
                                        </div>
                                      </td>
                                    </tr>
                                  );
                                }}
                              </For>
                            </tbody>
                          </table>
                        </Show>
                      </div>

                      {/* Legacy Rules (prepend / append / delete) for Single-Profile */}
                      <Show when={isProfile && w().legacyRules}>
                        <div class="macos-card preview-list">
                          <details open={Boolean(legacyRulesText().trim())}>
                            <summary>
                              <ChevronRightIcon />
                              {t("profiles.legacyRules")}
                            </summary>
                            <div class="preview-content">
                              <CodeEditor
                                lang="yaml"
                                height="22vh"
                                text={legacyRulesText()}
                                change={setLegacyRulesText}
                                locked={busy()}
                                ariaLabel={t("profiles.legacyRules")}
                              />
                            </div>
                          </details>
                        </div>
                      </Show>
                    </div>
                  </Show>

                  {/* TAB 3: MERGE / CONFIG OVERRIDE */}
                  <Show when={tab() === "merge"}>
                    <div class="pico-stack">
                      <CodeEditor
                        lang="yaml"
                        text={mergeText()}
                        change={setMergeText}
                        locked={busy()}
                        ariaLabel={t("profiles.tab.merge")}
                      />
                      <Show when={isProfile && w().proxiesSeq && w().groupsSeq}>
                        <div class="macos-card preview-list">
                          <details open={Boolean(proxiesSeqText().trim() || groupsSeqText().trim())}>
                            <summary>
                              <ChevronRightIcon />
                              {t("profiles.advancedSequences")}
                            </summary>
                            <div class="preview-content">
                              <div class="space-y-1.5">
                                <span class="block text-control font-medium text-[var(--label-secondary)]">
                                  {t("profiles.proxiesSeq")}
                                </span>
                                <CodeEditor
                                  lang="yaml"
                                  height="20vh"
                                  text={proxiesSeqText()}
                                  change={setProxiesSeqText}
                                  locked={busy()}
                                  ariaLabel={t("profiles.proxiesSeq")}
                                />
                              </div>
                              <div class="space-y-1.5">
                                <span class="block text-control font-medium text-[var(--label-secondary)]">
                                  {t("profiles.groupsSeq")}
                                </span>
                                <CodeEditor
                                  lang="yaml"
                                  height="20vh"
                                  text={groupsSeqText()}
                                  change={setGroupsSeqText}
                                  locked={busy()}
                                  ariaLabel={t("profiles.groupsSeq")}
                                />
                              </div>
                            </div>
                          </details>
                        </div>
                      </Show>
                    </div>
                  </Show>

                  {/* TAB 4: SCRIPT */}
                  <Show when={tab() === "script"}>
                    <div class="pico-stack">
                      <div class="flex items-center justify-between gap-2 flex-wrap">
                        <div class="flex items-center gap-2 flex-wrap">
                          <Show when={!isProfile && w().profileTargets.length > 0}>
                            <label class="inline-flex items-center gap-1.5 text-control">
                              <span>{t("profiles.testSample")}</span>
                              <select
                                class="macos-input !h-7"
                                value={sampleUid()}
                                onChange={(e) => setSampleUid(e.currentTarget.value)}
                              >
                                <For each={w().profileTargets}>
                                  {(p) => {
                                    const obj = () => profiles()?.find((x) => x.uid === p.uid);
                                    return (
                                      <option value={p.uid}>
                                        {obj() ? displayName(obj()!) : p.name}
                                      </option>
                                    );
                                  }}
                                </For>
                              </select>
                            </label>
                          </Show>
                          <span
                            class="text-control font-medium"
                            style={{
                              color:
                                w().script.identity && !dirtyScript()
                                  ? "var(--label-secondary)"
                                  : scriptIsAuthorized()
                                    ? "var(--status-ok)"
                                    : "var(--status-warn)",
                            }}
                          >
                            {w().script.identity && !dirtyScript()
                              ? t("profiles.scriptIdentity")
                              : scriptIsAuthorized()
                                ? t("profiles.authorized")
                                : t("profiles.auth")}
                          </span>
                          <Show when={!dirtyScript() ? w().script.activeDigest : null}>
                            {(d) => (
                              <span class="text-control font-mono text-[var(--label-secondary)]">
                                {d().slice(0, 12)}
                              </span>
                            )}
                          </Show>
                        </div>

                        <div class="flex items-center gap-2 flex-wrap">
                          <Show when={!scriptIsAuthorized() && scriptText().trim().length > 0}>
                            <button
                              type="button"
                              class="pico-btn"
                              disabled={busy() || stale()}
                              onClick={() => setAuthDialogOpen(!authDialogOpen())}
                            >
                              {t("profiles.reviewAndAuth")}
                            </button>
                          </Show>
                          <Show
                            when={scriptIsAuthorized() && (isProfile || w().profileTargets.length > 0)}
                          >
                            <button
                              type="button"
                              class="pico-btn"
                              disabled={busy() || stale()}
                              onClick={runScriptTest}
                            >
                              {t("profiles.test")}
                            </button>
                          </Show>
                          <Show when={w().script.hasAnyGrant}>
                            <button
                              type="button"
                              class="pico-btn"
                              data-danger="true"
                              disabled={busy()}
                              onClick={() => void revokeCurrentScript()}
                            >
                              {t("profiles.revokeAuth")}
                            </button>
                          </Show>
                        </div>
                      </div>

                      {/* Explicit Script Authorization Confirmation Panel */}
                      <Show when={authDialogOpen()}>
                        <div class="macos-card overflow-hidden border border-[var(--accent-border)]">
                          <div class="px-4 py-3 flex items-center justify-between gap-3 flex-wrap">
                            <div class="min-w-0">
                              <p class="font-medium text-body">{t("profiles.authConfirmTitle")}</p>
                              <p class="text-control text-[var(--label-secondary)] mt-0.5">
                                {isProfile
                                  ? `${t("profiles.scopeLocal")} · ${currentItem()?.urlHost || t("profiles.local")}`
                                  : `${t("profiles.scopeGlobal")} · ${t("profiles.affectsCount").replace("{n}", String(w().affectedCount))}`}
                              </p>
                            </div>
                            <div class="flex items-center gap-2 shrink-0">
                              <button
                                type="button"
                                class="pico-btn"
                                disabled={busy()}
                                onClick={() => setAuthDialogOpen(false)}
                              >
                                {t("time.cancel")}
                              </button>
                              <button
                                type="button"
                                class="pico-btn"
                                data-primary="true"
                                disabled={busy()}
                                onClick={() => void authorizeCurrentScript()}
                              >
                                {t("profiles.authorize")}
                              </button>
                            </div>
                          </div>
                          <div class="preview-content">
                            <pre>{scriptText()}</pre>
                          </div>
                        </div>
                      </Show>

                      <CodeEditor
                        lang="javascript"
                        text={scriptText()}
                        change={setScriptText}
                        locked={busy()}
                        ariaLabel={t("profiles.tab.script")}
                      />

                      <Show when={scriptTest()}>
                        {(res) => (
                          <div class="pico-stack pt-1">
                            <div class="flex items-center justify-between text-control px-0.5">
                              <strong class="font-semibold">
                                {t("profiles.testResult")} ·{" "}
                                {(() => {
                                  const obj = profiles()?.find((x) => x.uid === res().sampleUid);
                                  return obj ? displayName(obj) : res().sampleName;
                                })()}
                              </strong>
                              <span class="tabular-nums text-[var(--label-secondary)]">
                                {res().elapsedMs} ms
                              </span>
                            </div>
                            <Preview
                              item={profiles()?.find((x) => x.uid === res().sampleUid)}
                              value={res().preview}
                              comparison="saved"
                              busy={busy()}
                            />
                          </div>
                        )}
                      </Show>
                    </div>
                  </Show>
                </Show>
              </div>
            )}
          </Show>
        </Show>
      </Show>
    </Sheet>
  );
}
