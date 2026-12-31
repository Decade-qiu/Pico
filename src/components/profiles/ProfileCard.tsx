import { createMemo, createSignal, Show } from "solid-js";
import { locale, t } from "../../i18n";
import type { ProfileSummary } from "../../ipc/types";
import { currentUid, displayName, updating } from "../../stores/profilesStore";
import { privacyMode } from "../../stores/privacyStore";
import { formatBytes } from "../../utils/format";
import { profileQuota } from "../../utils/profiles";
import { ActionMenu } from "../common/ActionMenu";
import { CheckIcon, MoreIcon, RefreshIcon } from "../common/Icons";

export type ProfileAction =
  | "current"
  | "info"
  | "activate"
  | "preview"
  | "file"
  | "rules"
  | "merge"
  | "script"
  | "delete"
  | "update";

function shortDate(time: number) {
  const d = new Date(time * 1000);
  return d.toLocaleDateString(locale() === "zh" ? "zh-CN" : "en-US", {
    month: "short",
    day: "numeric",
    year: d.getFullYear() === new Date().getFullYear() ? undefined : "numeric",
  });
}

export function ProfileCard(props: {
  item: ProfileSummary;
  act: (action: ProfileAction) => void;
  now: number;
}) {
  const [menu, setMenu] = createSignal(false);
  let more!: HTMLButtonElement;
  const item = () => props.item;
  const active = () => currentUid() === item().uid;
  const remote = () => item().kind === "remote";
  const quota = createMemo(() => (remote() ? profileQuota(item().quota) : null));
  const expiry = () => item().quota?.expire;
  const isExpired = () => Boolean(expiry() && expiry()! <= props.now);
  const statusInfo = createMemo(() => {
    if (updating(item())) return null;
    if (item().conflict) {
      return {
        text: t("profiles.incoming"),
        color: "var(--status-warn)",
        action: "file" as ProfileAction,
      };
    }
    if (item().needsAuth) {
      return {
        text: t("profiles.approvalRequired"),
        color: "var(--status-warn)",
        action: "activate" as ProfileAction,
      };
    }
    if (item().lastError) {
      return {
        text: t("profiles.updateFailed"),
        color: "var(--status-danger)",
        action: "info" as ProfileAction,
      };
    }
    if (isExpired()) {
      return {
        text: t("profiles.expired"),
        color: "var(--status-danger)",
        action: "info" as ProfileAction,
      };
    }
    return null;
  });

  const bodyAction = (): ProfileAction => (active() ? "info" : item().conflict ? "file" : "activate");

  const updated = () =>
    t("profiles.updated").replace(
      "{date}",
      new Date(item().updatedAt * 1000).toDateString() === new Date(props.now * 1000).toDateString()
        ? t("profiles.today")
        : shortDate(item().updatedAt),
    );

  const label = () => displayName(item());

  return (
    <article
      class="macos-card pico-sub"
      data-active={active()}
      onContextMenu={(e) => {
        e.preventDefault();
        setMenu(true);
      }}
    >
      <button
        class="sub-body"
        id={"profile-" + item().uid}
        aria-label={active() ? `${label()} · ${t("profiles.active")}` : label()}
        onClick={() => props.act(bodyAction())}
      >
        <span
          class="flex items-center gap-1.5 font-semibold text-section min-w-0"
          style={{ color: active() ? "var(--accent)" : undefined }}
        >
          <Show when={active()}>
            <CheckIcon class="w-4 h-4 shrink-0 text-[var(--accent)]" />
            <span class="sr-only">{t("profiles.active")}</span>
          </Show>
          <span class="truncate">{privacyMode() ? label() : item().name}</span>
          <Show when={!privacyMode() && label() !== item().name}>
            <span class="shrink-0">{label().slice(item().name.length)}</span>
          </Show>
        </span>
        <span class="sub-value">
          <span class="truncate">
            {!remote()
              ? t("profiles.local")
              : quota()
                ? formatBytes(quota()!.used) + " / " + formatBytes(quota()!.total)
                : updated()}
          </span>
          <span class="sub-expiry">
            {remote() && expiry() ? t("profiles.expiry").replace("{date}", shortDate(expiry()!)) : ""}
          </span>
          <Show when={!active()}>
            <span class="sub-activate">
              {item().needsAuth || item().conflict ? t("profiles.handle") : t("profiles.activate")}
            </span>
          </Show>
        </span>
        <Show when={quota()}>
          {(q) => (
            <span class="sub-track">
              <span style={{ width: q().percent + "%", background: q().color }} />
            </span>
          )}
        </Show>
      </button>
      <div class="sub-tools">
        <Show when={statusInfo()}>
          {(st) => (
            <button
              class="sub-status truncate text-control font-medium cursor-pointer"
              title={
                st().action === "activate"
                  ? t("profiles.authHint")
                  : st().action === "file"
                    ? t("profiles.conflictHint")
                    : st().text
              }
              style={{ color: st().color }}
              onClick={() => props.act(st().action)}
            >
              {st().text}
            </button>
          )}
        </Show>
        <Show when={remote()}>
          <button
            class="macos-icon-btn shrink-0"
            aria-busy={updating(item())}
            title={updating(item()) ? t("profiles.updating") : t("profiles.update")}
            aria-label={`${updating(item()) ? t("profiles.updating") : t("profiles.update")} ${label()}`}
            disabled={updating(item())}
            onClick={() => props.act("update")}
          >
            <RefreshIcon class={"size-3.5 " + (updating(item()) ? "animate-spin" : "")} />
          </button>
        </Show>
        <button
          ref={more}
          class="macos-icon-btn shrink-0"
          aria-haspopup="menu"
          aria-expanded={menu()}
          title={t("profiles.more")}
          aria-label={`${t("profiles.more")} ${label()}`}
          onClick={() => setMenu(!menu())}
        >
          <MoreIcon />
        </button>
      </div>
      <Show when={menu()}>
        <ActionMenu
          anchor={more}
          close={() => setMenu(false)}
          items={[
            {
              label: active()
                ? t("profiles.current")
                : item().conflict
                  ? t("profiles.resolveConflict")
                  : t("profiles.activate"),
              run: () => props.act(active() ? "current" : bodyAction()),
            },
            ...(active() && item().runtimeOutdated && !item().conflict
              ? [{ label: t("profiles.activate"), run: () => props.act("activate") }]
              : []),
            { label: t("profiles.info"), run: () => props.act("info") },
            { label: t("profiles.file"), run: () => props.act("file") },
            { label: t("profiles.editRules"), run: () => props.act("rules") },
            { label: t("profiles.editMerge"), run: () => props.act("merge") },
            { label: t("profiles.editScript"), run: () => props.act("script") },
            { label: t("profiles.preview"), run: () => props.act("preview") },
            {
              label: t("profiles.delete"),
              danger: true,
              divider: true,
              run: () => props.act("delete"),
            },
          ]}
        />
      </Show>
    </article>
  );
}
