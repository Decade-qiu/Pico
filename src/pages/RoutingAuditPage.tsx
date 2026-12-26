import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { ChevronRightIcon, CloseIcon, RefreshIcon, SearchIcon } from "../components/common/Icons";
import { TimeRangePicker } from "../components/common/TimeRangePicker";
import { TrafficFilterPopover } from "../components/common/TrafficFilterPopover";
import { TrafficSearchInput } from "../components/common/TrafficSearchInput";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { RoutingAuditPanel } from "../components/overview/RoutingAuditPanel";
import { locale, t, type I18nKey } from "../i18n";
import { getRoutingAudit, getRoutingAuditDetail } from "../ipc/commands";
import type {
  AuditDetail,
  RoutingAuditRequest,
  RoutingAuditResponse,
  RoutingAuditTab,
} from "../ipc/types";
import { windowVisible } from "../stores/appStore";
import {
  auditContext, auditIntent, auditMinBytes, auditMinMixPercent, auditProtocol, auditSearch,
  groupByNetwork, hidePrivateIps, refreshAudit, setAuditIntent, setAuditMinBytes,
  setAuditMinMixPercent, setAuditProtocol, setAuditScope, setAuditSearch,
  setGroupByNetwork, setHidePrivateIps,
} from "../stores/auditStore";
import { auditTab, openEntityProfile, setAuditTab } from "../stores/profileStore";
import { formatBytes, formatRangeDisplay } from "../utils/format";

const PAGE_SIZE = 50;
const TABS: { id: RoutingAuditTab; label: I18nKey }[] = [
  { id: "ip_and_unknown", label: "audit.tab.ipAndUnknown" },
  { id: "match_fallback", label: "audit.tab.matchFallback" },
  { id: "split_route", label: "audit.tab.splitRoute" },
];

function AuditPagination(props: {
  total: number;
  page: number;
  busy: boolean;
  go: (page: number) => void;
}) {
  const pages = () => Math.ceil(props.total / PAGE_SIZE);
  const buttons = createMemo(() => {
    const count = Math.min(pages(), 5);
    const start = Math.max(0, Math.min(props.page - 2, pages() - count));
    return Array.from({ length: count }, (_, i) => start + i);
  });
  return (
    <div class="flex items-center gap-3 tabular-nums text-[11px] text-[var(--label-secondary)]">
      <span aria-live="polite">
        {t("audit.resultCount")
          .replace("{from}", String(props.page * PAGE_SIZE + 1))
          .replace("{to}", String(Math.min(props.total, (props.page + 1) * PAGE_SIZE)))
          .replace("{total}", String(props.total))}
      </span>
      <Show when={pages() > 1}>
        <div class="flex items-center gap-0.5">
          <button class="macos-icon-btn" title={t("audit.prev")} disabled={props.busy || props.page === 0}
            onClick={() => props.go(props.page - 1)}>
            <ChevronRightIcon class="size-3.5 rotate-180" />
          </button>
          <For each={buttons()}>
            {(page) => (
              <button class="macos-icon-btn font-medium" data-active={props.page === page}
                aria-current={props.page === page ? "page" : undefined}
                disabled={props.busy} onClick={() => props.go(page)}>
                {page + 1}
              </button>
            )}
          </For>
          <button class="macos-icon-btn" title={t("audit.next")} disabled={props.busy || props.page + 1 >= pages()}
            onClick={() => props.go(props.page + 1)}>
            <ChevronRightIcon class="size-3.5" />
          </button>
        </div>
      </Show>
    </div>
  );
}

export function RoutingAuditPage() {
  const [timeOpen, setTimeOpen] = createSignal(false);
  const [filtersOpen, setFiltersOpen] = createSignal(false);
  const [width, setWidth] = createSignal(0);
  const [search, setSearch] = createSignal(auditSearch().trim());
  createEffect(() => {
    const term = auditSearch().trim();
    if (!term) {
      setSearch("");
      return;
    }
    const timer = window.setTimeout(() => setSearch(term), 240);
    onCleanup(() => window.clearTimeout(timer));
  });
  const [result, setResult] = createSignal<{
    page: number;
    data: RoutingAuditResponse;
    request: RoutingAuditRequest;
  }>();
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal(false);
  const hiddenHint = createMemo(() => {
    const ip = result()?.data.ipUnknown;
    if (!ip?.hiddenPrivateIpCount) return undefined;
    return t("audit.hiddenPrivateHint")
      .replace("{n}", String(ip.hiddenPrivateIpCount))
      .replace("{bytes}", formatBytes(ip.hiddenPrivateIpBytes));
  });
  let root!: HTMLDivElement;
  let sequence = 0;

  onMount(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width));
    observer.observe(root);
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.key !== "Escape") return;
      setTimeOpen(false);
      setFiltersOpen(false);
      if (e.target instanceof HTMLInputElement && e.target.closest(".audit-search")) setAuditSearch("");
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => {
      observer.disconnect();
      window.removeEventListener("keydown", onKey);
      sequence++;
    });
  });

  // The cutoff is shared by all pages and detail requests until the query changes.
  const query = createMemo(() => ({
    ...auditContext(),
    auditTab: auditTab(),
    search: search(),
    hidePrivateIps: hidePrivateIps(),
    groupByNetwork: groupByNetwork(),
    minBytes: auditMinBytes(),
    minMixPercent: auditTab() === "split_route" ? auditMinMixPercent() : 0,
    limit: PAGE_SIZE,
  }));

  let loadedQuery: ReturnType<typeof query> | undefined;

  async function loadPage(page: number) {
    const seq = ++sequence;
    const request = query();
    const fullRequest: RoutingAuditRequest = { ...request, offset: page * PAGE_SIZE };
    setLoading(true);
    setError(false);
    try {
      const data = await getRoutingAudit(fullRequest);
      if (seq !== sequence) return;
      // A rolling window can age out of the in-memory ring between two requests.
      const last = Math.max(0, Math.ceil(data.totalCount / PAGE_SIZE) - 1);
      if (page > last) return void loadPage(last);
      loadedQuery = request;
      setResult({ page, data, request: fullRequest });
    } catch {
      if (seq === sequence) setError(true);
    } finally {
      if (seq === sequence) setLoading(false);
    }
  }

  createEffect(() => {
    if (!windowVisible()) {
      sequence++;
      return;
    }
    const request = query();
    if (loadedQuery === request) {
      setLoading(false);
      return;
    }
    setResult(undefined);
    void loadPage(0);
  });

  function inspect(domain: string, scope = query().filter.trafficScope) {
    const { intent, anchorTs, filter } = query();
    openEntityProfile({
      entityType: "domain", label: domain, domain,
      auditContext: {
        intent, anchorTs, filter: { ...filter, trafficScope: scope, onlyProxy: scope === "proxy" },
      },
    });
  }

  return (
    <div ref={root} class="audit-page h-full flex flex-col">
      <UnifiedToolbar
        title={t("nav.audit")}
        right={
          <>
            <TimeRangePicker compact={width() < (locale() === "en" ? 930 : 860) || auditIntent().kind !== "rolling"}
              intent={auditIntent()} onSelect={setAuditIntent}
              open={timeOpen()} onOpenChange={(open) => {
                setTimeOpen(open);
                if (open) setFiltersOpen(false);
              }} />
            <div class="audit-search relative flex items-center">
              <SearchIcon class="absolute left-2.5 size-3.5 pointer-events-none text-[var(--label-secondary)]" />
              <TrafficSearchInput value={auditSearch()} onInput={setAuditSearch}
                placeholder={t("audit.search")} class="macos-input h-7 pl-7 pr-6 text-[11.5px] w-full" />
              <Show when={auditSearch()}>
                <button type="button" class="absolute right-1 p-1 cursor-pointer text-[var(--label-secondary)] hover:text-[var(--label-primary)]"
                  title={t("audit.clearSearch")} onClick={() => setAuditSearch("")}>
                  <CloseIcon class="size-3" />
                </button>
              </Show>
            </div>
            <TrafficFilterPopover compact={width() < 620 || (width() < 790 && auditIntent().kind === "custom_local")}
              open={filtersOpen()} onOpenChange={(open) => {
                setFiltersOpen(open);
                if (open) setTimeOpen(false);
              }}
              scope={query().filter.trafficScope} protocol={auditProtocol()}
              lockScope={auditTab() === "split_route"}
              minBytes={auditMinBytes()}
              minBytesHint={auditTab() === "split_route" ? t("filter.minBytesSplitHint") : undefined}
              minMixPercent={auditTab() === "split_route" ? auditMinMixPercent() : undefined}
              onScopeChange={setAuditScope} onProtocolChange={setAuditProtocol}
              onMinBytesChange={setAuditMinBytes}
              onMinMixPercentChange={auditTab() === "split_route" ? setAuditMinMixPercent : undefined}
            />
            <button type="button" class="macos-icon-btn" title={t("filter.refresh")}
              disabled={loading()} onClick={refreshAudit}>
              <RefreshIcon class={loading() ? "size-4 animate-spin" : "size-4"} />
            </button>
          </>
        }
      />
      <div class="mx-5 flex flex-wrap items-center justify-between gap-x-2 border-b border-[var(--separator)]">
        <div class="flex gap-5">
          <For each={TABS}>
            {(tab) => (
              <button class="audit-tab" aria-pressed={tab.id === auditTab()} onClick={() => setAuditTab(tab.id)}>
                {t(tab.label)}
              </button>
            )}
          </For>
        </div>
        <Show when={auditTab() === "ip_and_unknown"}>
          <div class="flex gap-3.5 items-center text-[11.5px] text-[var(--label-secondary)] py-2.5">
            <label class="flex items-center gap-1.5 cursor-pointer">
              <input type="checkbox" class="accent-[var(--accent)]" checked={groupByNetwork()}
                onChange={(e) => setGroupByNetwork(e.currentTarget.checked)} />
              {t("audit.groupByNetwork")}
            </label>
            <label class="flex items-center gap-1.5 cursor-pointer" title={hiddenHint()}>
              <input type="checkbox" class="accent-[var(--accent)]" checked={hidePrivateIps()}
                onChange={(e) => setHidePrivateIps(e.currentTarget.checked)} />
              {t("audit.hidePrivateIps")}
            </label>
          </div>
        </Show>
      </div>
      <Show when={error()}>
        <div role="alert" class="py-4 text-center text-xs text-[var(--status-danger)]">
          {t("overview.queryFailed")}
          <button onClick={refreshAudit} class="ml-2 text-[var(--accent)] cursor-pointer">{t("overview.retry")}</button>
        </div>
      </Show>
      <Show when={loading() && !result()}>
        <div class="py-16 text-center text-xs text-[var(--label-secondary)]">{t("audit.loading")}</div>
      </Show>
      <Show when={result()} keyed>
        {({ data, page, request }) => (
          <>
            <div class="min-h-0 overflow-auto px-5 py-4" aria-busy={loading()}>
              <RoutingAuditPanel
                data={data}
                inspect={inspect}
                grouped={request.groupByNetwork}
                filtered={Boolean(request.search) || request.minBytes > 0 || request.minMixPercent > 0}
                loadDetail={(detail: AuditDetail, offset: number, limit: number) =>
                  getRoutingAuditDetail({ ...request, offset, limit }, detail)
                }
              />
            </div>
            <footer class="mx-5 shrink-0 flex items-center justify-between gap-2 py-2 border-t border-[var(--separator)] text-[11px] tabular-nums text-[var(--label-secondary)]">
              <span class="truncate">
                {formatRangeDisplay(data.range.effectiveStartTs, data.range.effectiveEndTs, locale(), data.range.bucketSec < 60)}
              </span>
              <Show when={data.totalCount > 0}>
                <AuditPagination total={data.totalCount} page={page} go={loadPage} busy={loading()} />
              </Show>
            </footer>
          </>
        )}
      </Show>
    </div>
  );
}
