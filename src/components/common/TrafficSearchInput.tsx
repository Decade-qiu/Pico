import { createSignal } from "solid-js";
import { t } from "../../i18n";
import { privacyMode } from "../../stores/privacyStore";

export function TrafficSearchInput(props: {
  value: string;
  onInput: (value: string) => void;
  placeholder: string;
  class: string;
}) {
  const [editing, setEditing] = createSignal(false);
  const hidden = () => privacyMode() && !editing() && !!props.value;
  return (
    <input
      type={privacyMode() && editing() ? "password" : "text"}
      autocomplete="off"
      aria-label={props.placeholder}
      value={hidden() ? "" : props.value}
      onFocus={(e) => {
        setEditing(true);
        if (privacyMode()) e.currentTarget.select();
      }}
      onBlur={() => setEditing(false)}
      onInput={(e) => props.onInput(e.currentTarget.value)}
      placeholder={hidden() ? t("privacy.searchActive") : props.placeholder}
      class={props.class}
    />
  );
}
