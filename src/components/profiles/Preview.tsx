import { withCoreService } from "../settings/CoreServiceSettings";
import { createMemo, For, Show } from "solid-js";
import { t } from "../../i18n";
import type { PreviewRuntime, ProfileSummary } from "../../ipc/types";
import { maskProxyGroup, privacyMode } from "../../stores/privacyStore";
import { describeCoreError } from "../settings/CoreSettings";
import { activateSavedProfile, applyProfileWorkspace } from "../../ipc/commands";
import { receiveCoreStatus, refreshCoreStatus } from "../../stores/appStore";
import { reloadProfiles } from "../../stores/profilesStore";
import { ChevronRightIcon, ProxiesIcon, RouteIcon, SubscriptionIcon } from "../common/Icons";
import { VirtualRuleList } from "./VirtualRuleList";

export function profileError(e: unknown) {
  const id = String(e);
  if (privacyMode()) return t("privacy.error");
  if (id.startsWith("missing_target:")) {
    const target = id.slice("missing_target:".length);
    return t("profiles.missingTarget").replace("{target}", target);
  }
  if (id === "invalid_rule") return t("profiles.invalidRule");
  if (id === "invalid_url" || id === "replace_link") return t("profiles.invalidUrl");
  if (id === "choose_conflict") return t("profiles.chooseConflict");
  if (id === "draft_conflict") return t("profiles.resolve");
  if (id === "same_source") return t("profiles.same");
  if (id === "selection_partial") return t("profiles.partial");
  if (id === "script_timeout") return t("profiles.scriptTimeout");
  if (id === "script_unauthorized") return t("profiles.scriptUnauthorized");
  if (id === "script") return t("profiles.scriptError");
  if (["system_proxy_unavailable", "pico_proxy_unavailable", "proxy_download"].includes(id))
    return t("profiles.proxyError");
  if (id === "download") return t("profiles.downloadFailed");
  if (id === "updating") return t("profiles.updating");
  return describeCoreError(id);
}

export async function confirmPreview(preview: PreviewRuntime) {
  try {
    receiveCoreStatus(await withCoreService(() => activateSavedProfile(preview)));
    return false;
  } catch (e) {
    if (String(e) === "selection_partial") return true;
    throw e;
  } finally {
    await refreshCoreStatus().catch(() => {});
    await reloadProfiles();
  }
}

export async function confirmWorkspacePreview(previewToken: string) {
  try {
    receiveCoreStatus(await withCoreService(() => applyProfileWorkspace(previewToken)));
    return false;
  } catch (e) {
    if (String(e) === "selection_partial") return true;
    throw e;
  } finally {
    await refreshCoreStatus().catch(() => {});
    await reloadProfiles();
  }
}

export function Preview(props: {
  item?: ProfileSummary;
  sourceLabel?: string;
  comparison?: "saved" | "source";
  value: PreviewRuntime;
  authorize?: (scope: string, digest: string) => void;
  revoke?: (scope: string, digest: string) => void;
  busy: boolean;
}) {
  const v = () => props.value;
  const errorDiags = createMemo(() =>
    (v().ruleDiagnostics ?? []).filter((d) => d.severity === "error"),
  );
  const warnDiags = createMemo(() => (v().ruleDiagnostics ?? []).filter((d) => d.severity !== "error"));
  const changes = createMemo(() => {
    const diff = v().diff;
    if (!diff) return [];
    return [
      { name: t("profiles.nodes"), plus: diff.nodesAdded, minus: diff.nodesRemoved },
      { name: t("profiles.rules"), plus: diff.rulesAdded, minus: diff.rulesRemoved },
    ].filter((g) => g.plus.length || g.minus.length);
  });

  return (
    <div class="pico-stack">
      <div class="macos-card preview-stats">
        <div>
          <ProxiesIcon />
          <span>{t("profiles.nodes")}</span>
          <strong>{v().draft.nodes}</strong>
        </div>
        <div>
          <SubscriptionIcon class="size-4" />
          <span>{t("profiles.groups")}</span>
          <strong>{v().draft.groups}</strong>
        </div>
        <div>
          <RouteIcon class="size-4" />
          <span>{t("profiles.rules")}</span>
          <strong>{v().draft.rules}</strong>
        </div>
      </div>

      <Show
        when={!v().saveOnly && v().scripts.some((s) => !s.authorized)}
        fallback={
          <Show when={v().draft.issue}>
            <p class="pico-error" role="alert">
              {profileError(v().draft.issue)}
            </p>
          </Show>
        }
      >
        <p class="pico-error" role="alert">
          {t("profiles.incomplete")}
        </p>
      </Show>

      <Show when={!privacyMode()} fallback={<p>{t("profiles.private")}</p>}>
        <Show when={errorDiags().length > 0}>
          <div
            class="rounded-xl px-4 py-3 space-y-2 border"
            style={{
              background: "var(--status-danger-soft)",
              "border-color": "var(--status-danger-border)",
            }}
          >
            <strong class="block text-control" style={{ color: "var(--status-danger)" }}>
              {t("profiles.ruleErrorsTitle").replace("{n}", String(errorDiags().length))}
            </strong>
            <div class="space-y-1.5">
              <For each={errorDiags()}>
                {(d) => (
                  <div class="text-control font-mono flex flex-wrap items-center gap-2">
                    <Show when={d.lineNumber > 0}>
                      <span class="tabular-nums text-[var(--label-secondary)]">#{d.lineNumber}</span>
                    </Show>
                    <span style={{ color: "var(--status-danger)" }}>
                      {d.kind === "missingTarget"
                        ? t("profiles.missingTarget").replace("{target}", d.target ?? "")
                        : t("profiles.invalidRule")}
                    </span>
                    <span class="text-[var(--label-secondary)] truncate">{d.rule}</span>
                  </div>
                )}
              </For>
            </div>
          </div>
        </Show>

        <Show when={warnDiags().length > 0}>
          <div class="macos-card preview-list">
            <details>
              <summary>
                <ChevronRightIcon />
                <span style={{ color: "var(--status-warn)" }}>
                  {t("profiles.ruleWarningsTitle").replace("{n}", String(warnDiags().length))}
                </span>
              </summary>
              <div class="preview-content">
                <div class="no-scrollbar space-y-1.5 max-h-40 overflow-auto text-control font-mono">
                  <For each={warnDiags()}>
                    {(d) => (
                      <div class="flex flex-wrap items-center gap-2">
                        <span class="tabular-nums text-[var(--label-secondary)]">
                          #{d.lineNumber}
                        </span>
                        <span style={{ color: "var(--status-warn)" }}>
                          {d.kind === "duplicate"
                            ? t("profiles.diagDuplicate")
                            : d.kind === "shadowedByMatch"
                              ? t("profiles.diagShadowedMatch")
                              : t("profiles.diagShadowed")}
                        </span>
                        <Show when={d.shadowedByLine}>
                          {(line) => (
                            <span class="text-[var(--label-secondary)] tabular-nums">
                              ({t("profiles.byLine").replace("{line}", String(line()))})
                            </span>
                          )}
                        </Show>
                        <span class="truncate">{d.rule}</span>
                      </div>
                    )}
                  </For>
                </div>
              </div>
            </details>
          </div>
        </Show>

        <Show when={(v().mergeArrayReplacements ?? []).length > 0}>
          <div
            class="rounded-xl px-4 py-2.5 text-control border"
            style={{
              background: "var(--status-warn-soft)",
              "border-color": "var(--status-warn-border)",
              color: "var(--status-warn)",
            }}
          >
            {t("profiles.mergeArrayWarning").replace(
              "{keys}",
              (v().mergeArrayReplacements ?? []).join(", "),
            )}
          </div>
        </Show>

        <Show when={(v().affectedGroups ?? []).length > 0}>
          <div class="macos-card px-4 py-2.5 text-control text-[var(--label-secondary)]">
            <strong class="text-[var(--label-primary)] font-medium">
              {t("profiles.affectedGroups")}
            </strong>
            <span class="mx-1.5">·</span>
            {(v().affectedGroups ?? []).map((g) => maskProxyGroup(g)).join(", ")}
          </div>
        </Show>

        <Show when={(v().rulePlacements ?? []).length > 0}>
          <div class="macos-card preview-list">
            <details open>
              <summary>
                <ChevronRightIcon />
                {t("profiles.picoRulesPlaced").replace("{n}", String(v().rulePlacements.length))}
              </summary>
              <div class="preview-content">
                <div class="no-scrollbar space-y-1.5 max-h-36 overflow-auto text-control font-mono">
                  <For each={v().rulePlacements}>
                    {(p) => (
                      <div class="flex items-center gap-2">
                        <span class="tabular-nums text-[var(--label-tertiary)] w-10 text-right shrink-0">
                          #{p.lineNumber}
                        </span>
                        <span class="px-1.5 py-0.5 rounded text-micro font-sans font-medium bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                          {p.scope === "global"
                            ? t("profiles.scopeGlobal")
                            : t("profiles.scopeLocal")}
                        </span>
                        <span class="truncate">{p.rule}</span>
                      </div>
                    )}
                  </For>
                </div>
              </div>
            </details>
          </div>
        </Show>

        <Show when={v().diff && v().scripts.every((s) => s.authorized)}>
          <div class="macos-card preview-list">
            <Show
              when={changes().length || v().diff?.reordered}
              fallback={<p class="pico-guide px-4 py-3">{t("profiles.noChanges")}</p>}
            >
              <details>
                <summary>
                  <ChevronRightIcon />
                  {t("profiles.diff")}
                  <span class="ml-auto flex items-center gap-4 text-control">
                    <For each={changes()}>
                      {(group) => (
                        <span class="inline-flex gap-1.5">
                          {group.name}
                          <span class="text-[var(--status-ok)]">+{group.plus.length}</span>
                          <span class="text-[var(--status-danger)]">−{group.minus.length}</span>
                        </span>
                      )}
                    </For>
                    <Show when={v().diff?.reordered}>{t("profiles.order")}</Show>
                  </span>
                </summary>
                <div class="preview-content">
                  <div class="preview-meta-bar">
                    <span>
                      {t(
                        props.comparison === "saved"
                          ? "profiles.compareSaved"
                          : props.comparison === "source"
                            ? "profiles.compareSource"
                            : "profiles.compareActive",
                      )}
                    </span>
                  </div>
                  <For each={changes()}>
                    {(group) => (
                      <div class="preview-sub-section">
                        <div class="preview-sub-header">
                          <span>{group.name}</span>
                          <span class="inline-flex gap-2 tabular-nums font-normal">
                            <Show when={group.plus.length > 0}>
                              <span class="text-[var(--status-ok)]">+{group.plus.length}</span>
                            </Show>
                            <Show when={group.minus.length > 0}>
                              <span class="text-[var(--status-danger)]">−{group.minus.length}</span>
                            </Show>
                          </span>
                        </div>
                        <pre>
                          <span class="text-[var(--status-ok)]">
                            {group.plus.slice(0, 200).map((s) => "+ " + s + "\n")}
                          </span>
                          <span class="text-[var(--status-danger)]">
                            {group.minus.slice(0, 200).map((s) => "− " + s + "\n")}
                          </span>
                        </pre>
                        <Show when={group.plus.length > 200 || group.minus.length > 200}>
                          <p class="pico-guide mt-2">{t("profiles.compareLimit")}</p>
                        </Show>
                      </div>
                    )}
                  </For>
                </div>
              </details>
            </Show>
          </div>
        </Show>

        <Show when={v().scripts.length}>
          <div class="macos-card preview-list">
            <For each={v().scripts}>
              {(s) => (
                <details open={!s.authorized}>
                  <summary>
                    <ChevronRightIcon />
                    {s.scope === "global" ? t("profiles.global") : t("profiles.script")}
                    <span
                      class="ml-auto text-control font-medium"
                      style={{ color: s.authorized ? "var(--status-ok)" : "var(--status-warn)" }}
                    >
                      {s.authorized ? t("profiles.authorized") : t("profiles.auth")}
                    </span>
                  </summary>
                  <div class="preview-content">
                    <div class="preview-meta-bar">
                      <span class="min-w-0 truncate">
                        {s.scope === "global"
                          ? t("profiles.scopeGlobal")
                          : props.sourceLabel || props.item?.urlHost || t("profiles.local")}{" "}
                        · {t("profiles.scriptVersion")}{" "}
                        <code class="font-mono">{s.digest.slice(0, 12)}</code>
                      </span>
                      <div class="flex items-center gap-2 shrink-0">
                        <Show when={!s.authorized && props.authorize}>
                          <button
                            class="pico-btn"
                            data-primary="true"
                            disabled={props.busy}
                            onClick={() => props.authorize?.(s.scope, s.digest)}
                          >
                            {t("profiles.authorize")}
                          </button>
                        </Show>
                        <Show when={s.authorized && props.revoke}>
                          <button
                            class="pico-btn"
                            data-danger="true"
                            disabled={props.busy}
                            onClick={() => props.revoke?.(s.scope, s.digest)}
                          >
                            {t("profiles.revokeAuth")}
                          </button>
                        </Show>
                      </div>
                    </div>
                    <pre>{s.body}</pre>
                  </div>
                </details>
              )}
            </For>
          </div>
        </Show>

        <div class="macos-card preview-list">
          <details>
            <summary>
              <ChevronRightIcon />
              {t("profiles.managed")}
              <span class="ml-auto text-control">{v().overrides.length}</span>
            </summary>
            <div class="preview-content">
              <Show
                when={v().overrides.length > 0}
                fallback={<span class="pico-guide">—</span>}
              >
                <div class="preview-chips">
                  <For each={v().overrides}>
                    {(field) => <span class="preview-chip font-mono">{field}</span>}
                  </For>
                </div>
              </Show>
            </div>
          </details>
          <details>
            <summary>
              <ChevronRightIcon />
              {t("profiles.groups")} · {t("profiles.nodes")}
              <span class="ml-auto text-control">
                {v().groups.length} · {v().proxies.length}
              </span>
            </summary>
            <div class="preview-content">
              <div class="preview-kv-list no-scrollbar">
                <For each={v().groups}>
                  {(g) => (
                    <div class="preview-kv-row">
                      <div class="flex items-center justify-between gap-2 mb-1.5">
                        <span class="font-medium text-body text-[var(--label-primary)] truncate">
                          {g.name}
                        </span>
                        <span class="text-micro tabular-nums text-[var(--label-tertiary)] shrink-0">
                          {g.members.length}
                        </span>
                      </div>
                      <div class="preview-chips">
                        <For each={g.members}>
                          {(member) => <span class="preview-chip font-sans">{member}</span>}
                        </For>
                      </div>
                    </div>
                  )}
                </For>
                <Show when={v().proxies.length > 0}>
                  <div class="preview-kv-row">
                    <div class="flex items-center justify-between gap-2 mb-1.5">
                      <span class="font-medium text-body text-[var(--label-primary)]">
                        {t("profiles.nodes")}
                      </span>
                      <span class="text-micro tabular-nums text-[var(--label-tertiary)] shrink-0">
                        {v().proxies.length}
                      </span>
                    </div>
                    <div class="preview-chips">
                      <For each={v().proxies}>
                        {(node) => <span class="preview-chip font-sans">{node}</span>}
                      </For>
                    </div>
                  </div>
                </Show>
              </div>
            </div>
          </details>
          <details>
            <summary>
              <ChevronRightIcon />
              {t("profiles.rules")}
              <span class="ml-auto text-control">{v().rules.length}</span>
            </summary>
            <div class="preview-content">
              <VirtualRuleList
                embedded
                rules={v().rules}
                placements={v().rulePlacements}
                diagnostics={v().ruleDiagnostics}
              />
            </div>
          </details>
        </div>
      </Show>
    </div>
  );
}
