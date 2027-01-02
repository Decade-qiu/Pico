import { createVirtualizer, observeElementOffset, observeElementRect } from "@tanstack/solid-virtual";
import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { t } from "../../i18n";
import type { LiveConnItem } from "../../ipc/types";
import {
  maskAppName,
  maskDomain,
  maskProcessName,
  maskProxyChain,
  maskProxyNode,
  maskRule,
} from "../../stores/privacyStore";
import {
  formatBytes,
  formatCompactBytes,
  formatDuration,
  formatRate,
} from "../../utils/format";
import { preservePageScroll, usePageVisible } from "../layout/pageLifecycle";
import { AppIcon } from "../common/AppIcon";
import { CopyRuleMenu } from "../common/CopyRuleMenu";
import { CloseIcon, CopyIcon, RouteIcon } from "../common/Icons";
import { dimensionFilter } from "../../stores/filterStore";
import { openEntityProfile } from "../../stores/profileStore";
import { isIpLiteral } from "../../utils/clashRule";

interface VirtualConnTableProps {
  items: LiveConnItem[];
  isClosedTab: boolean;
  onCloseConn: (id: string) => void;
}

export function VirtualConnTable(props: VirtualConnTableProps) {
  let scrollParentRef: HTMLDivElement | undefined;
  const pageVisible = usePageVisible();
  preservePageScroll(pageVisible, () => scrollParentRef);
  const [selectedId, setSelectedId] = createSignal<string | null>(null);

  const rowVirtualizer = createVirtualizer({
    get count() {
      return props.items.length;
    },
    getScrollElement: () => scrollParentRef ?? null,
    // Ignore display:none observations so virtual rows and their icons
    // stay mounted until the next real viewport measurement.
    observeElementRect: (instance, update) => observeElementRect(instance, (rect) => {
      if (rect.height > 0 && rect.width > 0) update(rect);
    }),
    // A pending scroll-end callback can run after the page is hidden.
    // Keep its cached offset instead of reading a false zero from WebKit.
    observeElementOffset: (instance, update) => observeElementOffset(instance, (offset, scrolling) => {
      if (pageVisible()) update(offset, scrolling);
      else update(instance.scrollOffset ?? 0, false);
    }),
    estimateSize: () => 48,
    overscan: 8,
    getItemKey: (index) => props.items[index]?.id ?? index,
  });

  createEffect(() => {
    if (!pageVisible()) return;
    const frame = requestAnimationFrame(() => {
      const height = scrollParentRef?.clientHeight;
      if (height && height !== rowVirtualizer.scrollRect?.height) rowVirtualizer.measure();
    });
    onCleanup(() => cancelAnimationFrame(frame));
  });

  // Key the visible slice by connection, so a reorder moves its DOM and
  // only changed counters invalidate the formatting expressions.
  const [visibleRows, setVisibleRows] = createStore<(LiveConnItem & { top: number; height: number })[]>([]);
  createEffect(() => {
    const items = props.items;
    const rows = rowVirtualizer.getVirtualItems().flatMap(({ index, start, size }) =>
      items[index] ? [{ ...items[index], top: start, height: size }] : []
    );
    setVisibleRows(reconcile(rows, { key: "id" }));
  });

  const selectedConn = createMemo(() => {
    const id = selectedId();
    if (!id) return null;
    return props.items.find((i) => i.id === id) ?? null;
  });

  const nowSec = () => Math.floor(Date.now() / 1000);

  return (
    <div class="macos-card flex-1 flex flex-col overflow-hidden min-h-0">
      {/* Header */}
      <div
        class="connection-grid gap-2.5 px-4 py-2 text-control font-medium border-b shrink-0"
        style={{
          background: "var(--surface-subtle)",
          "border-color": "var(--separator)",
          color: "var(--label-tertiary)",
        }}
      >
        <div>{t("conn.col.app")}</div>
        <div>{t("conn.col.target")}</div>
        <div>{t("conn.col.proxy")}</div>
        <div class="text-right">
          {props.isClosedTab ? t("conn.col.duration") : t("conn.col.rate")}
        </div>
        <div class="text-right">{t("conn.col.total")}</div>
      </div>

      {/* Virtualized Body */}
      <div ref={scrollParentRef} class="flex-1 overflow-y-auto no-scrollbar min-h-0">
        <Show
          when={props.items.length > 0}
          fallback={
            <div
              class="h-44 flex items-center justify-center text-control"
              style={{ color: "var(--label-tertiary)" }}
            >
              {t("conn.empty")}
            </div>
          }
        >
          <div
            style={{
              height: `${rowVirtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            <For each={visibleRows}>
              {(row) => {
                const isSel = () => selectedId() === row.id;
                return (
                  <div
                    onClick={() =>
                      setSelectedId(isSel() ? null : row.id)
                    }
                    style={{
                      position: "absolute",
                      top: 0,
                      left: 0,
                      width: "100%",
                      height: `${row.height}px`,
                      transform: `translateY(${row.top}px)`,
                      "border-color": "var(--separator-subtle)",
                      background: isSel() ? "var(--accent-soft)" : undefined,
                    }}
                    class="connection-grid gap-2.5 items-center px-4 text-control border-b cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.035] transition-colors"
                  >
                    <div class="flex items-center gap-2 min-w-0">
                      <AppIcon
                        name={row.appName}
                        iconCache={row.iconCache}
                        size={22}
                      />
                      <div class="min-w-0">
                        <div
                          class="font-medium truncate leading-tight"
                          title={maskAppName(row.appName)}
                        >
                          {maskAppName(row.appName)}
                        </div>
                        <div
                          class="text-micro truncate mt-0.5"
                          style={{ color: "var(--label-tertiary)" }}
                        >
                          {row.protocol}
                          <Show
                            when={
                              row.rawProcess &&
                              row.rawProcess.toLowerCase() !==
                                row.appName.toLowerCase()
                            }
                          >
                            <span> · {maskProcessName(row.rawProcess)}</span>
                          </Show>
                        </div>
                      </div>
                    </div>

                    <div class="min-w-0">
                      <div
                        class="truncate font-mono text-control leading-tight"
                        title={maskDomain(row.target)}
                      >
                        {maskDomain(row.target)}
                      </div>
                      <div
                        class="text-micro truncate mt-0.5"
                        style={{ color: "var(--label-tertiary)" }}
                        title={
                          row.rule.toUpperCase() === "MATCH"
                            ? t("overview.matchTooltip")
                            : maskRule(row.rule)
                        }
                      >
                        {row.rule.toUpperCase() === "MATCH"
                          ? `Match (${t("overview.matchFallback")})`
                          : maskRule(row.rule)}
                      </div>
                    </div>

                    <div class="min-w-0">
                      <span
                        class="inline-block max-w-full truncate px-1.5 py-0.5 rounded text-micro font-medium"
                        style={{
                          background: row.isProxy
                            ? "var(--accent-soft)"
                            : "var(--surface-control)",
                          color: row.isProxy
                            ? "var(--accent)"
                            : "var(--label-secondary)",
                        }}
                        title={maskProxyChain(row.chain)}
                      >
                        {maskProxyNode(row.exitNode)}
                      </span>
                    </div>

                    <div class="text-right tabular-nums text-control">
                      <Show
                        when={!props.isClosedTab}
                        fallback={
                          <span style={{ color: "var(--label-secondary)" }}>
                            {formatDuration(
                              (row.closedTs ?? nowSec()) - row.startTs
                            )}
                          </span>
                        }
                      >
                        <div
                          class="font-medium leading-tight"
                          style={{ color: "var(--metric-down)" }}
                        >
                          ↓ {formatRate(row.downRate)}
                        </div>
                        <div
                          class="text-micro leading-tight mt-0.5 opacity-90"
                          style={{ color: "var(--metric-up)" }}
                        >
                          ↑ {formatRate(row.upRate)}
                        </div>
                      </Show>
                    </div>

                    <div class="flex items-center justify-end gap-2 tabular-nums">
                      <div class="text-right min-w-0">
                        <div class="font-semibold leading-tight">
                          {formatBytes(row.downBytes + row.upBytes)}
                        </div>
                        <div class="text-micro leading-tight mt-0.5 flex items-center justify-end gap-1.5 font-medium">
                          <span style={{ color: "var(--list-down)" }}>
                            ↓{formatCompactBytes(row.downBytes)}
                          </span>
                          <span style={{ color: "var(--list-up)" }}>
                            ↑{formatCompactBytes(row.upBytes)}
                          </span>
                        </div>
                      </div>
                      <Show when={!props.isClosedTab}>
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            props.onCloseConn(row.id);
                          }}
                          title={t("conn.closeSingle")}
                          class="p-1 rounded-md opacity-50 hover:opacity-100 hover:bg-red-500/12 hover:text-red-500 cursor-pointer transition-colors"
                        >
                          <CloseIcon class="w-3 h-3" />
                        </button>
                      </Show>
                    </div>
                  </div>
                );
              }}
            </For>
          </div>
        </Show>
      </div>

      {/* Pinned Connection Inspector Strip when a row is selected */}
      <Show when={selectedConn()}>
        {(conn) => (
          <div
            class="shrink-0 px-4 py-2 border-t flex flex-wrap items-center justify-between gap-3 text-control"
            style={{
              background: "var(--surface-subtle)",
              "border-color": "var(--separator)",
            }}
          >
            <div class="flex flex-wrap items-center gap-x-4 gap-y-1 min-w-0">
              <span class="truncate">
                <span style={{ color: "var(--label-tertiary)" }}>
                  {t("conn.detail.chain")}:{" "}
                </span>
                <span class="font-medium font-mono">{maskProxyChain(conn().chain)}</span>
              </span>
              <Show when={conn().rawProcess}>
                <span class="truncate">
                  <span style={{ color: "var(--label-tertiary)" }}>
                    {t("conn.detail.process")}:{" "}
                  </span>
                  <span class="font-mono">{maskProcessName(conn().rawProcess)}</span>
                </span>
              </Show>
              <span class="truncate">
                <span style={{ color: "var(--label-tertiary)" }}>
                  {t("conn.detail.rule")}:{" "}
                </span>
                <span class="font-mono">{maskRule(conn().rule)}</span>
              </span>
            </div>

            <div class="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={() =>
                  openEntityProfile({
                    entityType: "app",
                    appName: conn().appName,
                    label: conn().appName,
                    auditContext: {
                      intent: { kind: "rolling", preset: "24h" },
                      anchorTs: Math.floor(Date.now() / 1000),
                      filter: dimensionFilter("all", "all"),
                    },
                  })
                }
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-control font-medium border cursor-pointer transition-colors"
                style={{
                  background: "var(--surface-control)",
                  "border-color": "var(--separator)",
                  color: "var(--label-secondary)",
                }}
              >
                <RouteIcon class="w-3 h-3 opacity-80" />
                <span>{t("conn.detail.appProfile")}</span>
              </button>
              <button
                type="button"
                onClick={() =>
                  openEntityProfile({
                    entityType: "domain",
                    domain: conn().target,
                    label: conn().target,
                    auditContext: {
                      intent: { kind: "rolling", preset: "24h" },
                      anchorTs: Math.floor(Date.now() / 1000),
                      filter: dimensionFilter("all", "all"),
                    },
                  })
                }
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-control font-medium border cursor-pointer transition-colors"
                style={{
                  background: "var(--surface-control)",
                  "border-color": "var(--separator)",
                  color: "var(--label-secondary)",
                }}
              >
                <span>{t("conn.detail.domainProfile")}</span>
              </button>
              <CopyRuleMenu
                compact
                spec={
                  isIpLiteral(conn().target)
                    ? { kind: "ip_single", value: conn().target }
                    : { kind: "domain", value: conn().target }
                }
                extraTargets={[conn().chain.split(" > ")[0]]}
              />
              <button
                type="button"
                onClick={() => void navigator.clipboard?.writeText(maskDomain(conn().target))}
                title={t("ctx.copy")}
                class="macos-icon-btn !w-6 !h-6"
              >
                <CopyIcon class="w-3 h-3" />
              </button>
              <button
                type="button"
                onClick={() => setSelectedId(null)}
                class="macos-icon-btn !w-6 !h-6"
              >
                <CloseIcon class="w-3 h-3" />
              </button>
            </div>
          </div>
        )}
      </Show>
    </div>
  );
}
