import { createVirtualizer } from "@tanstack/solid-virtual";
import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  For,
  Index,
  onCleanup,
  onMount,
  Show,
} from "solid-js";
import type { ProcessQuery, ProcessRow, SystemSamples } from "../../ipc/types";
import { privacyMode } from "../../stores/privacyStore";
import { formatBytes } from "../../utils/format";
import { cpuTime, nextSort, type Sort } from "../../utils/systemMonitor";
import { CloseIcon, PauseIcon, PlayIcon, SearchIcon } from "../common/Icons";
import { label, pct, reason, SectionTitle, SortHeader } from "./common";
import { timeLabel } from "./Trend";

type Column = Exclude<keyof ProcessRow, "executable">;
type Mode = "cpu" | "memory" | "disk";
const layouts: Record<Mode, Column[]> = {
  cpu: ["name", "cpu", "cpuMs", "threads", "memory", "pid", "user"],
  memory: ["name", "memory", "threads", "cpu", "pid", "user"],
  disk: ["name", "written", "read", "cpu", "pid", "user"],
};
const titles: Partial<Record<Column, string>> = {
  name: "processName",
  user: "owner",
  read: "bytesRead",
  written: "bytesWritten",
};
const rowHeight = 27;
const PROCESS_WINDOW_LIMIT = 100;
const PROCESS_WINDOW_MARGIN = 24;

function cellTitle(row: ProcessRow, key: Column) {
  if (key === "name") return row.executable ? [row.name, row.executable].join("\n") : row.name;
  if (key === "user") return row.user ?? undefined;
}

function cell(row: ProcessRow, key: Column) {
  switch (key) {
    case "cpu":
      return pct(row.cpu);
    case "memory":
    case "read":
    case "written":
      return formatBytes(row[key]);
    case "cpuMs":
      return cpuTime(row.cpuMs);
    default:
      return row[key] ?? "—";
  }
}

type Props = {
  sample: SystemSamples["processes"];
  platform: string;
  active: boolean;
  connected: boolean;
  onToggle: (active: boolean) => void;
  onQueryChange: (query: Omit<ProcessQuery, "revision">) => void;
};

export function ProcessTable(props: Props) {
  return (
    <section class="res-card res-wide" id="res-processes">
      <Show
        when={props.active}
        fallback={
          <SectionTitle name="processes">
            <button
              class="res-process-toggle"
              aria-expanded={false}
              title={label("startList")}
              disabled={!props.connected}
              onClick={() => props.onToggle(true)}
            >
              <PlayIcon class="size-3.5" />
              {label("start")}
            </button>
          </SectionTitle>
        }
      >
        <ActiveProcesses {...props} />
      </Show>
    </section>
  );
}

// Mount the virtualizer, search shortcut and sorting only while sampling.
function ActiveProcesses(props: Props) {
  let scroll!: HTMLDivElement;
  let search!: HTMLInputElement;
  const [query, setQuery] = createSignal("");
  const [debouncedQuery, setDebouncedQuery] = createSignal("");
  const [mode, setMode] = createSignal<Mode>("cpu");
  const [order, setOrder] = createSignal<Sort<Column>>({ key: "cpu", desc: true });
  const [windowOffset, setWindowOffset] = createSignal(0);
  const list = createMemo(() => {
    const v = props.sample?.value;
    return v?.private === privacyMode() ? v : undefined;
  });
  const columns = createMemo(() =>
    layouts[mode()].filter((key) => {
      if (key === "user" || key === "threads") return !privacyMode() && props.platform === "macos";
      if (key === "pid") return !privacyMode();
      return true;
    }),
  );
  const matchedCount = () => list()?.matchedCount ?? list()?.rows.length ?? 0;
  const totalCount = () => list()?.totalCount ?? list()?.rows.length ?? 0;
  const rowAt = (index: number) => {
    const l = list();
    if (!l) return undefined;
    const rel = index - (l.offset ?? 0);
    return rel >= 0 && rel < l.rows.length ? l.rows[rel] : undefined;
  };
  const virtual = createVirtualizer({
    get count() {
      return matchedCount();
    },
    getScrollElement: () => scroll,
    estimateSize: () => rowHeight,
    overscan: 6,
  });
  const visible = () => virtual.getVirtualItems();
  function switchMode(next: Mode) {
    batch(() => {
      setMode(next);
      setOrder({ key: next === "disk" ? "written" : next, desc: true });
    });
  }
  createEffect(() => {
    const q = query();
    if (!q) {
      setDebouncedQuery("");
      return;
    }
    const timer = window.setTimeout(() => setDebouncedQuery(q), 60);
    onCleanup(() => window.clearTimeout(timer));
  });
  createEffect(() => {
    privacyMode();
    batch(() => {
      setQuery("");
      setDebouncedQuery("");
      setWindowOffset(0);
      switchMode("cpu");
    });
  });
  createEffect(() => {
    debouncedQuery();
    order();
    setWindowOffset(0);
    if (scroll) scroll.scrollTop = 0;
  });
  // Shift the Rust-side Top-N / paged window when the user scrolls near its boundary.
  createEffect(() => {
    const items = visible();
    const total = matchedCount();
    const start = windowOffset();
    if (total === 0) {
      if (start !== 0) setWindowOffset(0);
      return;
    }
    const maxOffset = Math.max(0, total - PROCESS_WINDOW_LIMIT);
    if (start > maxOffset) {
      setWindowOffset(maxOffset);
      return;
    }
    if (!items.length) return;
    const first = items[0].index;
    const last = items[items.length - 1].index;
    const end = start + PROCESS_WINDOW_LIMIT;
    if ((first < start + PROCESS_WINDOW_MARGIN && start > 0) || (last >= end - PROCESS_WINDOW_MARGIN && end < total)) {
      const next = Math.max(0, Math.min(maxOffset, Math.floor(Math.max(0, first - 30) / 20) * 20));
      if (next !== start) setWindowOffset(next);
    }
  });
  createEffect(() => {
    if (!props.active || !props.connected) return;
    const currentOrder = order();
    props.onQueryChange({
      query: debouncedQuery(),
      sortBy: currentOrder.key,
      desc: currentOrder.desc,
      offset: windowOffset(),
      limit: PROCESS_WINDOW_LIMIT,
    });
  });
  onMount(() => {
    const focusSearch = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "f" || event.defaultPrevented)
        return;
      event.preventDefault();
      search.focus();
      search.select();
    };
    window.addEventListener("keydown", focusSearch);
    onCleanup(() => window.removeEventListener("keydown", focusSearch));
  });
  const searchLabel = () =>
    label(privacyMode() ? "findAlias" : props.platform === "macos" ? "findProcess" : "findPid");
  return (
    <>
      <SectionTitle name="processes">
        <div class="res-actions">
          <button
            class="res-process-toggle"
            aria-expanded={true}
            title={label("pauseList")}
            onClick={() => props.onToggle(false)}
          >
            <PauseIcon class="size-3.5" />
            {label("pause")}
          </button>
          <div class="macos-segmented">
            <For each={["cpu", "memory", "disk"] as const}>
              {(key) => (
                <button
                  class="macos-segmented-btn"
                  data-active={mode() === key}
                  onClick={() => switchMode(key)}
                >
                  {label(key)}
                </button>
              )}
            </For>
          </div>
          <div class="res-search">
            <SearchIcon class="size-3.5 shrink-0" />
            <input
              ref={search}
              type="text"
              role="searchbox"
              autocomplete="off"
              spellcheck={false}
              aria-keyshortcuts="Meta+F Control+F"
              aria-label={searchLabel()}
              placeholder={searchLabel()}
              value={query()}
              onInput={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === "Escape") setQuery("");
              }}
            />
            <Show when={query()}>
              <button
                aria-label={label("clear")}
                onClick={() => {
                  setQuery("");
                  search.focus();
                }}
              >
                <CloseIcon class="size-3" />
              </button>
            </Show>
          </div>
        </div>
      </SectionTitle>
      <div ref={scroll} class="res-table-wrap res-process-list" tabindex="0">
        <table aria-label={label("processes")} aria-rowcount={matchedCount() + 1}>
          <colgroup>
            <For each={columns()}>{(key) => <col data-col={key} />}</For>
          </colgroup>
          <thead>
            <tr>
              <For each={columns()}>
                {(key) => (
                  <SortHeader
                    name={titles[key] ?? key}
                    active={order().key === key}
                    desc={order().desc}
                    sort={() => setOrder((prev) => nextSort(prev, key))}
                  />
                )}
              </For>
            </tr>
          </thead>
          <tbody>
            <tr aria-hidden="true" style={{ height: (visible()[0]?.start ?? 0) + "px" }} />
            <Index each={visible()}>
              {(item) => {
                const row = () => rowAt(item().index);
                return (
                  <Show
                    when={row()}
                    fallback={
                      <tr
                        aria-hidden="true"
                        data-stripe={item().index % 2 === 1}
                        style={{ height: rowHeight + "px" }}
                      >
                        <td colspan={columns().length} />
                      </tr>
                    }
                  >
                    {(r) => (
                      <tr
                        aria-rowindex={item().index + 2}
                        data-stripe={item().index % 2 === 1}
                        style={{ height: rowHeight + "px" }}
                      >
                        <For each={columns()}>
                          {(key) => <td title={cellTitle(r(), key)}>{cell(r(), key)}</td>}
                        </For>
                      </tr>
                    )}
                  </Show>
                );
              }}
            </Index>
            <tr
              aria-hidden="true"
              style={{ height: Math.max(0, virtual.getTotalSize() - (visible().at(-1)?.end ?? 0)) + "px" }}
            />
          </tbody>
        </table>
        <Show when={!matchedCount()}>
          <p class="res-empty">{list() ? label("noProcesses") : reason(props.sample)}</p>
        </Show>
      </div>
      <div class="res-row res-table-note">
        <small>
          {label("rankNote")} · {label("coreNote")} · {label(list()?.basis ?? "rss")}
        </small>
        <small>
          {query().trim() && matchedCount() + " / "}
          {totalCount()} · {timeLabel(props.sample?.sampledAtMs)}
        </small>
      </div>
    </>
  );
}
