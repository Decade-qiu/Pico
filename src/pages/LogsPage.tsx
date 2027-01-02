import { createVirtualizer } from "@tanstack/solid-virtual";
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import {
  CheckIcon,
  ChevronRightIcon,
  CopyIcon,
  LogsIcon,
  PauseIcon,
  PlayIcon,
  SearchIcon,
  TrashIcon,
} from "../components/common/Icons";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { t } from "../i18n";
import { controlLogs, detachLogView, nextLogBatch, openLogView } from "../ipc/commands";
import { logLevels, type LogAction, type LogBatch, type LogLevel } from "../ipc/types";
import { usePageVisible } from "../components/layout/pageLifecycle";
import { privacyMode } from "../stores/privacyStore";
import { filterLogs, formatLogsForCopy, formatLogTime, mergeLogBatch } from "../utils/logs";
import "../styles/profileControls.css";

const levelColor = {
  debug: "var(--label-secondary)", info: "var(--accent)", warning: "var(--status-warn)",
  error: "var(--status-danger)", fatal: "var(--status-danger)",
};
const rowHeight = 32;
const columns = "grid grid-cols-[104px_80px_minmax(0,1fr)] gap-3 px-5";

function useLogView() {
  const pageVisible = usePageVisible();
  const [batch, setBatch] = createSignal<LogBatch>();
  const [pending, setPending] = createSignal(false);
  const [failed, setFailed] = createSignal(false);
  const [revision, refresh] = createSignal(0);
  const retry = () => refresh((n) => n + 1);
  let control = (_action: LogAction) => {};

  createEffect(on([pageVisible, privacyMode, revision], ([visible]) => {
    setBatch(undefined);
    setPending(false);
    setFailed(false);
    if (!visible || !("__TAURI_INTERNALS__" in window)) return;

    let disposed = false;
    let reading = false;
    let view: number | undefined;
    const detach = () => {
      if (view !== undefined) void detachLogView(view).catch(() => {});
    };
    onCleanup(() => {
      disposed = true;
      detach();
    });

    function receive(data: LogBatch | null) {
      if (disposed) return;
      if (!data) {
        setFailed(true);
        return;
      }
      const merged = mergeLogBatch(batch(), data);
      if (!merged) return retry();
      setBatch(merged);
      if (!reading && merged.status !== "off") void read();
    }

    async function read() {
      reading = true;
      try {
        const cursor = batch()!.cursor;
        const next = await nextLogBatch(cursor);
        reading = false;
        if (disposed) return;
        if (next) receive(next);
        else {
          // A stop cancels the outstanding read. A rapid restart may already
          // have delivered its new cursor while this reply was in flight.
          const current = batch();
          if (current && current.cursor.epoch !== cursor.epoch && current.status !== "off") void read();
        }
      } catch {
        reading = false;
        if (!disposed) setFailed(true);
      }
    }

    control = async (action) => {
      const current = batch();
      if (disposed || !current || pending()) return;
      setPending(true);
      try {
        receive(await controlLogs(current.cursor, action));
      } catch {
        if (!disposed) setFailed(true);
      } finally {
        if (!disposed) setPending(false);
      }
    };

    void openLogView().then((initial) => {
      view = initial?.cursor.view;
      if (disposed) detach();
      else receive(initial);
    }).catch(() => {
      if (!disposed) setFailed(true);
    });
  }));
  return { batch, pending, failed, retry, run: (action: LogAction) => control(action) };
}

export default function LogsPage() {
  const { batch, pending, failed, retry, run } = useLogView();
  const [level, setLevel] = createSignal<LogLevel | "all">("all");
  const [search, setSearch] = createSignal("");
  const [debouncedSearch, setDebouncedSearch] = createSignal("");
  const [following, setFollowing] = createSignal(true);
  const [expandedSeq, setExpandedSeq] = createSignal<number | null>(null);
  const [copiedAll, setCopiedAll] = createSignal(false);
  const [listWidth, setListWidth] = createSignal(0);
  let copyAllTimer: number | undefined;
  onCleanup(() => window.clearTimeout(copyAllTimer));

  createEffect(() => {
    const q = search();
    if (!q.trim()) {
      setDebouncedSearch("");
      return;
    }
    const timer = window.setTimeout(() => setDebouncedSearch(q), 120);
    onCleanup(() => window.clearTimeout(timer));
  });

  createEffect(on(privacyMode, () => {
    setSearch("");
    setDebouncedSearch("");
    setExpandedSeq(null);
    setCopiedAll(false);
  }, { defer: true }));

  const status = () => batch()?.status ?? "off";
  const enabled = () => status() !== "off";
  const entries = createMemo(() => batch()?.entries ?? []);
  const rows = createMemo(() => filterLogs(entries(), level(), debouncedSearch()));
  const statusColor = () => status() === "live" ? "var(--status-ok)"
    : enabled() ? "var(--status-warn)" : "var(--label-tertiary)";

  let scroll!: HTMLDivElement;
  const virtual = createVirtualizer({
    get count() { return rows().length; },
    getScrollElement: () => scroll,
    getItemKey: (index) => rows()[index]?.seq ?? index,
    estimateSize: () => rowHeight,
    overscan: 6,
  });

  createEffect(() => {
    if (!scroll) return;
    const ro = new ResizeObserver((entries) => {
      const width = Math.floor(entries[0]?.contentRect.width ?? 0);
      if (width > 0) setListWidth(width);
    });
    ro.observe(scroll);
    onCleanup(() => ro.disconnect());
  });

  createEffect(on(expandedSeq, () => {
    queueMicrotask(() => virtual.measure());
  }, { defer: true }));

  // Anchor the paused viewport to the same entry as the ring rolls over.
  createEffect(on([rows, following], ([list, follow], previous) => {
    if (!list.length) return;
    if (follow) {
      scroll.scrollTop = scroll.scrollHeight;
    } else if (previous) {
      const evicted = previous[0].findIndex((r) => r.seq >= list[0].seq);
      if (evicted !== 0) scroll.scrollTop = Math.max(0, scroll.scrollTop - (evicted < 0 ? previous[0].length : evicted) * rowHeight);
    }
  }));

  function copyFilteredLogs() {
    const list = rows();
    if (!list.length) return;
    const text = formatLogsForCopy(list, (lvl) => t(`logs.${lvl}`), t("logs.typeOnly"));
    void navigator.clipboard.writeText(text).then(() => {
      setCopiedAll(true);
      window.clearTimeout(copyAllTimer);
      copyAllTimer = window.setTimeout(() => setCopiedAll(false), 1800);
    }).catch(() => {});
  }

  function toggleRow(seq: number, canExpand: boolean) {
    if (!canExpand || window.getSelection()?.toString()) return;
    setExpandedSeq((cur) => (cur === seq ? null : seq));
  }

  return (
    <>
      <UnifiedToolbar
        title={t("nav.logs")}
        leftExtra={
          <span role="status" class="flex items-center gap-1.5 text-control text-[var(--label-secondary)]">
            <span class="size-1.5 rounded-full" style={{ background: statusColor() }} />
            {t(`logs.${status()}`)}
          </span>
        }
        right={
          <label class="flex items-center gap-2 text-body font-medium">
            {t("logs.capture")}
            <button type="button" class="macos-switch disabled:opacity-45" role="switch"
              aria-label={t("logs.capture")} aria-checked={enabled()} disabled={!batch() || pending()}
              onClick={() => run(enabled() ? "stop" : "start")}>
              <span class="macos-switch-thumb" />
            </button>
          </label>
        }
      />
      <div class="flex items-center gap-2 px-5 py-3 text-control">
        <div class="macos-input flex flex-1 min-w-0 items-center gap-1.5 h-7 px-2 focus-within:ring-2 ring-[var(--accent-soft)]">
          <SearchIcon class="size-3.5 shrink-0 text-[var(--label-secondary)]" />
          <input type="search" class="flex-1 min-w-0 bg-transparent outline-none"
            aria-label={t("logs.search")} placeholder={t("logs.search")} value={search()}
            onInput={(e) => setSearch(e.currentTarget.value)} />
        </div>
        <select class="macos-input h-7 px-2" aria-label={t("logs.level")} value={level()}
          onChange={(e) => setLevel(e.currentTarget.value as LogLevel | "all")}>
          <option value="all">{t("logs.all")}</option>
          <For each={logLevels}>{(l) => <option value={l}>{t(`logs.${l}`)}</option>}</For>
        </select>
        <button type="button" class="pico-btn" onClick={() => setFollowing(!following())}>
          <Show when={following()} fallback={<PlayIcon class="size-3" />}><PauseIcon class="size-3" /></Show>
          {t(following() ? "logs.pause" : "logs.follow")}
        </button>
        <button type="button" class="pico-btn" disabled={!rows().length} onClick={copyFilteredLogs}>
          <Show when={copiedAll()} fallback={<CopyIcon class="size-3.5" />}>
            <CheckIcon class="size-3.5 text-[var(--status-ok)]" />
          </Show>
          {t(copiedAll() ? "logs.copied" : "logs.copy")}
        </button>
        <button type="button" class="pico-btn" disabled={!batch() || pending() || (!entries().length && !batch()?.dropped)}
          onClick={() => { setExpandedSeq(null); run("clear"); }}>
          <TrashIcon class="size-3.5" />{t("logs.clear")}
        </button>
      </div>
      <Show when={failed()}>
        <div role="alert" class="px-5 pb-2 text-control text-[var(--status-danger)]">
          {t("logs.errorState")} <button type="button" class="pico-btn" onClick={retry}>{t("logs.retry")}</button>
        </div>
      </Show>
      <div class={`${columns} h-8 shrink-0 items-center bg-[var(--surface-subtle)] border-y border-[var(--separator)] text-control font-medium text-[var(--label-secondary)]`}>
        <span>{t("logs.time")}</span><span>{t("logs.level")}</span><span>{t("logs.message")}</span>
      </div>
      <div ref={scroll} class="flex-1 min-h-0 overflow-auto relative"
        onScroll={() => { if (following() && scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop > rowHeight) setFollowing(false); }}>
        <Show when={rows().length} fallback={
          <div class="absolute inset-0 flex flex-col items-center justify-center gap-2 px-6 text-center text-[var(--label-secondary)]">
            <LogsIcon class="size-9 mb-1 text-[var(--label-tertiary)]" />
            <p class="text-section font-medium text-[var(--label-primary)]">
              {t(entries().length ? "logs.noMatch" : enabled() ? "logs.noData" : "logs.empty")}
            </p>
            <Show when={!enabled() && !entries().length}><p class="text-body">{t("logs.startHint")}</p></Show>
          </div>
        }>
          <div class="relative select-text text-control" style={{ height: `${virtual.getTotalSize()}px` }}>
            <For each={virtual.getVirtualItems()}>{(item) => (
              <Show when={rows()[item.index]}>{(row) => {
                const isExpanded = () => expandedSeq() === row().seq;
                const [overflows, setOverflows] = createSignal(false);
                let msgEl: HTMLSpanElement | undefined;
                createEffect(() => {
                  row().payload;
                  row().reason;
                  listWidth();
                  if (isExpanded()) return;
                  queueMicrotask(() => {
                    if (msgEl) setOverflows(msgEl.scrollWidth > msgEl.clientWidth + 1);
                  });
                });
                const expandable = () => isExpanded() || overflows();
                return (
                  <div
                    data-index={item.index}
                    ref={(el) => queueMicrotask(() => virtual.measureElement(el))}
                    aria-expanded={expandable() ? isExpanded() : undefined}
                    onClick={() => toggleRow(row().seq, expandable())}
                    class={`${columns} group items-start absolute inset-x-0 top-0 py-1.5 min-h-[32px] border-b border-[var(--separator-subtle)] transition-colors ${expandable() ? "cursor-pointer" : ""} ${isExpanded() ? "bg-[var(--surface-subtle)]" : "hover:bg-[var(--surface-hover)]"}`}
                    style={{
                      transform: `translateY(${item.start}px)`,
                      "box-shadow": isExpanded() ? "inset 2px 0 0 var(--accent)" : undefined,
                    }}
                  >
                    <span class="font-mono tabular-nums text-[var(--label-secondary)] leading-5">{formatLogTime(row().time)}</span>
                    <span class="font-medium leading-5" style={{ color: levelColor[row().level] }}>{t(`logs.${row().level}`)}</span>
                    <div class="min-w-0 flex items-start gap-2">
                      <span
                        ref={msgEl}
                        class={`font-mono flex-1 min-w-0 leading-5 ${isExpanded() ? "whitespace-pre-wrap break-all" : "truncate"}`}
                      >
                        <Show when={row().payload} fallback={
                          <>
                            <b class="font-medium">[{row().kind}]</b> {row().reason}
                            <Show when={!row().reason}>
                              <span class="font-sans text-[var(--label-tertiary)]">{t("logs.typeOnly")}</span>
                            </Show>
                          </>
                        }>
                          {(text) => text()}
                        </Show>
                      </span>
                      <Show when={expandable()}>
                        <span
                          aria-hidden="true"
                          class={`mt-[3px] shrink-0 transition-transform duration-150 ${isExpanded() ? "rotate-90 text-[var(--label-secondary)]" : "text-[var(--label-tertiary)] group-hover:text-[var(--label-secondary)]"}`}
                        >
                          <ChevronRightIcon class="size-3.5" />
                        </span>
                      </Show>
                    </div>
                  </div>
                );
              }}</Show>
            )}</For>
          </div>
        </Show>
      </div>
      <footer class="flex items-center flex-wrap gap-x-4 gap-y-1 px-5 py-2 border-t border-[var(--separator)] text-control tabular-nums text-[var(--label-secondary)]">
        <span>{rows().length} / {entries().length}</span>
        <Show when={batch()?.dropped}>{(n) => <span class="text-[var(--status-warn)]">{t("logs.dropped").replace("{n}", String(n()))}</span>}</Show>
        <Show when={batch()?.truncated}>{(n) => <span class="text-[var(--status-warn)]">{t("logs.truncated").replace("{n}", String(n()))}</span>}</Show>
        <span class="ml-auto">{t("logs.notice")}</span>
      </footer>
    </>
  );
}
