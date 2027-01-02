import { createContext, createEffect, createMemo, onCleanup, useContext, type Accessor } from "solid-js";
import { windowVisible } from "../../stores/appStore";

// The toolbar follows navigation even while the native window is parked.
// Polling, subscriptions and canvas work additionally require a visible window.
export const PageActiveContext = createContext<Accessor<boolean>>(() => true);

export function usePageActive() {
  return useContext(PageActiveContext);
}

export function usePageVisible() {
  const active = usePageActive();
  return createMemo(() => active() && windowVisible());
}

// Reading scrollTop after display:none can return zero and force synchronous
// layout. Remember it as the user scrolls and repair it after reactivation.
export function preservePageScroll(visible: Accessor<boolean>, element: Accessor<HTMLElement | undefined>) {
  let top = 0;
  createEffect(() => {
    if (!visible()) return;
    const el = element();
    if (!el) return;
    const remember = () => { top = el.scrollTop; };
    const frame = top > 0 ? requestAnimationFrame(() => {
      if (el.scrollTop !== top) el.scrollTop = top;
    }) : undefined;
    el.addEventListener("scroll", remember, { passive: true });
    onCleanup(() => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      el.removeEventListener("scroll", remember);
    });
  });
}
