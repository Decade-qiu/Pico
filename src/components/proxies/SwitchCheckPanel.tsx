import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { usePageVisible } from "../layout/pageLifecycle";
import { t } from "../../i18n";
import type { LiveConnItem } from "../../ipc/types";
import {
  maskAppName,
  maskDomain,
  maskProxyChain,
  maskProxyGroup,
  maskProxyNode,
} from "../../stores/privacyStore";
import {
  handleCloseSwitchConnections,
  handleDismissSwitchCheck,
  handleInspectSwitchConnections,
  setSwitchCheckOpen,
  switchCheckLoading,
  switchCheckOpen,
  switchCheckReport,
  switchCheckSummary,
} from "../../stores/proxiesStore";
import { formatBytes, formatCompactBytes } from "../../utils/format";
import { AppIcon } from "../common/AppIcon";
import {
  ArrowRightIcon,
  ChevronRightIcon,
  CloseIcon,
  RefreshIcon,
  WarningIcon,
} from "../common/Icons";

type CheckTab = "stale" | "new";

export function SwitchCheckPanel() {
  const [activeTab, setActiveTab] = createSignal<CheckTab>("stale");
  const [selectedIds, setSelectedIds] = createSignal<string[]>([]);
  const [confirmingClose, setConfirmingClose] = createSignal(false);
  const [closing, setClosing] = createSignal(false);

  const summary = () => switchCheckReport()?.summary ?? switchCheckSummary();
  const report = () => switchCheckReport();
  const pageVisible = usePageVisible();
  const [remainingMin, setRemainingMin] = createSignal(0);
  createEffect(() => {
    if (!pageVisible()) {
      setConfirmingClose(false);
      setSelectedIds([]);
      return;
    }
    const expiresAt = summary()?.expiresAt;
    if (!expiresAt) return;
    let timer: number;
    const update = () => {
      const left = expiresAt * 1000 - Date.now();
      const minutes = Math.max(0, Math.ceil(left / 60000));
      setRemainingMin(minutes);
      if (minutes > 0) {
        timer = window.setTimeout(update, left - (minutes - 1) * 60000);
      } else {
        setSelectedIds([]);
        setConfirmingClose(false);
      }
    };
    update();
    onCleanup(() => window.clearTimeout(timer));
  });
  const status = () => remainingMin() === 0 ? "expired" : report()?.status ?? "active";
  const isInvalidated = () => status() === "expired" || status() === "reconnected";

  // Keep selected IDs pruned to currently present stale connections & reset confirmation on snapshot change
  createEffect(() => {
    const stale = report()?.staleConnections ?? [];
    const validSet = new Set(stale.map((c) => c.id));
    setSelectedIds((prev) => prev.filter((id) => validSet.has(id)));
    setConfirmingClose(false);
  });

  const staleList = createMemo(() => report()?.staleConnections ?? []);
  const newList = createMemo(() => report()?.newConnections ?? []);
  const staleCount = () => report()?.staleTotalCount ?? summary()?.preMatchedCount ?? 0;
  const newCount = () => report()?.newTotalCount ?? 0;
  const isTruncated = () => Boolean(report()?.truncated || summary()?.truncated);

  const allStaleSelected = createMemo(
    () => staleList().length > 0 && selectedIds().length === staleList().length
  );

  const toggleOne = (id: string) => {
    setConfirmingClose(false);
    setSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]
    );
  };

  const toggleAllStale = () => {
    setConfirmingClose(false);
    if (allStaleSelected()) {
      setSelectedIds([]);
    } else {
      setSelectedIds(staleList().map((c) => c.id));
    }
  };

  const handleConfirmClose = async () => {
    const ids = selectedIds();
    const check = report()?.summary;
    if (!check || isInvalidated() || ids.length === 0 || closing()) return;
    setClosing(true);
    try {
      await handleCloseSwitchConnections(check, ids);
      setSelectedIds([]);
      setConfirmingClose(false);
    } finally {
      setClosing(false);
    }
  };

  const remainingMinText = () =>
    t("proxies.switchCheck.ttlHint").replace("{m}", String(remainingMin()));

  const renderConnRow = (conn: LiveConnItem, selectable: boolean) => {
    const checked = () => selectedIds().includes(conn.id);
    const appDisplay = () => maskAppName(conn.appName);
    const targetDisplay = () => maskDomain(conn.target);
    const exitDisplay = () => maskProxyNode(conn.exitNode);
    const chainDisplay = () => maskProxyChain(conn.chain);

    return (
      <div
        onClick={() => {
          if (selectable) toggleOne(conn.id);
        }}
        class={`px-3 py-2 flex items-center gap-2.5 text-control border-b last:border-b-0 transition-colors ${
          selectable ? "cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.032]" : ""
        }`}
        style={{
          "border-color": "var(--separator-subtle)",
          background: selectable && checked() ? "var(--accent-soft)" : undefined,
        }}
      >
        <Show when={selectable}>
          <input
            type="checkbox"
            checked={checked()}
            onChange={() => toggleOne(conn.id)}
            onClick={(e) => e.stopPropagation()}
            class="rounded cursor-pointer shrink-0 accent-[var(--accent)]"
          />
        </Show>

        <AppIcon name={conn.appName} iconCache={conn.iconCache} size={20} />

        <div class="min-w-0 flex-1 grid grid-cols-12 gap-2 items-center">
          <div class="col-span-3 min-w-0">
            <div class="font-medium truncate" title={appDisplay()}>
              {appDisplay()}
            </div>
            <div class="text-micro" style={{ color: "var(--label-tertiary)" }}>
              {conn.protocol}
            </div>
          </div>

          <div class="col-span-5 min-w-0">
            <div class="font-mono text-control truncate" title={targetDisplay()}>
              {targetDisplay()}
            </div>
          </div>

          <div class="col-span-2 min-w-0">
            <span
              class="inline-block max-w-full truncate px-1.5 py-0.5 rounded text-micro font-medium"
              style={{
                background: conn.isProxy ? "var(--accent-soft)" : "var(--surface-control)",
                color: conn.isProxy ? "var(--accent)" : "var(--label-secondary)",
              }}
              title={chainDisplay()}
            >
              {exitDisplay()}
            </span>
          </div>

          <div class="col-span-2 text-right tabular-nums">
            <div class="font-semibold text-control">
              {formatBytes(conn.downBytes + conn.upBytes)}
            </div>
            <div class="text-micro flex items-center justify-end gap-1">
              <span style={{ color: "var(--list-down)" }}>
                ↓{formatCompactBytes(conn.downBytes)}
              </span>
              <span style={{ color: "var(--list-up)" }}>
                ↑{formatCompactBytes(conn.upBytes)}
              </span>
            </div>
          </div>
        </div>
      </div>
    );
  };

  return (
    <Show when={summary()}>
      {(sum) => (
        <Show when={switchCheckOpen() || (isInvalidated() && staleCount() > 0)} fallback={
          <Show when={staleCount()>0}>
            <div class="pico-note">{t("proxies.stale").replace("{n}",String(staleCount()))}
              <button class="pico-btn" onClick={()=>{setSwitchCheckOpen(true);void handleInspectSwitchConnections()}}>{t("proxies.inspect")}</button>
            </div>
          </Show>
        }>
        <section class="macos-card overflow-hidden text-control">
          {/* Compact Top Banner */}
          <div class="px-4 py-2.5 flex flex-wrap items-center justify-between gap-2.5">
            <div class="flex flex-wrap items-center gap-2 min-w-0">
              <span
                class="px-1.5 py-0.5 rounded text-micro font-semibold shrink-0"
                style={{
                  background: isInvalidated()
                    ? "var(--status-warn-soft)"
                    : staleCount() > 0
                    ? "var(--status-warn-soft)"
                    : "var(--status-ok-soft)",
                  color: isInvalidated()
                    ? "var(--status-warn)"
                    : staleCount() > 0
                    ? "var(--status-warn)"
                    : "var(--status-ok)",
                }}
              >
                {t("proxies.switchCheck.badge")}
              </span>

              <span class="font-semibold truncate max-w-[140px]">
                {maskProxyGroup(sum().group)}
              </span>

              <span
                class="inline-flex items-center gap-1 text-control min-w-0"
                style={{ color: "var(--label-secondary)" }}
              >
                <Show when={sum().fromNode}>
                  {(from) => (
                    <>
                      <span class="truncate max-w-[120px]">{maskProxyNode(from())}</span>
                      <ArrowRightIcon class="w-2.5 h-2.5 shrink-0 opacity-70" />
                    </>
                  )}
                </Show>
                <span
                  class="font-medium truncate max-w-[130px]"
                  style={{ color: "var(--accent)" }}
                >
                  {maskProxyNode(sum().toNode)}
                </span>
              </span>

              <Show
                when={!isInvalidated()}
                fallback={
                  <span
                    class="inline-flex items-center gap-1 text-control font-medium"
                    style={{ color: "var(--status-warn)" }}
                  >
                    <WarningIcon class="w-3 h-3 shrink-0" />
                    <span>
                      {status() === "reconnected"
                        ? t("proxies.switchCheck.reconnected")
                        : t("proxies.switchCheck.expired")}
                    </span>
                  </span>
                }
              >
                <span
                  class="text-control tabular-nums"
                  style={{ color: "var(--label-secondary)" }}
                >
                  · {t("proxies.switchCheck.staleCount").replace("{n}", String(staleCount()))}
                  {" · "}
                  {t("proxies.switchCheck.newCount").replace("{n}", String(newCount()))}
                </span>
              </Show>
            </div>

            <div class="flex items-center gap-1.5 shrink-0">
              <Show when={!isInvalidated()}>
                <button
                  type="button"
                  disabled={switchCheckLoading()}
                  onClick={() => void handleInspectSwitchConnections()}
                  title={t("filter.refresh")}
                  class="macos-icon-btn !w-7 !h-7"
                >
                  <RefreshIcon
                    class={`w-3 h-3 ${switchCheckLoading() ? "animate-spin" : ""}`}
                  />
                </button>
                <button
                  type="button"
                  onClick={() => {
                    const next = !switchCheckOpen();
                    setSwitchCheckOpen(next);
                    if (next) void handleInspectSwitchConnections();
                  }}
                  class="pico-btn !h-7"
                  data-active={switchCheckOpen()}
                >
                  <span>
                    {switchCheckOpen()
                      ? t("proxies.switchCheck.hide")
                      : t("proxies.switchCheck.inspect")}
                  </span>
                  <ChevronRightIcon
                    class={`w-2.5 h-2.5 transition-transform duration-150 ${
                      switchCheckOpen() ? "rotate-90" : ""
                    }`}
                  />
                </button>
              </Show>

              <button
                type="button"
                onClick={() => void handleDismissSwitchCheck()}
                title={t("proxies.switchCheck.dismiss")}
                class="macos-icon-btn !w-7 !h-7"
              >
                <CloseIcon class="w-3 h-3" />
              </button>
            </div>
          </div>

          {/* Expanded Post-Switch Inspector */}
          <Show when={switchCheckOpen() && !isInvalidated()}>
            <div
              class="border-t px-4 py-3 space-y-2.5"
              style={{
                "border-color": "var(--separator)",
                background: "var(--surface-subtle)",
              }}
            >
              {/* Controls Row: Stale vs New Tabs + Default-Keep Hint + TTL */}
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="flex items-center gap-2 flex-wrap">
                  <div class="macos-segmented">
                    <button
                      type="button"
                      data-active={activeTab() === "stale"}
                      onClick={() => setActiveTab("stale")}
                      class="macos-segmented-btn !py-0.5 !px-2.5 tabular-nums"
                    >
                      {t("proxies.switchCheck.tabStale")} ({staleCount()})
                    </button>
                    <button
                      type="button"
                      data-active={activeTab() === "new"}
                      onClick={() => setActiveTab("new")}
                      class="macos-segmented-btn !py-0.5 !px-2.5 tabular-nums"
                    >
                      {t("proxies.switchCheck.tabNew")} ({newCount()})
                    </button>
                  </div>
                  <span class="text-micro" style={{ color: "var(--label-tertiary)" }}>
                    {t("proxies.switchCheck.defaultKeepHint")}
                  </span>
                </div>

                <span
                  class="text-micro tabular-nums"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {remainingMinText()}
                </span>
              </div>

              {/* 2,000-entry Truncation Warning */}
              <Show when={isTruncated()}>
                <div
                  class="px-3 py-1.5 rounded-lg text-control flex items-center gap-1.5"
                  style={{
                    background: "var(--status-warn-soft)",
                    color: "var(--status-warn)",
                  }}
                >
                  <WarningIcon class="w-3.5 h-3.5 shrink-0" />
                  <span>{t("proxies.switchCheck.truncatedWarn")}</span>
                </div>
              </Show>

              {/* Stale Tab Actions Bar + Mandatory Two-Step Confirmation */}
              <Show when={activeTab() === "stale" && staleList().length > 0}>
                <div class="flex flex-wrap items-center justify-between gap-2">
                  <label class="inline-flex items-center gap-1.5 text-control cursor-pointer select-none">
                    <input
                      type="checkbox"
                      checked={allStaleSelected()}
                      onChange={toggleAllStale}
                      class="rounded cursor-pointer accent-[var(--accent)]"
                    />
                    <span style={{ color: "var(--label-secondary)" }}>
                      {t("proxies.switchCheck.selectAllStale")} ({selectedIds().length}/
                      {staleList().length})
                    </span>
                  </label>

                  <Show
                    when={!confirmingClose()}
                    fallback={
                      <div class="flex items-center gap-2">
                        <span
                          class="text-control font-medium"
                          style={{ color: "var(--status-danger)" }}
                        >
                          {t("proxies.switchCheck.confirmPrompt").replace(
                            "{n}",
                            String(selectedIds().length)
                          )}
                        </span>
                        <button
                          type="button"
                          disabled={closing()}
                          onClick={() => setConfirmingClose(false)}
                          class="px-2 py-1 rounded-md text-control font-medium cursor-pointer"
                          style={{
                            background: "var(--surface-control)",
                            color: "var(--label-secondary)",
                          }}
                        >
                          {t("time.cancel")}
                        </button>
                        <button
                          type="button"
                          disabled={closing()}
                          onClick={() => void handleConfirmClose()}
                          class="px-2.5 py-1 rounded-md text-control font-medium text-white cursor-pointer disabled:opacity-50"
                          style={{ background: "var(--status-danger)" }}
                        >
                          {t("proxies.switchCheck.confirmAction")} ({selectedIds().length})
                        </button>
                      </div>
                    }
                  >
                    <button
                      type="button"
                      disabled={selectedIds().length === 0}
                      onClick={() => setConfirmingClose(true)}
                      class="px-2.5 py-1 rounded-lg text-control font-medium cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed transition-colors"
                      style={{
                        background: "var(--status-danger-soft)",
                        color: "var(--status-danger)",
                      }}
                    >
                      {t("proxies.switchCheck.closeSelected")} ({selectedIds().length})
                    </button>
                  </Show>
                </div>
              </Show>

              {/* Connection List */}
              <div
                class="no-scrollbar rounded-xl border overflow-hidden max-h-[240px] overflow-y-auto"
                style={{
                  background: "var(--surface-elevated)",
                  "border-color": "var(--separator)",
                }}
              >
                <Show
                  when={activeTab() === "stale"}
                  fallback={
                    <Show
                      when={newList().length > 0}
                      fallback={
                        <div
                          class="py-6 text-center text-control"
                          style={{ color: "var(--label-tertiary)" }}
                        >
                          {t("proxies.switchCheck.emptyNew")}
                        </div>
                      }
                    >
                      <For each={newList()}>{(c) => renderConnRow(c, false)}</For>
                    </Show>
                  }
                >
                  <Show
                    when={staleList().length > 0}
                    fallback={
                      <div
                        class="py-6 text-center text-control"
                        style={{ color: "var(--label-tertiary)" }}
                      >
                        {t("proxies.switchCheck.emptyStale")}
                      </div>
                    }
                  >
                    <For each={staleList()}>{(c) => renderConnRow(c, true)}</For>
                  </Show>
                </Show>
              </div>
            </div>
          </Show>
        </section>
        </Show>
      )}
    </Show>
  );
}
