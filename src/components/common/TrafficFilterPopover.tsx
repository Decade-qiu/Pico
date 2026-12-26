import { batch, createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { t } from "../../i18n";
import type { ProtocolFilter, TrafficScope } from "../../ipc/types";
import { formatBytes } from "../../utils/format";
import { ChevronDownIcon, FilterIcon } from "./Icons";

export const MIN_BYTES_OPTIONS = [
  { value: 0, label: "" },
  { value: 10 * 1024, label: "≥ 10 KB" },
  { value: 100 * 1024, label: "≥ 100 KB" },
  { value: 1024 * 1024, label: "≥ 1 MB" },
  { value: 10 * 1024 * 1024, label: "≥ 10 MB" },
  { value: 100 * 1024 * 1024, label: "≥ 100 MB" },
] as const;

export const MIN_MIX_PERCENT_OPTIONS = [
  { value: 0, label: "" },
  { value: 1, label: "≥ 1%" },
  { value: 5, label: "≥ 5%" },
  { value: 10, label: "≥ 10%" },
  { value: 25, label: "≥ 25%" },
] as const;

export function minBytesLabel(bytes: number) {
  const preset = MIN_BYTES_OPTIONS.find((item) => item.value === bytes);
  if (preset) return preset.value === 0 ? t("filter.unlimited") : preset.label;
  return `≥ ${formatBytes(bytes)}`;
}

export function scopeLabel(scope: TrafficScope) {
  if (scope === "proxy") return t("scope.proxy");
  if (scope === "direct") return t("scope.direct");
  if (scope === "proxy_and_direct") return t("scope.proxyAndDirect");
  return t("scope.all");
}

export function TrafficFilterPopover(props: {
  open: boolean;
  compact?: boolean;
  scope: TrafficScope;
  protocol: ProtocolFilter;
  lockScope?: boolean;
  minBytes?: number;
  minBytesHint?: string;
  minMixPercent?: number;
  onOpenChange: (open: boolean) => void;
  onScopeChange: (scope: TrafficScope) => void;
  onProtocolChange: (protocol: ProtocolFilter) => void;
  onMinBytesChange?: (bytes: number) => void;
  onMinMixPercentChange?: (percent: number) => void;
}) {
  let trigger!: HTMLButtonElement;
  let panel: HTMLDivElement | undefined;
  const [position, setPosition] = createSignal({ top: 0, left: 0 });
  const minBytesActive = () => props.onMinBytesChange !== undefined && (props.minBytes ?? 0) > 0;
  const minMixActive = () => props.onMinMixPercentChange !== undefined && (props.minMixPercent ?? 0) > 0;
  const canReset = () =>
    (!props.lockScope && props.scope !== "proxy") ||
    props.protocol !== "all" ||
    minBytesActive() ||
    minMixActive();
  const modified = () => props.scope !== "proxy" || props.protocol !== "all" || minBytesActive() || minMixActive();
  const active = () => modified() || props.open;
  const summary = () => {
    if (!modified()) return t("filter.activeFilters");
    const parts: string[] = [];
    if (props.scope !== "proxy" || (!minBytesActive() && !minMixActive())) {
      parts.push(scopeLabel(props.scope));
    }
    if (props.protocol !== "all") parts.push(props.protocol.toUpperCase());
    if (minBytesActive()) parts.push(minBytesLabel(props.minBytes ?? 0));
    if (minMixActive()) parts.push(`≥ ${props.minMixPercent}%`);
    return parts.join(" · ");
  };
  const tooltip = () => {
    const parts = [
      t("filter.popoverTitle"),
      scopeLabel(props.scope),
      props.protocol === "all" ? t("protocol.allShort") : props.protocol.toUpperCase(),
    ];
    if (minBytesActive()) parts.push(`${t("filter.minBytesLabel")} ${minBytesLabel(props.minBytes ?? 0)}`);
    if (minMixActive()) parts.push(`${t("filter.minMixLabel")} ≥ ${props.minMixPercent}%`);
    return props.compact || minBytesActive() || minMixActive() ? parts.join(" · ") : t("filter.popoverTitle");
  };

  createEffect(() => {
    if (!props.open) return;
    const positionPanel = () => {
      const rect = trigger.getBoundingClientRect();
      setPosition({ top: rect.bottom + 6, left: Math.max(12, Math.min(rect.right - 252, window.innerWidth - 264)) });
    };
    const dismiss = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!trigger.contains(target) && !panel?.contains(target)) props.onOpenChange(false);
    };
    positionPanel();
    const observer = new ResizeObserver(positionPanel);
    observer.observe(trigger);
    window.addEventListener("resize", positionPanel);
    window.addEventListener("mousedown", dismiss);
    onCleanup(() => {
      observer.disconnect();
      window.removeEventListener("resize", positionPanel);
      window.removeEventListener("mousedown", dismiss);
    });
  });

  return (
    <>
      <button type="button" ref={trigger} aria-expanded={props.open}
        title={tooltip()}
        aria-label={t("filter.popoverTitle")} data-active={active()}
        onClick={() => props.onOpenChange(!props.open)}
        class={props.compact ? "macos-icon-btn relative" :
          "inline-flex items-center gap-1.5 px-2.5 py-[4px] rounded-[8px] border text-[11.5px] font-medium cursor-pointer transition-colors whitespace-nowrap tabular-nums"}
        style={props.compact ? {} : {
          background: active() ? "var(--accent-soft)" : "var(--surface-control)",
          "border-color": active() ? "var(--accent-border)" : "var(--separator)",
          color: active() ? "var(--accent)" : "var(--label-secondary)",
        }}>
        <FilterIcon class="size-3.5 shrink-0 opacity-85" />
        <Show when={!props.compact} fallback={
          <Show when={modified()}><span class="absolute top-1 right-1 size-1.5 rounded-full bg-[var(--accent)]" /></Show>
        }>
          <span class="max-w-[175px] truncate">{summary()}</span>
          <ChevronDownIcon class={props.open ? "size-3 shrink-0 rotate-180" : "size-3 shrink-0"} />
        </Show>
      </button>
      <Show when={props.open}>
        <Portal>
          <div ref={panel} class="macos-context-menu !w-[252px] !p-3 space-y-3 text-xs"
            style={{ position: "fixed", top: position().top + "px", left: position().left + "px", "z-index": 40 }}
            onClick={(event) => event.stopPropagation()}>
            <div class="space-y-1.5">
              <div class="flex items-center justify-between text-[10.5px] font-medium text-[var(--label-secondary)]">
                {t("filter.scopeLabel")}
                <Show when={canReset()}>
                  <button type="button" class="cursor-pointer hover:underline text-[var(--accent)]"
                    onClick={() => batch(() => {
                      if (!props.lockScope) props.onScopeChange("proxy");
                      props.onProtocolChange("all");
                      props.onMinBytesChange?.(0);
                      props.onMinMixPercentChange?.(0);
                    })}>{t("filter.resetDefault")}</button>
                </Show>
              </div>
              <Show when={!props.lockScope} fallback={<span class="block">{scopeLabel(props.scope)}</span>}>
                <div class="macos-segmented w-full grid grid-cols-3">
                  <For each={["all", "proxy", "direct"] as const}>
                    {(scope) => (
                      <button type="button" data-active={scope === props.scope || (scope === "all" && props.scope === "proxy_and_direct")}
                        onClick={() => props.onScopeChange(scope)} class="macos-segmented-btn text-center">
                        {scopeLabel(scope)}
                      </button>
                    )}
                  </For>
                </div>
              </Show>
            </div>
            <div class="space-y-1.5">
              <div class="text-[10.5px] font-medium text-[var(--label-secondary)]">{t("filter.protocolLabel")}</div>
              <div class="macos-segmented w-full grid grid-cols-3">
                <For each={["all", "tcp", "udp"] as const}>
                  {(protocol) => (
                    <button type="button" data-active={protocol === props.protocol}
                      onClick={() => props.onProtocolChange(protocol)} class="macos-segmented-btn text-center">
                      {protocol === "all" ? t("protocol.allShort") : protocol.toUpperCase()}
                    </button>
                  )}
                </For>
              </div>
            </div>
            <Show when={props.onMinBytesChange}>
              <div class="space-y-1.5">
                <div class="flex items-center justify-between text-[10.5px] font-medium text-[var(--label-secondary)]">
                  <span>{t("filter.minBytesLabel")}</span>
                  <Show when={props.minBytesHint}>
                    <span class="text-[10px] font-normal text-[var(--label-tertiary)]">{props.minBytesHint}</span>
                  </Show>
                </div>
                <div class="relative">
                  <select
                    aria-label={t("filter.minBytesLabel")}
                    class="macos-input w-full h-7 pl-2.5 pr-7 text-[11.5px] font-medium appearance-none cursor-pointer tabular-nums"
                    value={String(props.minBytes ?? 0)}
                    onChange={(event) => props.onMinBytesChange?.(Number(event.currentTarget.value))}
                  >
                    <For each={MIN_BYTES_OPTIONS}>
                      {(opt) => (
                        <option value={String(opt.value)} selected={opt.value === (props.minBytes ?? 0)}>
                          {opt.value === 0 ? t("filter.unlimited") : opt.label}
                        </option>
                      )}
                    </For>
                  </select>
                  <ChevronDownIcon class="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 size-3 text-[var(--label-secondary)]" />
                </div>
              </div>
            </Show>
            <Show when={props.onMinMixPercentChange}>
              <div class="space-y-1.5">
                <div class="text-[10.5px] font-medium text-[var(--label-secondary)]">{t("filter.minMixLabel")}</div>
                <div class="relative">
                  <select
                    aria-label={t("filter.minMixLabel")}
                    class="macos-input w-full h-7 pl-2.5 pr-7 text-[11.5px] font-medium appearance-none cursor-pointer tabular-nums"
                    value={String(props.minMixPercent ?? 0)}
                    onChange={(event) => props.onMinMixPercentChange?.(Number(event.currentTarget.value))}
                  >
                    <For each={MIN_MIX_PERCENT_OPTIONS}>
                      {(opt) => (
                        <option value={String(opt.value)} selected={opt.value === (props.minMixPercent ?? 0)}>
                          {opt.value === 0 ? t("filter.unlimited") : opt.label}
                        </option>
                      )}
                    </For>
                  </select>
                  <ChevronDownIcon class="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 size-3 text-[var(--label-secondary)]" />
                </div>
              </div>
            </Show>
          </div>
        </Portal>
      </Show>
    </>
  );
}
