import { createMemo, createSignal, For, Show } from "solid-js";
import { createVirtualizer } from "@tanstack/solid-virtual";
import { t } from "../../i18n";
import type { RuleDiagnostic, RulePlacement } from "../../ipc/types";
import { filterIndexedRules } from "../../utils/profiles";
import { CloseIcon, SearchIcon } from "../common/Icons";

export function VirtualRuleList(props: {
  rules: string[];
  placements?: RulePlacement[];
  diagnostics?: RuleDiagnostic[];
  maxHeight?: string;
  embedded?: boolean;
}) {
  const [query, setQuery] = createSignal("");
  let scrollRef: HTMLDivElement | undefined;

  const placementByLine = createMemo(() => {
    const map = new Map<number, RulePlacement>();
    for (const p of props.placements ?? []) map.set(p.lineNumber, p);
    return map;
  });

  const diagByLine = createMemo(() => {
    const map = new Map<number, RuleDiagnostic>();
    for (const d of props.diagnostics ?? []) {
      const existing = map.get(d.lineNumber);
      if (!existing || (existing.severity !== "error" && d.severity === "error")) {
        map.set(d.lineNumber, d);
      }
    }
    return map;
  });

  const rows = createMemo(() => filterIndexedRules(props.rules, query()));

  const virtualizer = createVirtualizer({
    get count() {
      return rows().length;
    },
    getScrollElement: () => scrollRef ?? null,
    estimateSize: () => 26,
    overscan: 16,
  });

  return (
    <div class="space-y-2.5">
      <div class="flex items-center gap-2">
        <div class="macos-input flex-1 flex items-center gap-1.5 px-2 h-7 min-w-0">
          <SearchIcon class="size-3.5 shrink-0 text-[var(--label-secondary)]" />
          <input
            type="text"
            class="flex-1 min-w-0 bg-transparent outline-none text-control"
            aria-label={t("profiles.searchRules")}
            placeholder={t("profiles.searchRules")}
            value={query()}
            onInput={(e) => setQuery(e.currentTarget.value)}
          />
          <Show when={query()}>
            <button
              type="button"
              class="macos-icon-btn !w-5 !h-5"
              aria-label={t("proxies.clear")}
              onClick={() => setQuery("")}
            >
              <CloseIcon class="size-3" />
            </button>
          </Show>
        </div>
        <span class="text-control tabular-nums text-[var(--label-secondary)] shrink-0">
          {rows().length} / {props.rules.length}
        </span>
      </div>

      <Show
        when={rows().length > 0}
        fallback={
          <div class="py-4 text-center text-control text-[var(--label-secondary)]">
            {t("profiles.noMatchingRules")}
          </div>
        }
      >
        <div
          ref={scrollRef}
          class={
            "no-scrollbar overflow-auto font-mono text-control " +
            (props.embedded
              ? "border-t border-[var(--separator-subtle)]"
              : "rounded-lg border border-[var(--separator)] bg-[var(--surface-card)]")
          }
          style={{ "max-height": props.maxHeight ?? "260px" }}
        >
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            <For each={virtualizer.getVirtualItems()}>
              {(vRow) => {
                const row = () => rows()[vRow.index];
                const placement = () => (row() ? placementByLine().get(row()!.line) : undefined);
                const diag = () => (row() ? diagByLine().get(row()!.line) : undefined);
                return (
                  <Show when={row()}>
                    {(r) => (
                      <div
                        class="flex items-center gap-2 px-2.5 border-b border-[var(--separator)]/40 whitespace-nowrap"
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          height: `${vRow.size}px`,
                          transform: `translateY(${vRow.start}px)`,
                          background:
                            diag()?.severity === "error"
                              ? "color-mix(in srgb, var(--status-danger) 10%, transparent)"
                              : placement()
                                ? "var(--accent-soft)"
                                : undefined,
                        }}
                      >
                        <span class="w-11 text-right shrink-0 tabular-nums text-micro text-[var(--label-tertiary)] select-none">
                          {r().line}
                        </span>
                        <Show when={placement()}>
                          {(p) => (
                            <span class="shrink-0 px-1.5 py-0.5 rounded text-micro font-sans font-medium bg-[var(--accent)] text-[var(--accent-fg)]">
                              {p().scope === "global"
                                ? t("profiles.scopeGlobal")
                                : t("profiles.scopeLocal")}
                            </span>
                          )}
                        </Show>
                        <Show when={diag()}>
                          {(d) => (
                            <span
                              class="shrink-0 px-1.5 py-0.5 rounded text-micro font-sans font-medium"
                              style={{
                                color:
                                  d().severity === "error"
                                    ? "var(--status-danger)"
                                    : "var(--status-warn)",
                                background: "var(--surface-control)",
                              }}
                            >
                              {d().kind === "missingTarget"
                                ? t("profiles.diagMissingTarget")
                                : d().kind === "duplicate"
                                  ? t("profiles.diagDuplicate")
                                  : d().kind === "shadowedByMatch"
                                    ? t("profiles.diagShadowedMatch")
                                    : d().kind === "shadowed"
                                      ? t("profiles.diagShadowed")
                                      : t("profiles.diagInvalid")}
                            </span>
                          )}
                        </Show>
                        <span class="select-text">{r().text}</span>
                      </div>
                    )}
                  </Show>
                );
              }}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}
