import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { t } from "../../i18n";
import { coreStatus } from "../../stores/appStore";
import { privacyMode } from "../../stores/privacyStore";
import { ruleFormat, setRuleFormat } from "../../stores/profileStore";
import { currentUid, openProfileRuleDraft, reloadProfiles, readError } from "../../stores/profilesStore";
import { proxiesSnapshot } from "../../stores/proxiesStore";
import {
  buildClashRuleLines,
  buildPolicyTargetChoices,
  type ClashRuleSpec,
} from "../../utils/clashRule";
import { usePageVisible } from "../layout/pageLifecycle";
import { CheckIcon, CopyIcon, PlusIcon } from "./Icons";

interface CopyRuleMenuProps {
  spec: ClashRuleSpec;
  extraTargets?: string[];
  compact?: boolean;
  label?: string;
  disabledReason?: string;
  class?: string;
}

export function CopyRuleMenu(props: CopyRuleMenuProps) {
  let btnRef: HTMLButtonElement | undefined;
  let menuRef: HTMLDivElement | undefined;
  const [open, setOpen] = createSignal(false);
  const [pos, setPos] = createSignal({ top: 0, left: 0 });
  const [copiedText, setCopiedText] = createSignal<string | null>(null);
  const [privacyNotice, setPrivacyNotice] = createSignal(false);

  const targets = createMemo(() =>
    buildPolicyTargetChoices(proxiesSnapshot()?.groups, props.extraTargets)
  );

  const pageVisible = usePageVisible();
  const closeMenu = () => setOpen(false);
  let feedbackTimer: number | undefined;
  createEffect(() => {
    if (pageVisible()) {
      onCleanup(() => window.clearTimeout(feedbackTimer));
      return;
    }
    closeMenu();
    setPrivacyNotice(false);
    setCopiedText(null);
  });

  const openMenu = (e: MouseEvent) => {
    e.stopPropagation();
    if (props.disabledReason) return;
    if (privacyMode()) {
      setPrivacyNotice(true);
      window.clearTimeout(feedbackTimer);
      feedbackTimer = window.setTimeout(() => setPrivacyNotice(false), 2400);
      return;
    }
    if (open()) {
      setOpen(false);
      return;
    }
    const rect = btnRef?.getBoundingClientRect();
    if (rect) {
      const menuWidth = 224;
      const estHeight = 220;
      const left = Math.max(
        8,
        Math.min(rect.right - menuWidth, window.innerWidth - menuWidth - 8)
      );
      const top =
        rect.bottom + estHeight > window.innerHeight - 12
          ? Math.max(8, rect.top - estHeight - 4)
          : rect.bottom + 4;
      setPos({ top, left });
    }
    setOpen(true);
  };

  createEffect(() => {
    if (!open()) return;
    if (privacyMode()) {
      closeMenu();
      return;
    }
    const onOutside = (ev: MouseEvent) => {
      const target = ev.target as Node | null;
      if (
        target &&
        !menuRef?.contains(target) &&
        !btnRef?.contains(target)
      ) {
        closeMenu();
      }
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.stopPropagation();
        closeMenu();
      }
    };
    window.addEventListener("mousedown", onOutside, true);
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => {
      window.removeEventListener("mousedown", onOutside, true);
      window.removeEventListener("keydown", onKey, true);
    });
  });

  // This menu can be the first profile entry point after a cold start.
  const [loadedGeneration, setLoadedGeneration] = createSignal<number>();
  const generation = createMemo(() =>
    coreStatus()?.source === "managed" ? coreStatus()?.generation : undefined,
  );
  createEffect(() => {
    const expected = generation();
    if (!open() || expected === undefined) return;
    setLoadedGeneration(undefined);
    let cancelled = false;
    void reloadProfiles().then(() => {
      if (!cancelled) setLoadedGeneration(expected);
    });
    onCleanup(() => { cancelled = true; });
  });
  const canAddToProfile = () =>
    generation() !== undefined && generation() === loadedGeneration() && !readError()
    && Boolean(currentUid()) && props.spec.kind !== "process_list";

  const handleAddRule = (target: string) => {
    const activeUid = currentUid();
    if (!activeUid || privacyMode()) {
      closeMenu();
      return;
    }
    const spec = props.spec;
    if (spec.kind === "process_list" || !canAddToProfile()) return;
    const line = buildClashRuleLines(spec, target, "plain");
    const [ruleType, value, policy, flag] = line.split(",");
    if (!value || policy !== target) return;
    const noResolve = flag === "no-resolve";
    closeMenu();
    openProfileRuleDraft(activeUid, {
      position: "top",
      ruleType,
      value,
      target,
      noResolve,
      enabled: true,
    });
  };

  const handleCopy = (target: string) => {
    if (privacyMode()) {
      closeMenu();
      return;
    }
    const text = buildClashRuleLines(props.spec, target, ruleFormat());
    if (!text) return;
    void navigator.clipboard?.writeText(text);
    setCopiedText(target);
    closeMenu();
    window.clearTimeout(feedbackTimer);
    feedbackTimer = window.setTimeout(() => setCopiedText(null), 1600);
  };

  const previewLine = createMemo(() => {
    const raw = buildClashRuleLines(props.spec, "DIRECT", ruleFormat());
    const first = raw.split("\n")[0] ?? "";
    const lineCount = raw ? raw.split("\n").length : 0;
    return lineCount > 1 ? `${first} (+${lineCount - 1})` : first;
  });

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        disabled={Boolean(props.disabledReason)}
        onClick={openMenu}
        title={props.disabledReason ?? (privacyMode() ? t("ruleCopy.privacyBlocked") :
          copiedText() ? t("ruleCopy.copied") : t("ruleCopy.button"))}
        class={`${props.compact ? "macos-icon-btn" : "profile-action"} ${props.class ?? ""}`}
        aria-expanded={open()}
        style={{
          background: copiedText() ? "var(--status-ok-soft)" : privacyNotice() ? "var(--status-warn-soft)" : undefined,
          color: copiedText() ? "var(--status-ok)" : privacyNotice() ? "var(--status-warn)" : undefined,
        }}
      >
        <Show
          when={copiedText()}
          fallback={<CopyIcon class="size-3.5" />}
        >
          <CheckIcon class="w-3 h-3" />
        </Show>
        <Show when={!props.compact}>
          <span class="whitespace-nowrap">
            {copiedText()
              ? t("ruleCopy.copied")
              : privacyNotice()
              ? t("privacy.badge")
              : props.label ?? t("ruleCopy.button")}
          </span>
        </Show>
      </button>

      <Show when={open()}>
        <Portal>
          <div
            ref={menuRef}
            data-copy-rule-menu=""
            onClick={(e) => e.stopPropagation()}
            style={{
              position: "fixed",
              top: `${pos().top}px`,
              left: `${pos().left}px`,
              width: "224px",
              "z-index": 80,
            }}
            class="macos-context-menu text-control p-1.5 space-y-1.5"
          >
            <div class="flex items-center justify-between gap-2 px-1.5 pt-0.5">
              <span
                class="text-micro font-medium"
                style={{ color: "var(--label-tertiary)" }}
              >
                {t("ruleCopy.targetTitle")}
              </span>
              <div class="macos-segmented !p-0.5">
                <button
                  type="button"
                  data-active={ruleFormat() === "yaml"}
                  onClick={() => setRuleFormat("yaml")}
                  class="macos-segmented-btn !px-1.5 !py-0.5"
                >
                  YAML
                </button>
                <button
                  type="button"
                  data-active={ruleFormat() === "plain"}
                  onClick={() => setRuleFormat("plain")}
                  class="macos-segmented-btn !px-1.5 !py-0.5"
                >
                  Plain
                </button>
              </div>
            </div>

            <div
              class="px-1.5 py-1 rounded text-micro font-mono truncate"
              style={{
                background: "var(--surface-subtle)",
                color: "var(--label-secondary)",
              }}
              title={previewLine()}
            >
              {previewLine()}
            </div>

            <div class="max-h-44 overflow-y-auto no-scrollbar space-y-0.5">
              <For each={targets()}>
                {(target) => (
                  <button
                    type="button"
                    onClick={() => handleCopy(target)}
                    class="w-full flex items-center justify-between gap-2 px-2 py-1.5 rounded-md text-left cursor-pointer hover:bg-blue-500 hover:text-white transition-colors"
                  >
                    <span class="font-medium truncate">{target}</span>
                    <span class="text-micro opacity-70 font-mono shrink-0">
                      {target === "DIRECT"
                        ? "DIRECT"
                        : target === "PROXY"
                        ? "PROXY"
                        : "GROUP"}
                    </span>
                  </button>
                )}
              </For>
            </div>
            <Show when={canAddToProfile()}>
              <div class="pt-1 border-t border-[var(--separator)]">
                <button
                  type="button"
                  onClick={() => handleAddRule("DIRECT")}
                  class="w-full flex items-center gap-1.5 px-2 py-1.5 rounded-md text-left cursor-pointer hover:bg-[var(--accent)] hover:text-[var(--accent-fg)] transition-colors font-medium"
                >
                  <PlusIcon class="size-3 shrink-0" />
                  <span class="truncate">{t("ruleCopy.addToProfile")}</span>
                </button>
              </div>
            </Show>
          </div>
        </Portal>
      </Show>
    </>
  );
}
