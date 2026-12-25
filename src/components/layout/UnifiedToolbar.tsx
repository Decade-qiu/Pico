import { type JSX, Show } from "solid-js";
import { t } from "../../i18n";
import { sidebarCollapsed, toggleSidebar } from "../../stores/appStore";
import { SidebarToggleIcon } from "../common/Icons";

interface UnifiedToolbarProps {
  title: string;
  leftExtra?: JSX.Element;
  center?: JSX.Element;
  right?: JSX.Element;
}

export function UnifiedToolbar(props: UnifiedToolbarProps) {
  return (
    <header data-tauri-drag-region class="macos-toolbar">
      {/* Left: optional collapsed sidebar button + page title + inline status */}
      <div data-tauri-drag-region class="flex items-center gap-2.5 min-w-0 shrink-0">
        <Show when={sidebarCollapsed()}>
          <button
            type="button"
            onClick={toggleSidebar}
            title={t("sidebar.expand")}
            class="macos-icon-btn -ml-1.5"
          >
            <SidebarToggleIcon />
          </button>
        </Show>
        <h1
          data-tauri-drag-region
          class="text-[14.5px] font-semibold tracking-tight truncate"
          style={{ color: "var(--label-primary)" }}
        >
          {props.title}
        </h1>
        <Show when={props.leftExtra}>{props.leftExtra}</Show>
      </div>

      {/* Optional centered slot (e.g. native 3-tab macOS Preferences segmented bar) */}
      <Show when={props.center}>
        <div class="flex items-center justify-center shrink-0">{props.center}</div>
      </Show>

      {/* Right contextual controls */}
      <div class="flex items-center gap-2 shrink-0">{props.right}</div>
    </header>
  );
}
