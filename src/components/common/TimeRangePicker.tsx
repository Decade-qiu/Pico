import { For } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import { customRange, preset, selectPreset, type TimePreset } from "../../stores/filterStore";

const PRESETS: { id: TimePreset; labelKey: I18nKey }[] = [
  { id: "1m", labelKey: "time.1m" },
  { id: "1h", labelKey: "time.1h" },
  { id: "today", labelKey: "time.today" },
  { id: "7d", labelKey: "time.7d" },
  { id: "30d", labelKey: "time.30d" },
];

export function TimeRangePicker() {
  return (
    <div class="macos-segmented">
      <For each={PRESETS}>
        {(item) => {
          const active = () => !customRange() && preset() === item.id;
          return (
            <button
              type="button"
              data-active={active()}
              onClick={() => selectPreset(item.id)}
              class="macos-segmented-btn"
            >
              {t(item.labelKey)}
            </button>
          );
        }}
      </For>
    </div>
  );
}
