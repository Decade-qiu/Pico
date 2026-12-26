import { batch, createEffect, createMemo, createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { locale, t } from "../../i18n";
import { getEntityProfile } from "../../ipc/commands";
import type { EntityProfileResponse, ObservedRouteDto, RelatedEntityDto } from "../../ipc/types";
import { inspectInConnections, setActivePage, windowVisible } from "../../stores/appStore";
import {
  activeDimensionFilter,
  applyOverviewContext,
  frozenAnchorTs,
  manualRefreshTick,
  rangeIntent,
  setChips,
  type FilterChip,
  zoomRange,
} from "../../stores/filterStore";
import {
  maskAppName,
  maskDomain,
  maskProcessName,
  maskProxyChain,
  maskProxyGroup,
  maskProxyNode,
  maskRule,
} from "../../stores/privacyStore";
import {
  closeEntityProfile,
  currentProfileTarget,
  popEntityProfile,
  profileStack,
  pushEntityProfile,
} from "../../stores/profileStore";
import { proxiesSnapshot } from "../../stores/proxiesStore";
import {
  detectChainDivergences,
  isIpLiteral,
  type ClashRuleSpec,
} from "../../utils/clashRule";
import { formatBytes, formatRangeDisplay, formatTrafficShare } from "../../utils/format";
import { AppIcon } from "../common/AppIcon";
import { CopyRuleMenu } from "../common/CopyRuleMenu";
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  ChevronRightIcon,
  CloseIcon,
  FilterIcon,
  RouteIcon,
} from "../common/Icons";

const DRIFT_PALETTE = ["var(--accent)", "var(--exit-indigo)", "var(--exit-purple)", "var(--status-warn)", "var(--exit-teal)"];

function exitColor(type: number, index = -1) {
  if (type === 0) return "var(--status-ok)";
  if (type === 2) return "var(--status-danger)";
  return DRIFT_PALETTE[index] ?? "var(--label-tertiary)";
}

export function EntityProfileDrawer() {
  const [profile, setProfile] = createSignal<EntityProfileResponse | null>(null);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal(false);
  let closeButton: HTMLButtonElement | undefined;

  let reqSeq = 0;

  // Release memory immediately when drawer closes or window hides (BG02 / BG07)
  createEffect(() => {
    const target = currentProfileTarget();
    const visible = windowVisible();
    if (!target || !visible) {
      reqSeq++;
      setProfile(null);
      setLoading(false);
      setError(false);
      return;
    }

    const audit = target.auditContext;
    const intent = audit?.intent ?? rangeIntent();
    const zoom = audit ? null : zoomRange();
    const anchor = audit?.anchorTs ?? frozenAnchorTs();
    const filter = audit?.filter ?? activeDimensionFilter();
    if (!audit) void manualRefreshTick();

    const seq = ++reqSeq;
    setProfile(null);
    setLoading(true);
    setError(false);

    void getEntityProfile({
      entityType: target.entityType,
      appId: target.appId ?? null,
      appKey: target.appKey ?? null,
      appName: target.appName ?? null,
      domain: target.domain ?? null,
      intent,
      zoom,
      anchorTs: anchor,
      filter,
    })
      .then((res) => {
        if (seq !== reqSeq) return;
        setProfile(res);
        setLoading(false);
      })
      .catch(() => {
        if (seq !== reqSeq) return;
        setError(true);
        setLoading(false);
      });
  });

  // Escape key closes drawer cleanly
  createEffect(() => {
    const previous = document.activeElement;
    closeButton?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector("[data-copy-rule-menu]")) return;
      if (e.key === "Tab") {
        const buttons = closeButton?.closest("aside")?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)");
        if (buttons?.length) {
          const first = buttons[0];
          const last = buttons[buttons.length - 1];
          if (!e.shiftKey && document.activeElement === last) {
            e.preventDefault();
            first.focus();
          } else if (e.shiftKey && document.activeElement === first) {
            e.preventDefault();
            last.focus();
          }
        }
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closeEntityProfile();
      }
    };
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => {
      reqSeq++;
      window.removeEventListener("keydown", onKey, true);
      if (previous instanceof HTMLElement) previous.focus({ preventScroll: true });
    });
  });

  const headerRuleSpec = createMemo<{ spec: ClashRuleSpec; disabledReason?: string } | null>(() => {
    const p = profile();
    if (!p) return null;
    if (p.entityType === "app") {
      const realProcs = p.subItems
        .map((s) => s.name.trim())
        .filter((s) => Boolean(s) && s.toLowerCase() !== "unknown");
      if (realProcs.length === 0) {
        return {
          spec: { kind: "process_list", values: [] },
          disabledReason: t("ruleCopy.processFallbackWarn"),
        };
      }
      if (realProcs.length === 1) {
        return { spec: { kind: "process", value: realProcs[0] } };
      }
      return { spec: { kind: "process_list", values: realProcs.slice(0, 5) } };
    }
    const dom = p.domain ?? p.displayName;
    if (!dom) return null;
    if (p.isIp || isIpLiteral(dom)) {
      return { spec: { kind: "ip_single", value: dom } };
    }
    return { spec: { kind: "domain_suffix", value: dom } };
  });

  const extraEntryGroups = createMemo(() => {
    const routes = profile()?.routes ?? [];
    return routes.map((r) => r.entryGroup).filter(Boolean);
  });

  const handleFilterInOverview = () => {
    const p = profile();
    if (!p) return;
    const audit = currentProfileTarget()?.auditContext;
    const chip: FilterChip | null = p.entityType === "app" && p.appId != null
      ? { kind: "app", id: p.appId, value: p.appKey ?? p.displayName, label: p.displayName }
      : p.domain ? { kind: "domain", value: p.domain, label: p.domain } : null;
    if (!chip) return;
    batch(() => {
      const selected: FilterChip = { ...chip, stableKey: chip.value, mode: "include" };
      if (audit) {
        applyOverviewContext({
          intent: audit.intent,
          trafficScope: audit.filter.trafficScope,
          protocolFilter: audit.filter.protocol ?? "all",
          chips: [selected],
        });
      } else {
        setChips((prev) => [
          ...prev.filter((c) => c.kind !== chip.kind || c.value !== chip.value),
          selected,
        ]);
      }
      closeEntityProfile();
      setActivePage("overview");
    });
  };

  const handleInspectLive = () => {
    const p = profile();
    if (!p) return;
    const term =
      p.entityType === "app" ? p.displayName : p.domain ?? p.displayName;
    closeEntityProfile();
    inspectInConnections(term);
  };

  const displayTitle = createMemo(() => {
    const p = profile();
    const target = currentProfileTarget();
    if (p) {
      return p.entityType === "app"
        ? maskAppName(p.displayName, p.appKey ?? p.displayName)
        : maskDomain(p.domain ?? p.displayName);
    }
    if (!target) return "";
    return target.entityType === "app"
      ? maskAppName(target.label, target.appKey ?? target.label)
      : maskDomain(target.domain ?? target.label);
  });

  const ipTag = () => {
    const p = profile();
    if (!p?.isIp) return "";
    if (p.ipClass === "fake_ip") return t("profile.tagFakeIp");
    return p.ipClass === "private" ? t("profile.tagPrivateIp") : t("profile.tagPureIp");
  };

  return (
    <div class="profile-overlay fixed inset-0 z-50 flex justify-end" onClick={closeEntityProfile}>
      <aside role="dialog" aria-modal="true" aria-labelledby="profile-title"
        class="profile-drawer flex flex-col h-full" onClick={(e) => e.stopPropagation()}>
        <header class="px-5 pt-4 pb-3 border-b border-[var(--separator)]">
          <div class="flex items-center gap-2.5">
            <Show when={profileStack().length > 1}>
              <button onClick={popEntityProfile} title={t("profile.back")} class="macos-icon-btn shrink-0">
                <ArrowLeftIcon class="size-4" />
              </button>
            </Show>
            <Show when={currentProfileTarget()?.entityType === "app"} fallback={
              <span class="size-9 rounded-[10px] grid place-items-center shrink-0 bg-[var(--accent-soft)] text-[var(--accent)]">
                <RouteIcon class="size-5" />
              </span>
            }>
              <AppIcon name={profile()?.displayName ?? currentProfileTarget()?.label ?? ""}
                stableKey={profile()?.appKey ?? currentProfileTarget()?.appKey ?? undefined}
                iconCache={profile()?.iconCache ?? undefined} size={36} />
            </Show>
            <div class="flex-1 min-w-0">
              <div class="flex gap-2 items-center">
                <h2 id="profile-title" class="text-[15px] font-semibold break-all leading-5 select-text"
                  classList={{ "font-mono": currentProfileTarget()?.entityType === "domain" }}>
                  {displayTitle()}
                </h2>
                <Show when={ipTag()}>
                  <span class="shrink-0 text-[10.5px] text-[var(--label-secondary)] bg-[var(--surface-control)] px-1.5 py-0.5 rounded">
                    {ipTag()}
                  </span>
                </Show>
              </div>
              <Show when={profile()}>
                {(p) => (
                  <div class="mt-0.5 text-[11px] text-[var(--label-secondary)] tabular-nums">
                    {formatRangeDisplay(p().range.effectiveStartTs, p().range.effectiveEndTs, locale(), p().range.bucketSec < 60)}
                  </div>
                )}
              </Show>
            </div>
            <button ref={closeButton} onClick={closeEntityProfile} title={t("profile.close")} class="macos-icon-btn shrink-0">
              <CloseIcon class="size-4" />
            </button>
          </div>
          <Show when={profile()}>
            <div class="profile-actions flex gap-2 mt-3">
              <button class="profile-action" disabled={!profile()?.domain && profile()?.appId == null}
                onClick={handleFilterInOverview}>
                <FilterIcon class="size-3.5" />{t("profile.filterInOverview")}
              </button>
              <button class="profile-action" onClick={handleInspectLive}>
                <ArrowRightIcon class="size-3.5" />{t("profile.inspectLive")}
              </button>
              <Show when={headerRuleSpec()}>
                {(rs) => (
                  <CopyRuleMenu spec={rs().spec} extraTargets={extraEntryGroups()}
                    disabledReason={rs().disabledReason} class="ml-auto" />
                )}
              </Show>
            </div>
          </Show>
        </header>
        <Show when={loading() || error()}>
          <div class="py-16 text-center text-xs text-[var(--label-secondary)]">
            {error() ? t("overview.queryFailed") : t("profile.loading")}
          </div>
        </Show>
        <Show when={profile()} keyed>
          {(p) => (
            <div class="profile-body flex-1 overflow-y-auto px-5 pb-5 tabular-nums text-xs">
              <Show when={p.totals.totalBytes > 0} fallback={
                <div class="py-16 text-center text-[var(--label-secondary)]">{t("profile.empty")}</div>
              }>
                <TrafficSummary data={p} />
                <ExitDistribution data={p} />
                <ProfileSection title={t("profile.routesTitle")} count={p.routes.length}>
                  <For each={p.routes} fallback={<p class="p-3 text-[var(--label-secondary)]">{t("profile.routesEmpty")}</p>}>
                    {(route) => <RouteRow route={route} />}
                  </For>
                </ProfileSection>
                <Show when={p.relatedEntities.length}>
                  <ProfileSection title={p.entityType === "app" ? t("profile.relatedDomains") : t("profile.relatedApps")}
                    count={p.relatedEntities.length}>
                    <For each={p.relatedEntities}>
                      {(item) => <RelatedRow item={item} isDomain={p.entityType === "app"} groups={extraEntryGroups()} />}
                    </For>
                  </ProfileSection>
                </Show>
                <Show when={!p.isIp && (p.subItemsArchived || p.subItems.length > 0)}>
                  <ProfileSection title={p.entityType === "app" ? t("profile.subProcesses") : t("profile.subDomains")}
                    count={p.subItemsArchived ? undefined : p.subItems.length}>
                    <Show when={!p.subItemsArchived} fallback={
                      <p class="p-3 text-[var(--label-secondary)]">{t("profile.subArchived")}</p>
                    }>
                      <For each={p.subItems}>
                        {(sub) => {
                          const proc = p.entityType === "app";
                          const label = () => proc ? maskProcessName(sub.name, sub.name) : maskDomain(sub.name);
                          return (
                            <div class="profile-row flex gap-3 items-center">
                              <span class="font-mono truncate flex-1 text-[11.5px]" title={label()}>{label()}</span>
                              <span class="text-[11px] text-[var(--label-secondary)]">
                                {t("profile.proxyRatio")} {formatTrafficShare(sub.proxyBytes, sub.totalBytes)}
                              </span>
                              <strong>{formatBytes(sub.totalBytes)}</strong>
                              <CopyRuleMenu compact spec={{ kind: proc ? "process" : "domain", value: sub.name }}
                                extraTargets={extraEntryGroups()} />
                            </div>
                          );
                        }}
                      </For>
                    </Show>
                  </ProfileSection>
                </Show>
              </Show>
            </div>
          )}
        </Show>
      </aside>
    </div>
  );
}

function ProfileSection(props: { title: string; count?: number; children: JSX.Element }) {
  return (
    <section class="mt-5">
      <h3 class="text-[12.5px] font-semibold mb-2">
        {props.title}
        <span class="ml-2 font-normal text-[11px] text-[var(--label-tertiary)]">{props.count}</span>
      </h3>
      <div class="profile-group">{props.children}</div>
    </section>
  );
}

function TrafficSummary(props: { data: EntityProfileResponse }) {
  const tot = props.data.totals;
  const down = tot.proxyDown + tot.directDown + tot.rejectDown + tot.unknownDown;
  const up = tot.proxyUp + tot.directUp + tot.rejectUp + tot.unknownUp;
  const segments = [
    { label: () => t("profile.proxyRatio"), bytes: tot.proxyUp + tot.proxyDown, color: exitColor(1, 0) },
    { label: () => t("profile.directRatio"), bytes: tot.directUp + tot.directDown, color: exitColor(0) },
    { label: () => t("profile.rejectRatio"), bytes: tot.rejectUp + tot.rejectDown, color: exitColor(2) },
    { label: () => t("profile.unknownRatio"), bytes: tot.unknownUp + tot.unknownDown, color: exitColor(3) },
  ].filter((s) => s.bytes > 0);

  return (
    <section class="pt-4">
      <div class="grid grid-cols-[1.3fr_1fr_1fr] items-baseline gap-3 text-[11px] text-[var(--label-secondary)]">
        <div>
          {t("profile.totalTraffic")}
          <div class="text-[22px] font-semibold tracking-tight text-[var(--label-primary)] mt-0.5">{formatBytes(tot.totalBytes)}</div>
        </div>
        <div>
          {t("overview.downLabel")}
          <div class="text-[16px] font-semibold text-[var(--list-down)] mt-1.5">{formatBytes(down)}</div>
        </div>
        <div>
          {t("overview.upLabel")}
          <div class="text-[16px] font-semibold text-[var(--list-up)] mt-1.5">{formatBytes(up)}</div>
        </div>
      </div>
      <div class="mt-3 mb-2 h-1.5 flex gap-px rounded-full overflow-hidden">
        <For each={segments}>
          {(segment) => <div style={{ flex: segment.bytes, background: segment.color }} />}
        </For>
      </div>
      <div class="flex flex-wrap items-center gap-x-3 gap-y-1 text-[11px] text-[var(--label-secondary)]">
        <For each={segments}>
          {(segment) => (
            <span class="inline-flex items-center gap-1.5">
              <span class="size-1.5 rounded-full" style={{ background: segment.color }} />
              {segment.label()} <strong>{formatTrafficShare(segment.bytes, tot.totalBytes)}</strong>
            </span>
          )}
        </For>
        <span class="ml-auto flex gap-3">
          <Show when={tot.tcpBytes}><span>TCP {formatTrafficShare(tot.tcpBytes, tot.totalBytes)}</span></Show>
          <Show when={tot.udpBytes}><span>UDP {formatTrafficShare(tot.udpBytes, tot.totalBytes)}</span></Show>
        </span>
      </div>
    </section>
  );
}

function ExitDistribution(props: { data: EntityProfileResponse }) {
  const { driftLegend, driftSlots } = props.data;
  const [hover, setHover] = createSignal<number>();
  const slot = () => driftSlots[hover() ?? -1];
  const maxBytes = Math.max(1, ...driftSlots.map((s) => s.totalBytes));
  const exits = driftLegend.filter((item) => item.proxyType === 1).map((item) => item.exitNode);
  const color = (item: { exitNode: string; proxyType: number }) =>
    exitColor(item.proxyType, exits.indexOf(item.exitNode));
  const labels = () => slot()?.segments ?? driftLegend;
  return (
    <Show when={driftSlots.length}>
      <section class="profile-group mt-4 px-3.5 py-3">
        <div class="flex items-center justify-between gap-2 mb-3">
          <h3 class="font-semibold">{t("profile.driftTitle")}</h3>
          <Show when={slot()}>
            {(s) => (
              <div class="text-[10.5px] text-[var(--label-secondary)]">
                {formatRangeDisplay(s().startTs, s().endTs, locale(), s().endTs - s().startTs < 60)}
                <strong class="ml-2">{s().totalBytes ? formatBytes(s().totalBytes)
                  : ["uncollected", "unknown"].includes(s().coverageState)
                    ? t("profile.driftSlotUncollected") : t("profile.driftSlotEmpty")}</strong>
              </div>
            )}
          </Show>
        </div>
        <div class="profile-chart" onMouseLeave={() => setHover(undefined)}>
          <For each={driftSlots}>
            {(s, index) => (
              <div class="profile-slot" classList={{ "opacity-45": hover() != null && hover() !== index() }}
                onMouseEnter={() => setHover(index())}>
                <div class="profile-bar" style={{
                  height: s.totalBytes ? `max(3px, ${100 * Math.sqrt(s.totalBytes / maxBytes)}%)` : "2px",
                }}>
                  <For each={s.totalBytes > 0 ? s.segments : []}>
                    {(part) => <div style={{ height: part.share * 100 + "%", background: color(part) }} />}
                  </For>
                </div>
              </div>
            )}
          </For>
        </div>
        <div class="mt-2.5 min-h-4 flex flex-wrap items-center gap-x-4 gap-y-1 text-[11px]">
          <For each={labels()}>
            {(item) => (
              <span class="inline-flex items-center gap-1.5 min-w-0">
                <span class="size-2 rounded-sm shrink-0" style={{ background: color(item) }} />
                <span class="truncate max-w-40" title={maskProxyNode(item.exitNode)}>{maskProxyNode(item.exitNode)}</span>
                <span class="text-[var(--label-secondary)]">{formatTrafficShare(item.share, 1)}</span>
              </span>
            )}
          </For>
        </div>
      </section>
    </Show>
  );
}

function RouteRow(props: { route: ObservedRouteDto }) {
  const r = props.route;
  const diffs = createMemo(() => detectChainDivergences(r.chainFull, proxiesSnapshot()?.groups));
  return (
    <div class="profile-row">
      <div class="flex justify-between gap-4">
        <div class="min-w-0">
          <div class="flex items-baseline gap-2">
            <span class="font-mono text-[11.5px] font-medium break-all select-text">{maskRule(r.ruleFull)}</span>
            <span class="text-[10px] text-[var(--label-secondary)] shrink-0">
              {r.udpBytes ? r.tcpBytes ? "TCP / UDP" : "UDP" : "TCP"}
            </span>
          </div>
          <div class="mt-1 flex items-center gap-1 flex-wrap text-[11.5px] text-[var(--label-secondary)]">
            <For each={maskProxyChain(r.chainFull).split(" > ")}>
              {(node, index) => (
                <>
                  <Show when={index() > 0}><ChevronRightIcon class="size-3 opacity-60" /></Show>
                  <span class="break-all select-text">{node}</span>
                </>
              )}
            </For>
          </div>
        </div>
        <div class="text-right shrink-0">
          <strong>{formatBytes(r.totalBytes)}</strong>
          <div class="mt-1 text-[11px] text-[var(--label-secondary)]">{formatTrafficShare(r.share, 1)}</div>
        </div>
      </div>
      <For each={diffs()}>
        {(d) => (
          <p class="mt-1 text-[11px] text-[var(--accent)]">
            {t("profile.groupDiverged").replace("{group}", maskProxyGroup(d.group))
              .replace("{now}", maskProxyNode(d.currentNow)).replace("{obs}", maskProxyNode(d.observedNext))}
          </p>
        )}
      </For>
    </div>
  );
}

function RelatedRow(props: { item: RelatedEntityDto; isDomain: boolean; groups: string[] }) {
  const item = props.item;
  const label = () => props.isDomain ? maskDomain(item.name) : maskAppName(item.name, item.key);
  function inspect() {
    pushEntityProfile(props.isDomain
      ? { entityType: "domain", domain: item.key, label: item.name }
      : { entityType: "app", appId: item.id, appKey: item.key, appName: item.name, label: item.name });
  }
  return (
    <div class="profile-row flex gap-2 items-center">
      <button onClick={inspect} class="flex flex-1 min-w-0 items-center text-left gap-2.5 cursor-pointer">
        <Show when={!props.isDomain}>
          <AppIcon name={item.name} stableKey={item.key} iconCache={item.iconCache ?? undefined} size={26} />
        </Show>
        <div class="flex-1 min-w-0">
          <div class="truncate font-medium" classList={{ "font-mono": props.isDomain }} title={label()}>
            {label()}
            <Show when={item.ipClass === "fake_ip"}><span class="ml-2 text-[var(--status-warn)]">Fake-IP</span></Show>
          </div>
          <div class="mt-0.5 text-[11px] truncate text-[var(--label-secondary)]">
            {[item.topRule && maskRule(item.topRule), item.topExit && maskProxyNode(item.topExit)].filter(Boolean).join(" · ")}
          </div>
        </div>
        <strong>{formatBytes(item.totalBytes)}</strong>
        <ChevronRightIcon class="size-3.5 shrink-0 opacity-50" />
      </button>
      <Show when={props.isDomain}>
        <CopyRuleMenu compact spec={{ kind: item.isIp ? "ip_single" : "domain_suffix", value: item.key }}
          extraTargets={props.groups} />
      </Show>
    </div>
  );
}
