import { batch, createSignal } from "solid-js";
import type { ProcessRow, RankSortMode, WindowSession } from "../ipc/types";
import type { InterfaceColumn, Sort } from "../utils/systemMonitor";
import * as app from "./appStore";
import * as audit from "./auditStore";
import * as conn from "./connectionsStore";
import * as filters from "./filterStore";
import { auditTab, setAuditTab } from "./profileStore";
import * as proxies from "./proxiesStore";

// Keep these controls independent of the lazy pages and their data subscriptions.
export const [appSort, setAppSort] = createSignal<RankSortMode>("total");
export const [domainSort, setDomainSort] = createSignal<RankSortMode>("total");
export const [proxySort, setProxySort] = createSignal<RankSortMode>("total");
export const [ruleSort, setRuleSort] = createSignal<RankSortMode>("total");
export const [trendSeconds, setTrendSeconds] = createSignal(60);
export const [networkInterface, setNetworkInterface] = createSignal("");
export const [networkOrder, setNetworkOrder] = createSignal<Sort<InterfaceColumn>>({ key: "down", desc: true });

type ProcessColumn = Exclude<keyof ProcessRow, "executable">;
export const [processSearch, setProcessSearch] = createSignal("");
export const [processMode, setProcessMode] = createSignal<"cpu" | "memory" | "disk">("cpu");
export const [processOrder, setProcessOrder] = createSignal<Sort<ProcessColumn>>({ key: "cpu", desc: true });

export function resetProcessFilters() {
  batch(() => {
    setProcessSearch("");
    setProcessMode("cpu");
    setProcessOrder({ key: "cpu", desc: true });
  });
}

// Explicit allowlist. Never checkpoint settings/credentials, result rows, sampler
// activation, pending actions or transient overlays. Rust holds this only until quit.
export function captureWindowControls() {
  return {
    page: app.activePage(), settingsTab: app.settingsTab(),
    overview: {
      range: filters.rangeIntent(), zoom: filters.zoomRange(),
      compare: filters.compareMode(), custom: filters.compareCustomStart(),
      overlay: filters.showCompareOverlay(), scope: filters.trafficScope(),
      protocol: filters.protocolFilter(), chips: filters.chips(),
      domainMode: filters.domainMode(), proxyMode: filters.proxyMode(),
      scale: filters.chartScale(), paused: filters.livePaused(), anchor: filters.frozenAnchorTs(),
      appSort: appSort(), domainSort: domainSort(), proxySort: proxySort(), ruleSort: ruleSort(),
    },
    audit: {
      tab: auditTab(), intent: audit.auditIntent(), scope: audit.auditScope(),
      protocol: audit.auditProtocol(), search: audit.auditSearch(),
      minBytes: audit.auditMinBytes(), minMix: audit.auditMinMixPercent(),
      hidePrivate: audit.hidePrivateIps(), group: audit.groupByNetwork(),
    },
    connections: {
      tab: conn.connTab(), search: conn.connSearch(), protocol: conn.connProtocol(),
      onlyProxy: conn.connOnlyProxy(), sort: conn.connSortBy(), paused: conn.connPaused(),
    },
    proxies: {
      search: proxies.proxySearch(), favorites: proxies.favoritesOnly(), all: proxies.showAllSubs(),
    },
    system: {
      seconds: trendSeconds(), network: networkInterface(), order: networkOrder(),
      search: processSearch(), mode: processMode(), processOrder: processOrder(),
    },
  };
}

export function restoreWindowControls(controls: WindowSession["controls"]) {
  if (!controls) return;
  const { overview: o, audit: a, connections: c, proxies: p, system: s } = controls;
  batch(() => {
    filters.setRangeIntent(o.range);
    filters.setZoomRange(o.zoom);
    filters.setCompareMode(o.compare);
    filters.setCompareCustomStart(o.custom);
    filters.setShowCompareOverlay(o.overlay);
    filters.setTrafficScope(o.scope);
    filters.setProtocolFilter(o.protocol);
    filters.setChips(o.chips);
    filters.setDomainMode(o.domainMode);
    filters.setProxyMode(o.proxyMode);
    filters.setChartScale(o.scale);
    filters.setLivePaused(o.paused);
    filters.setFrozenAnchorTs(o.anchor);
    setAppSort(o.appSort);
    setDomainSort(o.domainSort);
    setProxySort(o.proxySort);
    setRuleSort(o.ruleSort);
    setAuditTab(a.tab);
    audit.setAuditIntent(a.intent);
    audit.setAuditScope(a.scope);
    audit.setAuditProtocol(a.protocol);
    audit.setAuditSearch(a.search);
    audit.setAuditMinBytes(a.minBytes);
    audit.setAuditMinMixPercent(a.minMix);
    audit.setHidePrivateIps(a.hidePrivate);
    audit.setGroupByNetwork(a.group);
    conn.setConnTab(c.tab);
    conn.setConnSearch(c.search);
    conn.setConnProtocol(c.protocol);
    conn.setConnOnlyProxy(c.onlyProxy);
    conn.setConnSortBy(c.sort);
    conn.setConnPaused(c.paused);
    proxies.setProxySearch(p.search);
    proxies.setFavoritesOnly(p.favorites);
    proxies.setShowAllSubs(p.all);
    setTrendSeconds(s.seconds);
    setNetworkInterface(s.network);
    setNetworkOrder(s.order);
    setProcessSearch(s.search);
    setProcessMode(s.mode);
    setProcessOrder(s.processOrder);
    app.setSettingsTab(controls.settingsTab);
    app.setActivePage(controls.page);
  });
}
