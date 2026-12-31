import { createEffect, createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { Portal } from "solid-js/web";
import { t } from "../../i18n";
import type {
  AuditDetail, AuditDetailResponse, AuditSide, IpGroupAuditItemDto,
  MatchFallbackAuditItemDto, RoutingAuditResponse, SplitRouteAuditItemDto, TrafficScope,
} from "../../ipc/types";
import { maskAppName, maskDomain, maskProxyChain, maskProxyNode, maskRule } from "../../stores/privacyStore";
import { isIpLiteral } from "../../utils/clashRule";
import { formatBytes, formatCompactBytes, formatTrafficShare } from "../../utils/format";
import { AppIcon } from "../common/AppIcon";
import { CopyRuleMenu } from "../common/CopyRuleMenu";
import { ChevronRightIcon } from "../common/Icons";

type Inspect = (domain: string, scope?: TrafficScope) => void;
type DetailLoader = (detail: AuditDetail, offset: number, limit: number) => Promise<AuditDetailResponse>;
type AuditItem = IpGroupAuditItemDto | MatchFallbackAuditItemDto | SplitRouteAuditItemDto;

const DETAIL_PAGE_SIZE = 20;
const SPLIT_DETAIL_PAGE_SIZE = 10;

function detailCacheKey(detail: AuditDetail, offset: number, limit: number): string {
  switch (detail.kind) {
    case "ip_members":
      return `ip:${detail.prefix}:${offset}:${limit}`;
    case "unknown_app":
      return `ua:${offset}:${limit}`;
    case "unknown_routing":
      return `ur:${offset}:${limit}`;
    case "split_paths":
      return `sp:${detail.domain}:${detail.side}:${offset}:${limit}`;
    case "split_domains":
      return `sd:${detail.domain}:${detail.side}:${offset}:${limit}`;
  }
}

function createDetailPager(options: {
  loadDetail: DetailLoader;
  cache: Map<string, AuditDetailResponse>;
  detail: () => AuditDetail;
  pageSize: number;
  enabled: () => boolean;
}) {
  const [page, setPage] = createSignal(0);
  const [data, setData] = createSignal<AuditDetailResponse>();
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal(false);
  let seq = 0;

  onCleanup(() => {
    seq++;
  });

  async function go(targetPage: number) {
    const detail = options.detail();
    const offset = targetPage * options.pageSize;
    const key = detailCacheKey(detail, offset, options.pageSize);
    const cached = options.cache.get(key);
    if (cached) {
      seq++;
      setData(cached);
      setPage(targetPage);
      setError(false);
      setLoading(false);
      return;
    }

    const current = ++seq;
    setLoading(true);
    setError(false);
    try {
      const response = await options.loadDetail(detail, offset, options.pageSize);
      if (current !== seq) return;
      const last = Math.max(0, Math.ceil(response.totalCount / options.pageSize) - 1);
      if (targetPage > last) {
        return void go(last);
      }
      options.cache.set(key, response);
      setData(response);
      setPage(targetPage);
    } catch {
      if (current === seq) setError(true);
    } finally {
      if (current === seq) setLoading(false);
    }
  }

  let started = false;
  createEffect(() => {
    if (!options.enabled() || started) return;
    started = true;
    void go(0);
  });

  return {
    page,
    data,
    loading,
    error,
    go,
    retry: () => void go(page()),
  };
}

function DetailPager(props: {
  total: number;
  page: number;
  pageSize: number;
  busy: boolean;
  go: (page: number) => void;
  compact?: boolean;
}) {
  const pages = () => Math.ceil(props.total / props.pageSize);
  const from = () => props.page * props.pageSize + 1;
  const to = () => Math.min(props.total, (props.page + 1) * props.pageSize);
  return (
    <Show when={pages() > 1}>
      <div class={props.compact ? "audit-detail-pager audit-detail-pager-compact" : "audit-detail-pager"}>
        <span>
          {t("audit.pageRange")
            .replace("{from}", String(from()))
            .replace("{to}", String(to()))
            .replace("{total}", String(props.total))}
        </span>
        <div class="flex items-center gap-0.5">
          <button type="button" class="macos-icon-btn !size-6" title={t("audit.prev")}
            disabled={props.busy || props.page === 0}
            onClick={() => props.go(props.page - 1)}>
            <ChevronRightIcon class="size-3 rotate-180" />
          </button>
          <button type="button" class="macos-icon-btn !size-6" title={t("audit.next")}
            disabled={props.busy || props.page + 1 >= pages()}
            onClick={() => props.go(props.page + 1)}>
            <ChevronRightIcon class="size-3" />
          </button>
        </div>
      </div>
    </Show>
  );
}

// WebView title tooltips are unreliable inside scrolling tables. Measure the
// actual rendered label and render outside the table's clipping boundary.
function AuditLabel(props: { text: string; detail?: string; class?: string }) {
  const [rect, setRect] = createSignal<DOMRect>();
  let timer: number | undefined;
  const hide = () => {
    window.clearTimeout(timer);
    setRect(undefined);
    window.removeEventListener("scroll", hide, true);
    window.removeEventListener("resize", hide);
  };
  onCleanup(hide);
  function show(el: HTMLElement) {
    if (el.scrollWidth <= el.clientWidth && !props.detail) return;
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    timer = window.setTimeout(() => setRect(el.getBoundingClientRect()), 250);
  }
  return (
    <span class={`truncate ${props.class ?? ""}`}
      onMouseEnter={e => show(e.currentTarget)} onMouseLeave={hide}>
      {props.text}
      <Show when={rect()}>
        {(bounds) => (
          <Portal>
            <div role="tooltip" class="audit-tooltip" style={{
              left: Math.max(12, Math.min(bounds().left, window.innerWidth - 392)) + "px",
              top: bounds().top < window.innerHeight / 2 ? bounds().bottom + 5 + "px" : undefined,
              bottom: bounds().top >= window.innerHeight / 2 ? window.innerHeight - bounds().top + 5 + "px" : undefined,
            }}>
              <div class="font-medium">{props.text}</div>
              <Show when={props.detail && props.detail !== props.text}>
                <div class="text-[var(--label-secondary)]">{props.detail}</div>
              </Show>
            </div>
          </Portal>
        )}
      </Show>
    </span>
  );
}

function SourceApp(props: { item: AuditItem }) {
  const label = () => maskAppName(props.item.topAppName, props.item.topAppKey);
  const share = () => "topAppShare" in props.item
    ? formatTrafficShare(props.item.topAppShare, 1)
    : undefined;
  return (
    <span class="flex items-center gap-2 min-w-0">
      <AppIcon name={props.item.topAppName} stableKey={props.item.topAppKey}
        iconCache={props.item.topAppIcon ?? undefined} size={20} />
      <AuditLabel text={label()} detail={share()} />
    </span>
  );
}

function Target(props: {
  label: string;
  onClick: () => void;
  expanded?: boolean;
  children: JSX.Element;
}) {
  return (
    <button type="button" class="audit-target" onClick={props.onClick} aria-expanded={props.expanded}>
      <Show when={props.expanded !== undefined}>
        <ChevronRightIcon class={`size-3.5 shrink-0 text-[var(--label-tertiary)] transition-transform ${props.expanded ? "rotate-90" : ""}`} />
      </Show>
      <span class="min-w-0">
        <AuditLabel class="block font-mono font-semibold text-control" text={props.label} />
        <span class="mt-1 flex items-center gap-1.5 text-control text-[var(--label-secondary)]">
          {props.children}
        </span>
      </span>
    </button>
  );
}

function Exit(props: { item: IpGroupAuditItemDto | MatchFallbackAuditItemDto }) {
  return (
    <AuditLabel class="text-[var(--label-secondary)]" text={maskProxyNode(props.item.topExit)}
      detail={maskProxyChain(props.item.topChain)} />
  );
}

function DetailButton(props: { onClick: () => void }) {
  return (
    <button type="button" class="text-control font-medium text-[var(--accent)] cursor-pointer hover:underline"
      title={t("audit.viewDetail")} onClick={props.onClick}>
      {t("audit.viewDetail")}
    </button>
  );
}

function UnknownSummary(props: {
  title: string;
  targetCount: number;
  detailKind: "unknown_app" | "unknown_routing";
  loadDetail: DetailLoader;
  cache: Map<string, AuditDetailResponse>;
  inspect: Inspect;
  children: JSX.Element;
}) {
  const [open, setOpen] = createSignal(false);
  const pager = createDetailPager({
    loadDetail: props.loadDetail,
    cache: props.cache,
    detail: () => ({ kind: props.detailKind }),
    pageSize: DETAIL_PAGE_SIZE,
    enabled: open,
  });

  return (
    <div class="audit-summary" data-open={open()}>
      <button type="button" class="audit-summary-toggle" aria-expanded={open()}
        onClick={() => setOpen((v) => !v)}>
        <ChevronRightIcon class={`size-3.5 shrink-0 text-[var(--label-secondary)] transition-transform ${open() ? "rotate-90" : ""}`} />
        <span class="font-medium">{props.title}</span>
        <span class="ml-auto flex items-center gap-3 text-control text-[var(--label-secondary)]">
          {props.children}
          <span>{t("audit.targetCount").replace("{n}", String(props.targetCount))}</span>
        </span>
      </button>
      <Show when={open()}>
        <div aria-busy={pager.loading()}>
          <Show when={pager.error()}>
            <div class="audit-detail-state text-[var(--status-danger)]">
              <span>{t("audit.detailFailed")}</span>
              <button type="button" class="ml-2 text-[var(--accent)] cursor-pointer hover:underline"
                onClick={pager.retry}>{t("overview.retry")}</button>
            </div>
          </Show>
          <Show when={pager.loading() && !pager.data()}>
            <div class="audit-detail-state">{t("audit.detailLoading")}</div>
          </Show>
          <Show when={pager.data()}>
            {(res) => (
              <>
                <Show when={res().targets.length > 0} fallback={
                  <div class="audit-detail-state">{t("audit.detailEmpty")}</div>
                }>
                  <For each={res().targets}>
                    {(target) => (
                      <button type="button" class="audit-member w-full" onClick={() => props.inspect(target.domain)}>
                        <AuditLabel class="font-mono" text={maskDomain(target.domain)} />
                        <AuditLabel class="ml-auto max-w-[34%] text-[var(--label-secondary)]" text={maskProxyNode(target.topExit)} />
                        <strong class="w-20 text-right shrink-0">{formatBytes(target.totalBytes)}</strong>
                        <ChevronRightIcon class="size-3.5 shrink-0 opacity-60" />
                      </button>
                    )}
                  </For>
                </Show>
                <div class="px-3">
                  <DetailPager
                    total={res().totalCount}
                    page={pager.page()}
                    pageSize={DETAIL_PAGE_SIZE}
                    busy={pager.loading()}
                    go={pager.go}
                  />
                </div>
              </>
            )}
          </Show>
        </div>
      </Show>
    </div>
  );
}

function IpMembersDetail(props: {
  prefix: string;
  fake: boolean;
  loadDetail: DetailLoader;
  cache: Map<string, AuditDetailResponse>;
  inspect: Inspect;
}) {
  const pager = createDetailPager({
    loadDetail: props.loadDetail,
    cache: props.cache,
    detail: () => ({ kind: "ip_members", prefix: props.prefix }),
    pageSize: DETAIL_PAGE_SIZE,
    enabled: () => true,
  });

  return (
    <div class="audit-members" aria-busy={pager.loading()}>
      <Show when={pager.error()}>
        <div class="audit-detail-state text-[var(--status-danger)]">
          <span>{t("audit.detailFailed")}</span>
          <button type="button" class="ml-2 text-[var(--accent)] cursor-pointer hover:underline"
            onClick={pager.retry}>{t("overview.retry")}</button>
        </div>
      </Show>
      <Show when={pager.loading() && !pager.data()}>
        <div class="audit-detail-state">{t("audit.detailLoading")}</div>
      </Show>
      <Show when={pager.data()}>
        {(res) => (
          <>
            <Show when={res().members.length > 0} fallback={
              <div class="audit-detail-state">{t("audit.detailEmpty")}</div>
            }>
              <For each={res().members}>
                {(member) => (
                  <div class="audit-member">
                    <button type="button" class="font-mono truncate text-left cursor-pointer hover:text-[var(--accent)]"
                      onClick={() => props.inspect(member.ip)} title={maskDomain(member.ip)}>
                      {maskDomain(member.ip)}
                    </button>
                    <AuditLabel class="ml-auto max-w-[32%] text-[var(--label-secondary)]" text={maskProxyNode(member.topExit)} />
                    <strong class="text-right w-20 shrink-0">{formatBytes(member.totalBytes)}</strong>
                    <div class="audit-actions">
                      <DetailButton onClick={() => props.inspect(member.ip)} />
                      <Show when={!props.fake}>
                        <CopyRuleMenu compact spec={{ kind: "ip_single", value: member.ip }} />
                      </Show>
                    </div>
                  </div>
                )}
              </For>
            </Show>
            <div class="pr-3">
              <DetailPager
                total={res().totalCount}
                page={pager.page()}
                pageSize={DETAIL_PAGE_SIZE}
                busy={pager.loading()}
                go={pager.go}
              />
            </div>
          </>
        )}
      </Show>
    </div>
  );
}

function SplitSideColumn(props: {
  domain: string;
  side: AuditSide;
  title: string;
  color: string;
  bytes: number;
  loadDetail: DetailLoader;
  cache: Map<string, AuditDetailResponse>;
}) {
  const pathsPager = createDetailPager({
    loadDetail: props.loadDetail,
    cache: props.cache,
    detail: () => ({ kind: "split_paths", domain: props.domain, side: props.side }),
    pageSize: SPLIT_DETAIL_PAGE_SIZE,
    enabled: () => true,
  });
  const domainsPager = createDetailPager({
    loadDetail: props.loadDetail,
    cache: props.cache,
    detail: () => ({ kind: "split_domains", domain: props.domain, side: props.side }),
    pageSize: SPLIT_DETAIL_PAGE_SIZE,
    enabled: () => true,
  });

  return (
    <div class="min-w-0 space-y-2">
      <div class="flex items-center gap-1.5 font-semibold">
        <span class="size-2 rounded-full shrink-0" style={{ background: props.color }} />
        <span>{props.title}</span>
        <Show when={(pathsPager.data()?.totalCount ?? 0) > SPLIT_DETAIL_PAGE_SIZE}>
          <span class="font-normal text-micro text-[var(--label-tertiary)]">
            {t("audit.pathsCount").replace("{n}", String(pathsPager.data()!.totalCount))}
          </span>
        </Show>
        <span class="ml-auto">{formatBytes(props.bytes)}</span>
      </div>
      <div class="space-y-2" aria-busy={pathsPager.loading()}>
        <Show when={pathsPager.error()}>
          <div class="text-control text-[var(--status-danger)]">
            {t("audit.detailFailed")}
            <button type="button" class="ml-2 text-[var(--accent)] cursor-pointer hover:underline"
              onClick={pathsPager.retry}>{t("overview.retry")}</button>
          </div>
        </Show>
        <Show when={pathsPager.loading() && !pathsPager.data()}>
          <div class="text-control text-[var(--label-secondary)]">{t("audit.detailLoading")}</div>
        </Show>
        <Show when={pathsPager.data()}>
          {(res) => (
            <>
              <For each={res().paths}>
                {(path) => (
                  <div class="text-control">
                    <div class="flex gap-2 items-center">
                      <span class="truncate font-mono" title={maskRule(path.ruleFull)}>{maskRule(path.ruleFull)}</span>
                      <span class="ml-auto shrink-0">{formatCompactBytes(path.totalBytes)}</span>
                    </div>
                    <div class="mt-0.5 text-[var(--label-secondary)] break-words">{maskProxyChain(path.chainFull)}</div>
                  </div>
                )}
              </For>
              <DetailPager
                compact
                total={res().totalCount}
                page={pathsPager.page()}
                pageSize={SPLIT_DETAIL_PAGE_SIZE}
                busy={pathsPager.loading()}
                go={pathsPager.go}
              />
            </>
          )}
        </Show>
      </div>
      <Show when={domainsPager.error() || (domainsPager.data()?.totalCount ?? 0) > 0}>
        <div class="pt-1.5 border-t border-[var(--separator-subtle)] space-y-1" aria-busy={domainsPager.loading()}>
          <Show when={domainsPager.error()}>
            <div class="text-control text-[var(--status-danger)]">
              {t("audit.subdomains")}: {t("audit.detailFailed")}
              <button type="button" class="ml-2 text-[var(--accent)] cursor-pointer hover:underline"
                onClick={domainsPager.retry}>{t("overview.retry")}</button>
            </div>
          </Show>
          <Show when={domainsPager.data()}>
            {(res) => (
              <Show when={res().totalCount > 0}>
                <div class="flex items-center justify-between gap-2 text-micro text-[var(--label-secondary)]">
                  <span>
                    {t("audit.subdomains")}
                    <Show when={res().totalCount > 1}>
                      {" · "}{t("audit.subdomainsCount").replace("{n}", String(res().totalCount))}
                    </Show>
                  </span>
                </div>
                <div class="space-y-0.5">
                  <For each={res().targets}>
                    {(sub) => (
                      <div class="flex items-center gap-2 text-control text-[var(--label-secondary)]">
                        <AuditLabel class="font-mono" text={maskDomain(sub.domain)} />
                        <span class="ml-auto shrink-0 text-[var(--label-tertiary)]">{formatCompactBytes(sub.totalBytes)}</span>
                      </div>
                    )}
                  </For>
                </div>
                <DetailPager
                  compact
                  total={res().totalCount}
                  page={domainsPager.page()}
                  pageSize={SPLIT_DETAIL_PAGE_SIZE}
                  busy={domainsPager.loading()}
                  go={domainsPager.go}
                />
              </Show>
            )}
          </Show>
        </div>
      </Show>
    </div>
  );
}

function RoutingTable(props: {
  data: RoutingAuditResponse;
  inspect: Inspect;
  grouped: boolean;
  loadDetail: DetailLoader;
  cache: Map<string, AuditDetailResponse>;
}) {
  const [expanded, setExpanded] = createSignal<string>();
  const toggle = (key: string) => setExpanded((prev) => prev === key ? undefined : key);
  const tab = props.data.auditTab;

  return (
    <div class="audit-table">
      <div class="audit-grid audit-head">
        <span>{tab === "ip_and_unknown" ? props.grouped ? t("audit.network") : t("audit.address") : t("audit.target")}</span>
        <span>{t("audit.mainSource")}</span>
        <span>{tab === "split_route" ? t("audit.split") : t("audit.exit")}</span>
        <span class="text-right">{tab === "match_fallback" ? t("audit.matchTraffic") : t("audit.traffic")}</span>
      </div>
      <For each={props.data.ipUnknown?.ipGroups}>
        {(group) => {
          const fake = group.ipClass === "fake_ip";
          const open = () => props.grouped && expanded() === group.prefix;
          const inspect = () => props.inspect(group.prefix);
          return (
            <div class="audit-record" data-open={open()}>
              <div class="audit-grid">
                <Target label={maskDomain(group.prefix)} onClick={() => props.grouped ? toggle(group.prefix) : inspect()}
                  expanded={props.grouped ? open() : undefined}>
                  <Show when={fake}><span class="text-[var(--status-warn)]">{t("profile.tagFakeIp")}</span></Show>
                  <Show when={group.ipClass === "private"}>{t("profile.tagPrivateIp")}</Show>
                  <Show when={props.grouped} fallback={group.isIpv6 ? "IPv6" : "IPv4"}>
                    {t("audit.ipCount").replace("{n}", String(group.ipCount))}
                  </Show>
                  <span class="opacity-60">·</span>
                  {group.udpBytes ? group.tcpBytes ? "TCP / UDP" : "UDP" : "TCP"}
                </Target>
                <SourceApp item={group} />
                <Exit item={group} />
                <strong class="text-right">{formatBytes(group.totalBytes)}</strong>
                <div class="audit-actions">
                  <Show when={!props.grouped}><DetailButton onClick={inspect} /></Show>
                  <Show when={!fake}>
                    <CopyRuleMenu compact spec={{ kind: props.grouped ? "ip_cidr" : "ip_single", value: group.prefix }} />
                  </Show>
                </div>
              </div>
              <Show when={open()}>
                <IpMembersDetail
                  prefix={group.prefix}
                  fake={fake}
                  loadDetail={props.loadDetail}
                  cache={props.cache}
                  inspect={props.inspect}
                />
              </Show>
            </div>
          );
        }}
      </For>
      <For each={props.data.matchItems}>
        {(item) => {
          const inspect = () => props.inspect(item.domain);
          const proxy = item.dominantProxyType === 1;
          const direct = item.dominantProxyType === 0;
          return (
            <div class="audit-record">
              <div class="audit-grid">
                <Target label={maskDomain(item.domain)} onClick={inspect}>
                  <span class="size-1.5 rounded-full" style={{
                    background: proxy ? "var(--accent)" : direct ? "var(--status-ok)" : "var(--label-tertiary)",
                  }} />
                  {proxy ? t("scope.proxy") : direct ? t("scope.direct") : item.dominantProxyType === 2 ? t("profile.rejectRatio") : t("profile.unknownRatio")}
                  <span class="opacity-60">·</span>
                  <Show when={item.matchShare < 1} fallback={
                    item.udpBytes ? item.tcpBytes ? "TCP / UDP" : "UDP" : "TCP"
                  }>
                    MATCH {formatTrafficShare(item.matchShare, 1)}
                  </Show>
                </Target>
                <SourceApp item={item} />
                <Exit item={item} />
                <strong class="text-right">{formatBytes(item.matchBytes)}</strong>
                <div class="audit-actions">
                  <DetailButton onClick={inspect} />
                  <CopyRuleMenu compact spec={{
                    kind: item.isIp || isIpLiteral(item.domain) ? "ip_single" : "domain_suffix",
                    value: item.domain,
                  }} extraTargets={[item.topEntryGroup]} />
                </div>
              </div>
            </div>
          );
        }}
      </For>
      <For each={props.data.splitItems}>
        {(item) => {
          const open = () => expanded() === item.domain;
          const proxyShare = formatTrafficShare(item.proxyBytes, item.totalBytes);
          const directShare = formatTrafficShare(item.directBytes, item.totalBytes);
          const barPct = item.totalBytes > 0
            ? Math.min(99, Math.max(1, (100 * item.proxyBytes) / item.totalBytes))
            : 50;
          return (
            <div class="audit-record" data-open={open()}>
              <div class="audit-grid">
                <Target label={maskDomain(item.domain)} onClick={() => toggle(item.domain)} expanded={open()}>
                  {item.concurrentSplit ? t("audit.concurrentBadge") : t("audit.temporalBadge")}
                </Target>
                <SourceApp item={item} />
                <div class="text-control max-w-44"
                  title={`${t("audit.proxySide")} ${formatBytes(item.proxyBytes)} · ${t("audit.directSide")} ${formatBytes(item.directBytes)}`}>
                  <div class="flex justify-between gap-2 font-medium">
                    <span class="text-[var(--list-down)]">{proxyShare}</span>
                    <span class="text-[var(--list-up)]">{directShare}</span>
                  </div>
                  <div class="mt-1 h-1 rounded-full overflow-hidden bg-[var(--status-ok)]">
                    <div class="h-full bg-[var(--accent)]" style={{ width: barPct + "%" }} />
                  </div>
                </div>
                <strong class="text-right">{formatBytes(item.totalBytes)}</strong>
                <div class="audit-actions">
                  <DetailButton onClick={() => props.inspect(item.domain)} />
                  <CopyRuleMenu compact spec={{ kind: "domain_suffix", value: item.domain }}
                    extraTargets={item.entryGroups} />
                </div>
              </div>
              <Show when={open()}>
                <div class="grid grid-cols-2 gap-6 pl-9 pr-5 pb-4 pt-1">
                  <SplitSideColumn
                    domain={item.domain}
                    side="proxy"
                    title={t("audit.proxySide")}
                    color="var(--accent)"
                    bytes={item.proxyBytes}
                    loadDetail={props.loadDetail}
                    cache={props.cache}
                  />
                  <SplitSideColumn
                    domain={item.domain}
                    side="direct"
                    title={t("audit.directSide")}
                    color="var(--status-ok)"
                    bytes={item.directBytes}
                    loadDetail={props.loadDetail}
                    cache={props.cache}
                  />
                </div>
              </Show>
            </div>
          );
        }}
      </For>
    </div>
  );
}

export function RoutingAuditPanel(props: {
  data: RoutingAuditResponse;
  inspect: Inspect;
  grouped: boolean;
  filtered: boolean;
  loadDetail: DetailLoader;
}) {
  // Scoped to the current snapshot; remounting on query/page change clears stale details.
  const detailCache = new Map<string, AuditDetailResponse>();

  return (
    <div class="space-y-3 text-control tabular-nums">
      <Show when={props.data.ipUnknown?.unknownApp}>
        {(app) => (
          <UnknownSummary
            title={t("audit.section.unknownApp")}
            targetCount={app().targetCount}
            detailKind="unknown_app"
            loadDetail={props.loadDetail}
            cache={detailCache}
            inspect={props.inspect}
          >
            <strong>{formatBytes(app().totalBytes)}</strong>
            <span>{formatTrafficShare(app().totalShare, 1)}</span>
          </UnknownSummary>
        )}
      </Show>
      <Show when={props.data.ipUnknown?.unknownRouting}>
        {(route) => (
          <UnknownSummary
            title={t("audit.section.unknownRouting")}
            targetCount={route().targetCount}
            detailKind="unknown_routing"
            loadDetail={props.loadDetail}
            cache={detailCache}
            inspect={(domain) => props.inspect(domain, "all")}
          >
            <Show when={route().unknownRuleBytes}>
              <span>{t("audit.unknownRuleBytes")} <strong>{formatBytes(route().unknownRuleBytes)}</strong></span>
            </Show>
            <Show when={route().unknownExitBytes}>
              <span>{t("audit.unknownExitBytes")} <strong>{formatBytes(route().unknownExitBytes)}</strong></span>
            </Show>
          </UnknownSummary>
        )}
      </Show>
      <Show when={props.data.totalCount > 0} fallback={
        <div class="py-16 text-center text-[var(--label-secondary)]">
          {props.filtered ? t("audit.noResults") : props.data.auditTab === "split_route" ? t("audit.empty.splitRoute")
            : props.data.auditTab === "match_fallback" ? t("audit.empty.matchFallback") : t("audit.empty.ipAndUnknown")}
        </div>
      }>
        <RoutingTable
          data={props.data}
          inspect={props.inspect}
          grouped={props.grouped}
          loadDetail={props.loadDetail}
          cache={detailCache}
        />
      </Show>
    </div>
  );
}
