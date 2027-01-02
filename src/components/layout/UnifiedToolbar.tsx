import { createContext, type Accessor, type JSX, Show, useContext } from "solid-js";
import { usePageActive } from "./pageLifecycle";
import { Portal } from "solid-js/web";

export const ToolbarHostContext = createContext<Accessor<HTMLDivElement | undefined>>(
  () => undefined
);

export const ToolbarWidthContext = createContext<Accessor<number>>(() => 900);

export function useToolbarWidth(): Accessor<number> {
  return useContext(ToolbarWidthContext);
}

interface UnifiedToolbarProps {
  title: string;
  leftExtra?: JSX.Element;
  center?: JSX.Element;
  right?: JSX.Element;
}

export function UnifiedToolbar(props: UnifiedToolbarProps) {
  const host = useContext(ToolbarHostContext);
  const isPageActive = usePageActive();

  const renderHeader = () => (
    <header data-tauri-drag-region class="macos-toolbar">
      {/* Left: page title + inline status */}
      <div data-tauri-drag-region class="flex items-center gap-2.5 min-w-0">
        <h1
          data-tauri-drag-region
          class="text-title font-semibold tracking-tight truncate"
          style={{ color: "var(--label-primary)" }}
        >
          {props.title}
        </h1>
        {props.leftExtra}
      </div>

      {/* Optional centered slot (e.g. native macOS Preferences segmented bar) */}
      <Show when={props.center}>
        {(center) => <div class="flex items-center justify-center shrink-0">{center()}</div>}
      </Show>

      {/* Right contextual controls */}
      <div class="flex items-center gap-2 shrink-0">{props.right}</div>
    </header>
  );

  return (
    <Show when={isPageActive()}>
      <Show when={host()} fallback={renderHeader()}>
        {(mount) => <Portal mount={mount()}>{renderHeader()}</Portal>}
      </Show>
    </Show>
  );
}
