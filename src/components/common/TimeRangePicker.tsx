import { createMemo, For, onCleanup, onMount, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import type { RollingPreset } from "../../ipc/types";
import {
  rollingPreset,
  selectPreset,
  zoomRange,
} from "../../stores/filterStore";
import { CheckIcon, ChevronDownIcon, ClockIcon } from "./Icons";

const ROLLING_PRESETS: { id: RollingPreset; labelKey: I18nKey }[] = [
  { id: "1m", labelKey: "time.1m" },
  { id: "5m", labelKey: "time.5m" },
  { id: "1h", labelKey: "time.1h" },
  { id: "24h", labelKey: "time.24h" },
  { id: "7d", labelKey: "time.7d" },
  { id: "30d", labelKey: "time.30d" },
];

interface TimeRangePickerProps {
  compact?: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function TimeRangePicker(props: TimeRangePickerProps) {
  let wrapperRef: HTMLDivElement | undefined;

  const activeLabel = createMemo(() => {
    const preset = rollingPreset();
    const found = ROLLING_PRESETS.find((p) => p.id === preset);
    return found ? t(found.labelKey) : t("time.24h");
  });

  onMount(() => {
    const onDocMouseDown = (e: MouseEvent) => {
      if (!props.open) return;
      if (wrapperRef && !wrapperRef.contains(e.target as Node)) {
        props.onOpenChange(false);
      }
    };
    window.addEventListener("mousedown", onDocMouseDown);
    onCleanup(() => window.removeEventListener("mousedown", onDocMouseDown));
  });

  return (
    <div ref={wrapperRef} class="relative inline-flex items-center">
      <Show
        when={props.compact}
        fallback={
          <div class="macos-segmented">
            <For each={ROLLING_PRESETS}>
              {(item) => {
                const active = () => zoomRange() === null && rollingPreset() === item.id;
                return (
                  <button
                    type="button"
                    data-active={active()}
                    onClick={() => {
                      selectPreset(item.id);
                      props.onOpenChange(false);
                    }}
                    class="macos-segmented-btn"
                  >
                    {t(item.labelKey)}
                  </button>
                );
              }}
            </For>
          </div>
        }
      >
        <button
          type="button"
          onClick={() => props.onOpenChange(!props.open)}
          class="inline-flex items-center gap-1.5 px-2.5 py-[4px] rounded-[8px] text-[11.5px] font-medium cursor-pointer transition-colors border whitespace-nowrap"
          style={{
            background: props.open ? "var(--accent-soft)" : "var(--surface-control)",
            color: props.open ? "var(--accent)" : "var(--label-primary)",
            "border-color": props.open ? "var(--accent-border)" : "var(--separator)",
          }}
        >
          <ClockIcon class="w-3.5 h-3.5 opacity-80" />
          <span class="tabular-nums">{activeLabel()}</span>
          <ChevronDownIcon
            class={`w-3 h-3 opacity-75 transition-transform duration-150 ${
              props.open ? "rotate-180" : ""
            }`}
          />
        </button>

        <Show when={props.open}>
          <div
            class="macos-context-menu absolute right-0 top-full mt-1.5 z-50 !min-w-[132px] space-y-0.5 text-xs"
            onClick={(e) => e.stopPropagation()}
          >
            <For each={ROLLING_PRESETS}>
              {(item) => {
                const active = () => zoomRange() === null && rollingPreset() === item.id;
                return (
                  <button
                    type="button"
                    onClick={() => {
                      selectPreset(item.id);
                      props.onOpenChange(false);
                    }}
                    class="w-full px-2.5 py-1.5 rounded-md flex items-center justify-between gap-2 text-[11.5px] font-medium cursor-pointer transition-colors"
                    style={{
                      background: active() ? "var(--accent-soft)" : "transparent",
                      color: active() ? "var(--accent)" : "var(--label-primary)",
                    }}
                  >
                    <span class="tabular-nums">{t(item.labelKey)}</span>
                    <Show when={active()}>
                      <CheckIcon class="w-3 h-3 shrink-0" />
                    </Show>
                  </button>
                );
              }}
            </For>
          </div>
        </Show>
      </Show>
    </div>
  );
}
