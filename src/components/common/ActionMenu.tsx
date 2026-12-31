import { For, onMount, onCleanup, Show, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { CheckIcon } from "./Icons";
import "../../styles/profileControls.css";

export type MenuAction = {
  label: string;
  run: () => void;
  checked?: boolean;
  danger?: boolean;
  divider?: boolean;
  disabled?: boolean;
};

export function ActionMenu(props: { anchor: HTMLElement; items: MenuAction[]; close: () => void }) {
  let menu!: HTMLDivElement;
  let returnFocus = true;
  const buttons = () => Array.from(menu.querySelectorAll<HTMLButtonElement>("button:enabled"));
  onMount(() => {
    // The parent Show accessor is invalid by the time its cleanup runs.
    const anchor = props.anchor;
    const pos = anchor.getBoundingClientRect();
    menu.style.left =
      Math.max(8, Math.min(pos.right - menu.offsetWidth, window.innerWidth - menu.offsetWidth - 8)) +
      "px";
    menu.style.top =
      Math.max(8, Math.min(pos.bottom + 4, window.innerHeight - menu.offsetHeight - 8)) + "px";
    buttons()[0]?.focus();
    const outside = (e: Event) => {
      if (!menu.contains(e.target as Node) && !anchor.contains(e.target as Node)) {
        returnFocus = false;
        props.close();
      }
    };
    const onBlur = () => {
      returnFocus = false;
      props.close();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", props.close);
    window.addEventListener("blur", onBlur);
    onCleanup(() => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", props.close);
      window.removeEventListener("blur", onBlur);
      if (returnFocus && anchor.isConnected) {
        anchor.focus({ preventScroll: true });
      }
    });
  });
  return (
    <Portal>
      <div
        role="menu"
        ref={menu}
        class="pico-menu"
        onKeyDown={(e) => {
          const list = buttons();
          if (e.key === "Escape" || e.key === "Tab") {
            e.preventDefault();
            returnFocus = true;
            props.close();
          } else if (e.key === "Home") {
            e.preventDefault();
            list[0]?.focus();
          } else if (e.key === "End") {
            e.preventDefault();
            list[list.length - 1]?.focus();
          } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            list[
              (list.indexOf(document.activeElement as HTMLButtonElement) +
                (e.key === "ArrowUp" ? -1 : 1) +
                list.length) %
                list.length
            ]?.focus();
          }
        }}
      >
        <For each={props.items}>
          {(item) => (
            <button
              role={item.checked === undefined ? "menuitem" : "menuitemcheckbox"}
              aria-checked={item.checked}
              disabled={item.disabled}
              data-danger={item.danger}
              data-divider={item.divider}
              onClick={(event) => {
                returnFocus = event.detail === 0;
                props.close();
                item.run();
              }}
            >
              <span class="w-4 shrink-0">{item.checked && <CheckIcon />}</span>
              <span class="truncate">{item.label}</span>
            </button>
          )}
        </For>
      </div>
    </Portal>
  );
}

export function Sheet(props: {
  title: string;
  close: () => void;
  wide?: boolean;
  subtitle?: string;
  headerRight?: JSX.Element;
  children: JSX.Element;
  footer: JSX.Element;
}) {
  let dialog!: HTMLDialogElement;
  onMount(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.showModal();
    dialog.querySelector<HTMLElement>("[data-initial]")?.focus();
    onCleanup(() => {
      if (dialog.open) dialog.close();
      if (previous?.isConnected) {
        previous.focus({ preventScroll: true });
      }
    });
  });
  return (
    <Portal>
      <dialog
        ref={dialog}
        class="pico-sheet"
        data-wide={props.wide}
        aria-label={props.title}
        onCancel={(e) => {
          e.preventDefault();
          props.close();
        }}
      >
        <header class="pico-sheet-header">
          <div class="min-w-0">
            <h2 class="truncate">{props.title}</h2>
            <Show when={props.subtitle}>
              <p class="pico-subtitle truncate">{props.subtitle}</p>
            </Show>
          </div>
          <div class="flex items-center gap-2 shrink-0 empty:hidden">{props.headerRight}</div>
        </header>
        <section>{props.children}</section>
        <footer>{props.footer}</footer>
      </dialog>
    </Portal>
  );
}
