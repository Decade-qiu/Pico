export type DomainMode = "root" | "full";
export type ProxyMode = "exit" | "group";
export type DimensionKind = "app" | "domain" | "proxy" | "rule";
export type TrafficScope = "all" | "proxy" | "direct";
export type NavPage = "overview" | "connections" | "proxies" | "settings";
export type SettingsTab = "connection" | "general" | "storage";
export type ProxySortMode = "default" | "delay_asc" | "name_asc";

export interface TrafficFilter {
  startTs: number;
  endTs: number;
  onlyProxy: boolean;
  trafficScope: TrafficScope;
  includeApps: number[];
  excludeApps: number[];
  includeProcesses: number[];
  excludeProcesses: number[];
  includeDomains: string[];
  excludeDomains: string[];
  includeExitNodes: string[];
  excludeExitNodes: string[];
  includeEntryGroups: string[];
  includeRules: number[];
}

export interface RankItem {
  id: number;
  key: string;
  name: string;
  subLabel?: string;
  targetGroup?: string;
  iconCache?: string;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  connCount: number;
  childCount: number;
  share: number;
}

export interface SamplingSegment {
  startTs: number;
  endTs: number;
}

export interface OverviewSnapshot {
  proxyUp: number;
  proxyDown: number;
  directUp: number;
  directDown: number;
  totalConns: number;
  bucketSec: number;
  earliestTs?: number;
  /** uPlot columnar aligned data: [timestamps, downBytes, upBytes] */
  series: [number[], number[], number[]];
  topApps: RankItem[];
  topDomains: RankItem[];
  topProxies: RankItem[];
  topRules: RankItem[];
  /** For 1s and 5s buckets, an empty array means no live samples have arrived yet. */
  coverage: SamplingSegment[];
}

export interface RealtimeWaveTick {
  ts: number;
  upRate: number;
  downRate: number;
  todayProxyUp: number;
  todayProxyDown: number;
  todayDirectUp: number;
  todayDirectDown: number;
  activeConns: number;
  coreMemoryBytes: number;
  connected: boolean;
  backendMode: string;
  findProcessOff: boolean;
}

export interface WaveSubInit {
  subId: number;
  initial: RealtimeWaveTick;
  history: [number[], number[], number[]];
}

export interface LiveConnItem {
  id: string;
  appName: string;
  rawProcess: string;
  iconCache?: string;
  target: string;
  rule: string;
  exitNode: string;
  chain: string;
  isProxy: boolean;
  protocol: string;
  upRate: number;
  downRate: number;
  upBytes: number;
  downBytes: number;
  startTs: number;
  closedTs?: number;
}

export interface ConnViewQuery {
  tab: "active" | "closed";
  onlyProxy: boolean;
  search: string;
  sortBy: "rate" | "total" | "time";
  desc: boolean;
  limit: number;
}

export interface DiscoveredBackend {
  name: string;
  source: string;
  controllerUrl: string;
  socketPath?: string;
  secret: string;
  reachable: boolean;
  unixOnly?: boolean;
}

export interface StorageStats {
  dbBytes: number;
  dbMainBytes: number;
  dbWalBytes: number;
  iconsBytes: number;
  iconsCount: number;
  minuteRows: number;
  hourRows: number;
  dayRows: number;
  processRows: number;
  appCount: number;
  processCount: number;
  domainCount: number;
  proxyCount: number;
  ruleCount: number;
  earliestTs?: number;
}

export interface AppSettings {
  controllerUrl: string;
  socketPath?: string;
  secret: string;
  autoStart: boolean;
  showTraySpeed: boolean;
  retentionMinuteDays: number;
  retentionHourDays: number;
  language: "zh" | "en";
  overviewRefreshSec: number;
  delayTestUrl: string;
  delayTestTimeoutMs: number;
  hideUnavailableNodes: boolean;
  proxySortMode: ProxySortMode;
}

export interface ProxyNodeDto {
  name: string;
  nodeType: string;
  now?: string;
  all: string[];
  udp: boolean;
  delay?: number;
}

export interface SubscriptionInfoDto {
  upload: number;
  download: number;
  total: number;
  expire?: number;
}

export interface SubscriptionCardDto {
  id: string;
  name: string;
  source: "mihomo_provider" | "clash_verge_profile" | string;
  isActive: boolean;
  canNativeUpdate: boolean;
  updatedAt?: number;
  nodeCount?: number;
  subscriptionInfo?: SubscriptionInfoDto;
}

export interface ProxiesSnapshotDto {
  mode: string;
  groups: ProxyNodeDto[];
  nodes: Record<string, ProxyNodeDto>;
  subscriptions: SubscriptionCardDto[];
  clientAppDetected?: string;
}
