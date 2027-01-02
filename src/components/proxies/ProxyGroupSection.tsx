import { createEffect, createMemo, createSignal, For, Show, onCleanup, untrack } from "solid-js";
import { usePageVisible } from "../layout/pageLifecycle";
import { t } from "../../i18n";
import type { ProxyNodeDto } from "../../ipc/types";
import { maskProxyNode, maskProxyGroup } from "../../stores/privacyStore";
import {
  groupSort,
  handleSelectProxyNode,
  handleTestGroupDelay,
  handleTestSingleNode,
  handleToggleFavoriteNode,
  isGroupExpanded,
  nodeDelays,
  switchingGroups,
  testingGroups,
  testingNodes,
  timedOutNodes,
  toggleGroupCollapsed,
} from "../../stores/proxiesStore";
import {
  GROUP_PAGE_SIZE,
  filterAndSortGroupMembers,
  isBuiltinNode,
  isNestedGroup,
  pageLimitForIndex,
  resolveFinalNodeName,
  resolveNodeDelay as resolveNodeDelayWith,
} from "../../utils/proxies";
import {
  BoltIcon,
  CheckIcon,
  ChevronRightIcon,
  RefreshIcon,
  StarIcon,
} from "../common/Icons";

export interface GroupIndexEntry {
  group: ProxyNodeDto;
  originalIndex: number;
}

export interface LocateRequest {
  group: string;
  node: string;
  seq: number;
}

export function sameStringArray(a: string[] | undefined, b: string[]): boolean {
  if (!a || a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

export function readNodeDelay(name: string): number | undefined {
  return nodeDelays[name];
}

export function readNodeTimedOut(name: string): boolean {
  return Boolean(timedOutNodes[name]);
}

function resolveNodeDelay(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  depth = 0,
): number | undefined {
  return resolveNodeDelayWith(name, nodes, readNodeDelay, depth);
}

function cardMapKey(groupName: string, memberName: string): string {
  return `${groupName}\u0000${memberName}`;
}

function delayColor(delay?: number): string {
  if (!delay || delay <= 0) return "var(--label-tertiary)";
  if (delay < 150) return "var(--status-ok)";
  if (delay <= 400) return "var(--status-warn)";
  return "var(--status-danger)";
}

interface ProxyGroupSectionProps {
  groupName: string;
  disabled: boolean;
  showDetails?: (name: string) => void;
  entry: () => GroupIndexEntry | undefined;
  nodes: () => Record<string, ProxyNodeDto>;
  mode: () => string;
  needle: () => string;
  hideUnavailable: () => boolean;
  favoritesOnly: () => boolean;
  favoriteNodesSet: () => ReadonlySet<string>;
  locatedCardKey: () => string | null;
  locateRequest: () => LocateRequest | null;
  onLocateActive: (groupName: string, activeNodeName: string) => void;
  onClearLocateRequest: (seq: number) => void;
  onHighlightCard: (key: string) => void;
}

export function ProxyGroupSection(props: ProxyGroupSectionProps) {
  const cardRefs = new Map<string, HTMLElement>();
  const [visibleLimit, setVisibleLimit] = createSignal(GROUP_PAGE_SIZE);
  let lastHandledLocateSeq = 0;
  let locateRaf1 = 0;
  let locateRaf2 = 0;

  const cancelLocateFrames = () => {
    if (locateRaf1) {
      cancelAnimationFrame(locateRaf1);
      locateRaf1 = 0;
    }
    if (locateRaf2) {
      cancelAnimationFrame(locateRaf2);
      locateRaf2 = 0;
    }
  };

  onCleanup(() => {
    cancelLocateFrames();
    cardRefs.clear();
  });

  const group = () => props.entry()?.group;
  const sortMode = createMemo(() => groupSort(props.groupName));
  const [revealed, setRevealed] = createSignal<string>();
  const isSelectable = () => (group()?.nodeType ?? "").toLowerCase() === "selector";
  const expanded = createMemo(() => {
    const e = props.entry();
    if (!e) return false;
    return isGroupExpanded(props.groupName, e.originalIndex, props.mode());
  });

  // Per-group filtering and sorting: collapsed unfiltered groups skip sorting,
  // and delay updates only invalidate groups whose sort/filter reads those nodes.
  const members = createMemo<string[]>((prev) => {
    const g = group();
    if (!g) return prev && prev.length === 0 ? prev : [];
    const needle = props.needle();
    const onlyFavs = props.favoritesOnly();
    const hideBad = props.hideUnavailable();
    if (!expanded() && needle.length === 0 && !onlyFavs && !hideBad) {
      return sameStringArray(prev, g.all) ? prev! : g.all;
    }
    const next = filterAndSortGroupMembers({
      group: g,
      nodes: props.nodes(),
      needle,
      hideUnavailable: hideBad,
      favoritesOnly: onlyFavs,
      favoriteNodesSet: props.favoriteNodesSet(),
      sortMode: sortMode(),
      getDelay: readNodeDelay,
      isTimedOut: readNodeTimedOut,
    });
    const extra = revealed();
    if (extra && g.all.includes(extra) && !next.includes(extra)) return [extra, ...next];
    return sameStringArray(prev, next) ? prev! : next;
  });

  // Reset pagination when collapsed or when filter criteria change.
  createEffect(() => {
    if (!expanded()) {
      setVisibleLimit(GROUP_PAGE_SIZE);
    }
  });
  createEffect(() => {
    props.needle();
    props.favoritesOnly();
    props.hideUnavailable();
    setRevealed(undefined);
    setVisibleLimit(GROUP_PAGE_SIZE);
  });

  const pageVisible = usePageVisible();
  createEffect(() => {
    if (!pageVisible()) cancelLocateFrames();
  });

  // Auto-expand pagination and scroll once per explicit locate request.
  createEffect(() => {
    const req = props.locateRequest();
    if (!req || req.group !== props.groupName || req.seq === lastHandledLocateSeq) return;
    lastHandledLocateSeq = req.seq;
    const currentMembers = untrack(members);
    const currentLimit = untrack(visibleLimit);
    const idx = currentMembers.indexOf(req.node);
    if (idx < 0) setRevealed(req.node);
    if (idx >= 0) {
      const needed = pageLimitForIndex(idx, currentLimit, GROUP_PAGE_SIZE);
      if (needed > currentLimit) {
        setVisibleLimit(needed);
      }
    }
    props.onClearLocateRequest(req.seq);
    const key = cardMapKey(props.groupName, req.node);
    cancelLocateFrames();
    locateRaf1 = requestAnimationFrame(() => {
      locateRaf1 = 0;
      locateRaf2 = requestAnimationFrame(() => {
        locateRaf2 = 0;
        const el = cardRefs.get(key);
        if (el) {
          el.scrollIntoView({
            behavior: matchMedia("(prefers-reduced-motion:reduce)").matches ? "auto" : "smooth",
            block: "center",
          });
          props.onHighlightCard(key);
        }
      });
    });
  });

  const renderedMembers = createMemo<string[]>((prev) => {
    const next = members().slice(0, visibleLimit());
    return sameStringArray(prev, next) ? prev! : next;
  });
  const remainingCount = () => Math.max(0, members().length - renderedMembers().length);
  const nextBatchSize = () => Math.min(GROUP_PAGE_SIZE, remainingCount());

  const isTestingGroup = () => Boolean(testingGroups[props.groupName]);
  const nowName = () => group()?.now;
  const nowDelay = () => {
    const now = nowName();
    return now ? resolveNodeDelay(now, props.nodes()) : undefined;
  };
  const totalCount = () => group()?.all.length ?? 0;

  return (
    <Show when={group()}>
      {(g) => (
        <section class="macos-card proxy-group overflow-hidden">
          {/* Full-width Policy Group Header: hovering/clicking tints the entire top bar seamlessly */}
          <div
            role="button"
            tabIndex={0}
            aria-expanded={expanded()}
            onClick={() => toggleGroupCollapsed(props.groupName, expanded())}
            onKeyDown={(e) => {
              if (e.target !== e.currentTarget) return;
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                toggleGroupCollapsed(props.groupName, expanded());
              }
            }}
            class="proxy-group-header"
          >
            <div class="flex items-center gap-2 min-w-0">
              <ChevronRightIcon
                class={`w-3.5 h-3.5 shrink-0 transition-transform duration-150 opacity-65 ${
                  expanded() ? "rotate-90" : ""
                }`}
              />
              <span class="text-section font-semibold truncate">
                {maskProxyGroup(props.groupName)}
              </span>
              <span
                class="px-1.5 py-0.5 rounded text-micro font-medium shrink-0"
                style={{
                  background: isSelectable()
                    ? "var(--accent-soft)"
                    : "var(--surface-control)",
                  color: isSelectable() ? "var(--accent)" : "var(--label-secondary)",
                }}
              >
                {g().nodeType}
              </span>
              <span
                class="text-micro tabular-nums shrink-0"
                style={{ color: "var(--label-tertiary)" }}
              >
                {members().length === totalCount()
                  ? totalCount()
                  : `${members().length}/${totalCount()}`}
              </span>
            </div>

            <div class="flex items-center gap-2 shrink-0">
              <Show when={revealed()}>
                <button
                  type="button"
                  class="pico-btn"
                  onClick={(e) => {
                    e.stopPropagation();
                    setRevealed(undefined);
                  }}
                >
                  {t("proxies.restore")}
                </button>
              </Show>
              <Show when={nowName()}>
                {(activeName) => (
                  <button
                    type="button"
                    title={`${maskProxyNode(activeName())} · ${t("proxies.locateActive")}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      props.onLocateActive(props.groupName, activeName());
                    }}
                    class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-control max-w-[180px] sm:max-w-[260px] cursor-pointer transition-colors hover:bg-[var(--surface-control-hover)]"
                    style={{
                      background: "var(--surface-elevated)",
                    }}
                  >
                    <span
                      class="truncate font-medium"
                      style={{ color: "var(--label-primary)" }}
                    >
                      {maskProxyNode(activeName())}
                    </span>
                    <Show when={nowDelay()}>
                      {(d) => (
                        <span
                          class="text-micro font-medium tabular-nums shrink-0"
                          style={{ color: delayColor(d()) }}
                        >
                          {d()} ms
                        </span>
                      )}
                    </Show>
                  </button>
                )}
              </Show>

              <button
                type="button"
                disabled={props.disabled || isTestingGroup()}
                onClick={(e) => {
                  e.stopPropagation();
                  void handleTestGroupDelay(props.groupName);
                }}
                class="pico-btn !h-7"
              >
                <Show when={isTestingGroup()} fallback={<BoltIcon class="w-3 h-3" />}>
                  <RefreshIcon class="w-3 h-3 animate-spin" />
                </Show>
                <span>
                  {isTestingGroup() ? t("proxies.testing") : t("proxies.testGroup")}
                </span>
              </button>
            </div>
          </div>

          {/* Expanded Responsive Node Card Grid */}
          <Show when={expanded()}>
            <div
              class="px-3.5 pb-3.5 pt-2.5 border-t"
              style={{ "border-color": "var(--separator)" }}
            >
              <Show
                when={members().length > 0}
                fallback={
                  <div
                    class="py-5 text-center text-control"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("proxies.emptyFiltered")}
                  </div>
                }
              >
                <div
                  class="grid gap-2"
                  style={{
                    "grid-template-columns": "repeat(auto-fill, minmax(228px, 1fr))",
                  }}
                >
                  <For each={renderedMembers()}>
                    {(memberName) => {
                      const nodesMap = props.nodes;
                      const nodeInfo = () => nodesMap()[memberName];
                      const nested = () => isNestedGroup(memberName, nodesMap());
                      const resolvedLeaf = () =>
                        nested()
                          ? resolveFinalNodeName(memberName, nodesMap())
                          : undefined;
                      const delayTestTarget = () =>
                        nested() ? (resolvedLeaf() ?? memberName) : memberName;
                      const isSelected = () => nowName() === memberName;
                      const isTesting = () =>
                        Boolean(testingNodes[delayTestTarget()]) || isTestingGroup();
                      const isTimedOut = () => Boolean(timedOutNodes[delayTestTarget()]);
                      const delay = () => resolveNodeDelay(memberName, nodesMap());
                      const canSelect = () =>
                        !props.disabled &&
                        isSelectable() &&
                        !switchingGroups[props.groupName];
                      const refKey = cardMapKey(props.groupName, memberName);
                      const isLocated = () => props.locatedCardKey() === refKey;
                      const isFav = () => props.favoriteNodesSet().has(memberName);
                      const canFavorite = () => !isBuiltinNode(memberName);
                      const memberDisplay = () =>
                        nested()
                          ? maskProxyGroup(memberName)
                          : maskProxyNode(memberName);
                      const leafDisplay = () =>
                        resolvedLeaf() ? maskProxyNode(resolvedLeaf()!) : undefined;

                      return (
                        <div
                          ref={(el) => {
                            cardRefs.set(refKey, el);
                            onCleanup(() => {
                              if (cardRefs.get(refKey) === el) {
                                cardRefs.delete(refKey);
                              }
                            });
                          }}
                          role={isSelectable() ? "button" : undefined}
                          tabIndex={isSelectable() ? 0 : undefined}
                          title={
                            isSelectable()
                              ? leafDisplay()
                                ? `${memberDisplay()} → ${leafDisplay()}`
                                : memberDisplay()
                              : `${memberDisplay()} · ${t("proxies.readonlyGroup")}`
                          }
                          onClick={() => {
                            if (canSelect()) {
                              void handleSelectProxyNode(props.groupName, memberName);
                            }
                          }}
                          onKeyDown={(e) => {
                            if (e.target !== e.currentTarget) return;
                            if (canSelect() && (e.key === "Enter" || e.key === " ")) {
                              e.preventDefault();
                              void handleSelectProxyNode(props.groupName, memberName);
                            }
                          }}
                          class={`group/card relative overflow-hidden rounded-[10px] px-3 py-2.5 flex flex-col justify-between gap-2 transition-[background-color,box-shadow] ${
                            canSelect() ? "cursor-pointer" : "cursor-default"
                          }`}
                          style={{
                            background: isSelected()
                              ? "var(--accent-soft)"
                              : "var(--surface-elevated)",
                            "box-shadow": isLocated()
                              ? "inset 0 0 0 2px var(--accent)"
                              : isSelected()
                                ? "inset 0 0 0 1.5px var(--accent)"
                                : "inset 0 0 0 1px var(--separator)",
                          }}
                        >
                          {/* Row 1: Node Name + Favorite Star + Active Check */}
                          <div class="flex items-start justify-between gap-1.5 min-w-0">
                            <span
                              class="text-body font-medium line-clamp-2 break-words leading-snug"
                              style={{
                                color: isSelected()
                                  ? "var(--accent)"
                                  : "var(--label-primary)",
                              }}
                            >
                              {memberDisplay()}
                            </span>
                            <div class="flex items-center gap-1 shrink-0 mt-0.5">
                              <Show when={canFavorite()}>
                                <button
                                  type="button"
                                  title={
                                    isFav()
                                      ? t("proxies.favorites.remove")
                                      : t("proxies.favorites.add")
                                  }
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    void handleToggleFavoriteNode(memberName);
                                  }}
                                  class={`p-0.5 rounded transition-opacity cursor-pointer ${
                                    isFav()
                                      ? "opacity-100"
                                      : "opacity-0 group-hover/card:opacity-65 hover:!opacity-100"
                                  }`}
                                  style={{
                                    color: isFav()
                                      ? "var(--status-warn)"
                                      : "var(--label-tertiary)",
                                  }}
                                >
                                  <StarIcon class="w-3 h-3" filled={isFav()} />
                                </button>
                              </Show>
                              <Show when={isSelected()}>
                                <span style={{ color: "var(--accent)" }}>
                                  <CheckIcon class="w-3.5 h-3.5" />
                                </span>
                              </Show>
                            </div>
                          </div>

                          {/* Row 2: Protocol / Nested Leaf + Single-Node Delay Test Button */}
                          <div class="flex items-center justify-between gap-2 text-micro">
                            <div class="flex items-center gap-1 min-w-0">
                              <span
                                class="shrink-0"
                                style={{ color: "var(--label-tertiary)" }}
                              >
                                {nodeInfo()?.nodeType || "Proxy"}
                              </span>
                              <Show
                                when={nested() && leafDisplay()}
                                fallback={
                                  <Show when={!nested() && nodeInfo()?.udp}>
                                    <span
                                      class="px-1 py-0.5 rounded text-micro font-medium shrink-0 leading-none"
                                      style={{
                                        background: "var(--surface-control)",
                                        color: "var(--label-tertiary)",
                                      }}
                                    >
                                      UDP
                                    </span>
                                  </Show>
                                }
                              >
                                {(leaf) => (
                                  <span
                                    class="truncate"
                                    style={{ color: "var(--label-secondary)" }}
                                    title={leaf()}
                                  >
                                    · {leaf()}
                                  </span>
                                )}
                              </Show>
                            </div>

                            <Show
                              when={!isBuiltinNode(delayTestTarget())}
                              fallback={
                                <span
                                  class="text-micro tabular-nums"
                                  style={{ color: "var(--label-tertiary)" }}
                                >
                                  --
                                </span>
                              }
                            >
                              <button
                                type="button"
                                disabled={props.disabled || isTesting()}
                                title={t("proxies.testSingleHint")}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void handleTestSingleNode(delayTestTarget());
                                }}
                                class="min-w-[54px] text-right pl-1.5 py-0.5 rounded-md font-medium tabular-nums cursor-pointer hover:bg-[var(--surface-control)] transition-colors inline-flex items-center justify-end shrink-0"
                                style={{ color: delayColor(delay()) }}
                              >
                                <Show
                                  when={!isTesting()}
                                  fallback={
                                    <RefreshIcon class="w-3 h-3 animate-spin opacity-70" />
                                  }
                                >
                                  {delay()
                                    ? `${delay()} ms`
                                    : isTimedOut()
                                      ? t("proxies.timeout")
                                      : t("proxies.untested")}
                                </Show>
                              </button>
                            </Show>
                          </div>
                        </div>
                      );
                    }}
                  </For>
                </div>

                <Show when={remainingCount() > 0}>
                  <div
                    class="mt-2.5 pt-2 border-t flex items-center justify-between gap-2 text-control tabular-nums"
                    style={{ "border-color": "var(--separator-subtle)" }}
                  >
                    <span style={{ color: "var(--label-tertiary)" }}>
                      {renderedMembers().length} / {members().length}
                    </span>
                    <button
                      type="button"
                      class="pico-btn"
                      onClick={() => setVisibleLimit((n) => n + GROUP_PAGE_SIZE)}
                    >
                      {t("proxies.moreNodes").replace("{n}", String(nextBatchSize()))}
                    </button>
                  </div>
                </Show>
              </Show>
            </div>
          </Show>
        </section>
      )}
    </Show>
  );
}
