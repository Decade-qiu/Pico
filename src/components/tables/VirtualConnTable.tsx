import { createVirtualizer } from "@tanstack/solid-virtual";
import { createMemo, createSignal, For, Show } from "solid-js";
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
  const [selectedId, setSelectedId] = createSignal<string | null>(null);

  const rowVirtualizer = createVirtualizer({
    get count() {
      return props.items.length;
    },
    getScrollElement: () => scrollParentRef ?? null,
    estimateSize: () => 48,
    overscan: 12,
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
        class="grid grid-cols-12 gap-2.5 px-4 py-2 text-[11px] font-medium border-b shrink-0"
        style={{
          background: "var(--surface-subtle)",
          "border-color": "var(--separator)",
          color: "var(--label-tertiary)",
        }}
      >
        <div class="col-span-2">{t("conn.col.app")}</div>
        <div class="col-span-4">{t("conn.col.target")}</div>
        <div class="col-span-2">{t("conn.col.proxy")}</div>
        <div class="col-span-2 text-right">
          {props.isClosedTab ? t("conn.col.duration") : t("conn.col.rate")}
        </div>
        <div class="col-span-2 text-right">{t("conn.col.total")}</div>
      </div>

      {/* Virtualized Body */}
      <div ref={scrollParentRef} class="flex-1 overflow-y-auto no-scrollbar min-h-0">
        <Show
          when={props.items.length > 0}
          fallback={
            <div
              class="h-44 flex items-center justify-center text-xs"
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
            <For each={rowVirtualizer.getVirtualItems()}>
              {(vRow) => {
                const item = () => props.items[vRow.index];
                return (
                  <Show when={item()}>
                    {(conn) => {
                      const isSel = () => selectedId() === conn().id;
                      return (
                        <div
                          onClick={() =>
                            setSelectedId(isSel() ? null : conn().id)
                          }
                          style={{
                            position: "absolute",
                            top: 0,
                            left: 0,
                            width: "100%",
                            height: `${vRow.size}px`,
                            transform: `translateY(${vRow.start}px)`,
                            "border-color": "var(--separator-subtle)",
                            background: isSel() ? "var(--accent-soft)" : undefined,
                          }}
                          class="grid grid-cols-12 gap-2.5 items-center px-4 text-xs border-b cursor-pointer hover:bg-black/[0.024] dark:hover:bg-white/[0.035] transition-colors"
                        >
                          <div class="col-span-2 flex items-center gap-2 min-w-0">
                            <AppIcon
                              name={conn().appName}
                              iconCache={conn().iconCache}
                              size={22}
                            />
                            <div class="min-w-0">
                              <div
                                class="font-medium truncate leading-tight"
                                title={maskAppName(conn().appName)}
                              >
                                {maskAppName(conn().appName)}
                              </div>
                              <div
                                class="text-[10px] truncate mt-0.5"
                                style={{ color: "var(--label-tertiary)" }}
                              >
                                {conn().protocol}
                                <Show
                                  when={
                                    conn().rawProcess &&
                                    conn().rawProcess.toLowerCase() !==
                                      conn().appName.toLowerCase()
                                  }
                                >
                                  <span> · {maskProcessName(conn().rawProcess)}</span>
                                </Show>
                              </div>
                            </div>
                          </div>

                          <div class="col-span-4 min-w-0">
                            <div
                              class="truncate font-mono text-[11.5px] leading-tight"
                              title={maskDomain(conn().target)}
                            >
                              {maskDomain(conn().target)}
                            </div>
                            <div
                              class="text-[10px] truncate mt-0.5"
                              style={{ color: "var(--label-tertiary)" }}
                              title={
                                conn().rule.toUpperCase() === "MATCH"
                                  ? t("overview.matchTooltip")
                                  : maskRule(conn().rule)
                              }
                            >
                              {conn().rule.toUpperCase() === "MATCH"
                                ? `Match (${t("overview.matchFallback")})`
                                : maskRule(conn().rule)}
                            </div>
                          </div>

                          <div class="col-span-2 min-w-0">
                            <span
                              class="inline-block max-w-full truncate px-1.5 py-0.5 rounded text-[11px] font-medium"
                              style={{
                                background: conn().isProxy
                                  ? "var(--accent-soft)"
                                  : "var(--surface-control)",
                                color: conn().isProxy
                                  ? "var(--accent)"
                                  : "var(--label-secondary)",
                              }}
                              title={maskProxyChain(conn().chain)}
                            >
                              {maskProxyNode(conn().exitNode)}
                            </span>
                          </div>

                          <div class="col-span-2 text-right tabular-nums text-[11px]">
                            <Show
                              when={!props.isClosedTab}
                              fallback={
                                <span style={{ color: "var(--label-secondary)" }}>
                                  {formatDuration(
                                    (conn().closedTs ?? nowSec()) - conn().startTs
                                  )}
                                </span>
                              }
                            >
                              <div
                                class="font-medium leading-tight"
                                style={{ color: "var(--metric-down)" }}
                              >
                                ↓ {formatRate(conn().downRate)}
                              </div>
                              <div
                                class="text-[10px] leading-tight mt-0.5 opacity-90"
                                style={{ color: "var(--metric-up)" }}
                              >
                                ↑ {formatRate(conn().upRate)}
                              </div>
                            </Show>
                          </div>

                          <div class="col-span-2 flex items-center justify-end gap-2 tabular-nums">
                            <div class="text-right min-w-0">
                              <div class="font-semibold leading-tight">
                                {formatBytes(conn().downBytes + conn().upBytes)}
                              </div>
                              <div class="text-[10px] leading-tight mt-0.5 flex items-center justify-end gap-1.5 font-medium">
                                <span style={{ color: "var(--list-down)" }}>
                                  ↓{formatCompactBytes(conn().downBytes)}
                                </span>
                                <span style={{ color: "var(--list-up)" }}>
                                  ↑{formatCompactBytes(conn().upBytes)}
                                </span>
                              </div>
                            </div>
                            <Show when={!props.isClosedTab}>
                              <button
                                type="button"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  props.onCloseConn(conn().id);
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
                  </Show>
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
            class="shrink-0 px-4 py-2 border-t flex flex-wrap items-center justify-between gap-3 text-[11px]"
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
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium border cursor-pointer transition-colors"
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
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium border cursor-pointer transition-colors"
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
