export type DomainMode = "root" | "full";
export type ProxyMode = "exit" | "group";
export type RoutingMode = "rule" | "direct" | "global";
export type DimensionKind = "app" | "domain" | "proxy" | "rule";
export type TrafficScope = "all" | "proxy" | "direct" | "proxy_and_direct";
export type ProtocolFilter = "all" | "tcp" | "udp";
export const navPages = ["overview", "audit", "connections", "proxies", "profiles", "system", "logs", "settings"] as const;
export type NavPage = typeof navPages[number];
export type SettingsTab = "general" | "connection" | "menubar" | "appearance" | "storage";
export type AppearanceMode = "system" | "light" | "dark";
export type ThemeId = "native" | "oled" | "graphite" | "paper";
export type AccentId =
  | "blue"
  | "sky"
  | "indigo"
  | "purple"
  | "pink"
  | "orange"
  | "green"
  | "graphite";
export type ChartPaletteId =
  | "classic"
  | "blueGreen"
  | "cyanOrange"
  | "violetTeal"
  | "tealRose"
  | "slateAmber"
  | "oliveCopper"
  | "indigoSand";
export type VibrancyMode = "auto" | "on" | "off";
export type ProxySortMode = "default" | "delay_asc" | "name_asc";
export type RollingPreset = "1m" | "5m" | "1h" | "6h" | "12h" | "24h" | "7d" | "30d";
export type CalendarPreset =
  | "today"
  | "yesterday"
  | "this_week"
  | "last_week"
  | "this_month"
  | "last_month";
export type CompareMode = "off" | "previous_period" | "custom";
export type RankSortMode = "total" | "down" | "up" | "delta_desc" | "delta_asc";
export type CoverageState =
  | "active"
  | "paused"
  | "disconnected"
  | "partial"
  | "unknown"
  | "estimated";
export type BucketCoverageState =
  | "collected"
  | "estimated"
  | "partial"
  | "uncollected"
  | "unknown"
  | "future";
export type DeltaStatus =
  | "off"
  | "comparable"
  | "new"
  | "unchanged"
  | "limited"
  | "uncomparable";

export type RangeIntent =
  | { kind: "rolling"; preset: RollingPreset }
  | { kind: "calendar"; preset: CalendarPreset }
  | {
      kind: "custom_local";
      start_date: string;
      start_time?: string;
      start_utc_offset_sec?: number;
      end_date: string;
      end_time?: string;
      end_utc_offset_sec?: number;
    }
  | { kind: "explicit"; start_ts: number; end_ts: number };

export interface CompareConfig {
  mode: CompareMode;
  customStartDate?: string;
  customStartTime?: string;
  customStartUtcOffsetSec?: number;
  customStartTs?: number;
}

export interface ExplicitRange {
  startTs: number;
  endTs: number;
}

export interface OffsetCandidate {
  offsetSec: number;
  label: string;
  ts: number;
}

export interface LocalTimeValidation {
  ok: boolean;
  startTs?: number;
  endTs?: number;
  requestedEndTs?: number;
  clippedToNow: boolean;
  errorCode?: string;
  suggestedStartTime?: string;
  suggestedEndTime?: string;
  startOffsetCandidates: OffsetCandidate[];
  endOffsetCandidates: OffsetCandidate[];
}

export interface HistoryDimensionFilter {
  onlyProxy: boolean;
  trafficScope: TrafficScope;
  protocol?: ProtocolFilter;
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
  includeKeywords: string[];
  excludeKeywords: string[];
}

export interface HistoryOverviewRequest {
  intent: RangeIntent;
  zoom?: ExplicitRange | null;
  compare: CompareConfig;
  anchorTs?: number | null;
  filter: HistoryDimensionFilter;
  domainMode: DomainMode;
  proxyMode: ProxyMode;
  pageSize?: number;
  appSort?: RankSortMode;
  domainSort?: RankSortMode;
  proxySort?: RankSortMode;
  ruleSort?: RankSortMode;
}

export interface HistoryDimensionPageRequest {
  intent: RangeIntent;
  zoom?: ExplicitRange | null;
  compare: CompareConfig;
  anchorTs?: number | null;
  filter: HistoryDimensionFilter;
  dimension: DimensionKind;
  domainMode: DomainMode;
  proxyMode: ProxyMode;
  sort: RankSortMode;
  search?: string;
  offset: number;
  limit: number;
}

export interface BucketInspectRequest {
  startTs: number;
  endTs: number;
  parentStartTs?: number;
  parentEndTs?: number;
  filter: HistoryDimensionFilter;
  domainMode: DomainMode;
  proxyMode: ProxyMode;
  preferLiveRing: boolean;
  anchorTs?: number | null;
}

export interface ResolvedRangeMeta {
  requestedStartTs: number;
  requestedEndTs: number;
  effectiveStartTs: number;
  effectiveEndTs: number;
  cutoffTs: number;
  utcOffsetSec: number;
  timezoneLabel: string;
  isFixedHistory: boolean;
  isClippedToNow: boolean;
  isZoomed: boolean;
  dataTier: "second" | "minute" | "hour" | "day" | string;
  bucketSec: number;
  coarsenedForBucketCap: boolean;
  degradedReason?: string;
}

export interface ResolvedCompareMeta {
  enabled: boolean;
  comparable: boolean;
  suspendReason?: string;
  commonTier: "second" | "minute" | "hour" | "day" | string;
  currentComparableStartTs: number;
  currentComparableEndTs: number;
  compareStartTs: number;
  compareEndTs: number;
  compareDisplayStartTs: number;
  compareDisplayEndTs: number;
  currentHasPartialTail: boolean;
  boundaryTrimmed: boolean;
  shortCompareMonth: boolean;
  currentCalendarDays?: number;
  compareCalendarDays?: number;
  compareLabelKind: string;
}

export interface PeriodTotalsDto {
  proxyUp: number;
  proxyDown: number;
  directUp: number;
  directDown: number;
  rejectUp: number;
  rejectDown: number;
  totalConns: number;
  activeTotalBytes: number;
}

export interface MetricDeltaDto {
  current: number;
  compare?: number;
  delta?: number;
  deltaPct?: number;
  status: DeltaStatus;
  reason?: string;
}

export interface ProxyShareDeltaDto {
  currentPct: number;
  comparePct?: number;
  deltaPp?: number;
  status: DeltaStatus;
  reason?: string;
}

export interface CoverageDetailSegment {
  startTs: number;
  endTs: number;
  state: CoverageState;
  reason?: string;
}

export interface CoverageSummaryDto {
  totalSec: number;
  activeSec: number;
  estimatedSec: number;
  partialSec: number;
  pausedSec: number;
  disconnectedSec: number;
  missingSec: number;
  unknownSec: number;
  credibleForCompare: boolean;
  archivedPrecision: "exact" | "hour_archived" | "day_archived" | string;
  quality: "complete" | "partial" | "estimated" | "uncollected" | "unknown" | "waiting" | string;
  segments: CoverageDetailSegment[];
  segmentsTruncated: boolean;
  gapDetails?: {
    totalCount: number;
    items: { startTs: number; endTs: number; reasons: string[] }[];
  };
}

export interface DeltaRankItem extends RankItem {
  stableKey: string;
  comparableCurrentBytes?: number;
  compareTotalBytes?: number;
  compareUpBytes?: number;
  compareDownBytes?: number;
  deltaBytes?: number;
  deltaPct?: number;
  deltaStatus: DeltaStatus;
  deltaReason?: string;
}

export interface OtherSummaryDto {
  itemCount: number;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  connCount: number;
  share: number;
  comparableCurrentBytes?: number;
  compareTotalBytes?: number;
  deltaBytes?: number;
}

export interface RankedDimensionPage {
  items: DeltaRankItem[];
  totalCount: number;
  offset: number;
  limit: number;
  hasMore: boolean;
  other?: OtherSummaryDto;
}

export interface CompareSeriesDto {
  timestamps: (number | null)[];
  down: (number | null)[];
  up: (number | null)[];
  bucketStates: BucketCoverageState[];
  bucketReasons: (string | null)[];
  comparableMask: boolean[];
}

export interface CompareSummaryDto {
  meta: ResolvedCompareMeta;
  coverage: CoverageSummaryDto;
  comparableCurrent: PeriodTotalsDto;
  compareTotals: PeriodTotalsDto;
  proxyDelta: MetricDeltaDto;
  directDelta: MetricDeltaDto;
  activeDelta: MetricDeltaDto;
  proxyShareDelta: ProxyShareDeltaDto;
  connsDelta: MetricDeltaDto;
  series?: CompareSeriesDto;
  error?: string;
}

export interface HistoryOverviewSnapshot {
  range: ResolvedRangeMeta;
  staleFlushTimeout: boolean;
  totals: PeriodTotalsDto;
  earliestTs?: number;
  series: [number[], number[], number[]];
  bucketEnds: number[];
  bucketStates: BucketCoverageState[];
  bucketReasons: (string | null)[];
  coverage: CoverageSummaryDto;
  compare?: CompareSummaryDto;
  apps: RankedDimensionPage;
  domains: RankedDimensionPage;
  proxies: RankedDimensionPage;
  rules: RankedDimensionPage;
}

export interface BucketInspectionDto {
  startTs: number;
  endTs: number;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  connCount: number;
  dataTier: string;
  coverageState: BucketCoverageState;
  coverageReason?: string;
  coveredSec: number;
  durationSec: number;
  topApps: RankItem[];
  topDomains: RankItem[];
  canZoomDirectly: boolean;
  suggestedZoomStartTs: number;
  suggestedZoomEndTs: number;
}

export interface TrafficFilter {
  sorts?: Partial<Record<DimensionKind, RankSortMode>>;
  startTs: number;
  endTs: number;
  onlyProxy: boolean;
  trafficScope: TrafficScope;
  protocol?: ProtocolFilter;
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
  includeKeywords: string[];
  excludeKeywords: string[];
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
  history: [number[], number[], number[]] | null;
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
  protocol?: ProtocolFilter;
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

export interface RecentProxySwitch {
  group: string;
  node: string;
  switchedAt: number;
}

export interface CoreProfile {
  id: string;
  source: "local" | "remote";
  nodes: number;
  groups: number;
  rules: number;
  providers: number;
  overrides: string[];
  processMode: string;
  issue: string | null;
}

export type ProfileDownloadPolicy = "direct" | "system" | "pico";
export type ProfileKind = "remote" | "local";
export interface ProfileQuota {
  upload: number;
  download: number;
  total: number;
  expire: number | null;
}
export interface ProfileEditSession {
  uid: string;
  session: string;
}
export interface ProfileSummary {
  uid: string;
  kind: ProfileKind;
  name: string;
  urlHost: string | null;
  revision: string;
  updatedAt: number;
  quota: ProfileQuota | null;
  download: ProfileDownloadPolicy;
  userIntervalMin: number | null;
  serverIntervalMin: number | null;
  autoUpdate: boolean;
  nextAttemptAt: number | null;
  version: string;
  hasDraft: boolean;
  edited: boolean;
  conflict: boolean;
  updating: boolean;
  lastError: string | null;
  active: boolean;
  /** Most recent confirmed application of this profile, when known. */
  appliedAt: number | null;
  runtimeOutdated: boolean;
  /** Download is waiting for the editor to close. No local file conflict. */
  deferred: boolean;
  nodes: number;
  rules: number;
  needsAuth: boolean;
}
export type RulePosition = "top" | "beforeMatch";

export interface PicoRule {
  id: string;
  position: RulePosition;
  ruleType: string;
  value: string;
  target: string;
  noResolve: boolean;
  enabled: boolean;
}

export type RuleDiagnosticKind =
  | "invalidRule"
  | "missingTarget"
  | "duplicate"
  | "shadowed"
  | "shadowedByMatch";

export interface RuleDiagnostic {
  kind: RuleDiagnosticKind;
  severity: "error" | "warning" | string;
  scope: string | null;
  ruleId: string | null;
  lineNumber: number;
  rule: string;
  target: string | null;
  shadowedByLine: number | null;
  shadowedByRule: string | null;
}

export interface RulePlacement {
  id: string;
  scope: string;
  lineNumber: number;
  rule: string;
}

export interface GlobalSummary {
  version: string;
  picoRulesCount: number;
  hasMerge: boolean;
  hasScript: boolean;
  scriptNeedsAuth: boolean;
  hasRulesDraft: boolean;
  hasMergeDraft: boolean;
  hasScriptDraft: boolean;
}

export interface ProfileList {
  serial: number;
  current: string | null;
  items: ProfileSummary[];
  globalSummary: GlobalSummary;
}
export interface PreviewRuntime {
  uid: string;
  revision: string;
  rules: string[];
  proxies: string[];
  groups: { name: string; kind: string; members: string[] }[];
  mode: string;
  dns: unknown;
  hosts: unknown;
  draft: CoreProfile;
  scripts: {
    scope: string;
    digest: string;
    body: string;
    identity: boolean;
    authorized: boolean;
  }[];
  canActivate: boolean;
  saveOnly: boolean;
  diff: {
    nodesAdded: string[];
    nodesRemoved: string[];
    rulesAdded: string[];
    rulesRemoved: string[];
    reordered: boolean;
  } | null;
  previewToken: string;
  overrides: string[];
  ruleDiagnostics: RuleDiagnostic[];
  rulePlacements: RulePlacement[];
  mergeArrayReplacements: string[];
  affectedGroups: string[];
  validTargets: string[];
}
export interface ProfileOptions {
  name?: string;
  download: ProfileDownloadPolicy;
  autoUpdate: boolean;
  userIntervalMin: number;
}
export interface ProfileDocument {
  version: string;
  saved: string;
  baseline: string | null;
  incoming: string | null;
  draft: string | null;
}
export type ProfileChange =
  | { kind: "file"; body: string }
  | { kind: "replace"; url: string; options: ProfileOptions };

export type EditorScope = "profile" | "global";
export type EditorTab = "file" | "rules" | "merge" | "script";
export type EditorDocKind =
  | "file"
  | "picoRules"
  | "legacyRules"
  | "merge"
  | "proxiesSeq"
  | "groupsSeq"
  | "script";

export interface DraftText {
  saved: string;
  draft: string | null;
}

export interface DraftPicoRules {
  saved: PicoRule[];
  draft: PicoRule[] | null;
}

export interface ScriptWorkspaceDoc {
  saved: string;
  draft: string | null;
  savedDigest: string | null;
  activeDigest: string | null;
  savedAuthorized: boolean;
  activeAuthorized: boolean;
  identity: boolean;
  hasAnyGrant: boolean;
}

export interface ProfileTargetSummary {
  uid: string;
  name: string;
  active: boolean;
  validTargets: string[];
}

export interface EditorWorkspace {
  scope: EditorScope;
  uid: string | null;
  version: string;
  affectedCount: number;
  commonTargets: string[];
  profileTargets: ProfileTargetSummary[];
  file: ProfileDocument | null;
  picoRules: DraftPicoRules;
  legacyRules: DraftText | null;
  merge: DraftText;
  proxiesSeq: DraftText | null;
  groupsSeq: DraftText | null;
  script: ScriptWorkspaceDoc;
}

export interface EditorPayload {
  file?: string;
  picoRules?: PicoRule[];
  legacyRules?: string;
  merge?: string;
  proxiesSeq?: string;
  groupsSeq?: string;
  script?: string;
}

export interface EditorTargetPreview {
  uid: string;
  name: string;
  active: boolean;
  ok: boolean;
  error: string | null;
  preview: PreviewRuntime | null;
}

export interface EditorPreview {
  scope: EditorScope;
  uid: string | null;
  previewToken: string;
  canApply: boolean;
  scriptsSkipped: boolean;
  applyLive: boolean;
  targets: EditorTargetPreview[];
}

export interface ScriptTestResult {
  sampleUid: string;
  sampleName: string;
  elapsedMs: number;
  preview: PreviewRuntime;
}

export interface GeoFileStatus {
  name: string;
  present: boolean;
  bytes: number;
  sha256: string | null;
  source: string | null;
  updatedAt: number | null;
}

export interface GeoStatus {
  files: GeoFileStatus[];
  updatedAt: number | null;
  source: "bundle" | "update" | "mixed" | string;
  lastError: string | null;
  canUpdate: boolean;
  changed: string[];
}

export interface ActiveRuntimeYaml {
  yaml: string;
  mode: string;
  port: number;
  revision: string;
}

export type ServiceAction = "check" | "install" | "repair" | "uninstall";
export type TunStack = "system" | "mixed" | "gvisor";
export type TunAction = "enable" | "disable" | "check" | TunStack;

export interface CoreServiceStatus {
  state: "unchecked" | "unsupported" | "invalidBundle" | "missing" | "ready" | "unavailable" | "incompatible";
  simulated: boolean;
  error: string | null;
}

export interface TunStatus {
  stack: TunStack;
  active: boolean;
  error: string | null;
}

export interface CoreStatus {
  service: CoreServiceStatus;
  tun: TunStatus;
  seq: number;
  generation: number;
  source: "unconfigured" | "external" | "managed" | "repair";
  version: string;
  instance: string | null;
  revision: string | null;
  draft: CoreProfile | null;
  active: CoreProfile | null;
  port: number | null;
  candidatePort: number | null;
  ownerConflict: boolean;
  ownerOrphan: boolean;
  busy: boolean;
  statisticsOffline: boolean;
  canReturn: boolean;
  diagnostics: string[];
  error: string | null;
}

export type SysProxyDisplayState =
  | "unsupported"
  | "off"
  | "busy"
  | "active"
  | "externalModified"
  | "needsRepair";

export interface SysProxyConflictInfo {
  kind:
    | "pac_conflict"
    | "authenticated_proxy"
    | "unreadable_pac"
    | "external_modified"
    | "network_changed"
    | "restore_failed"
    | "ambiguous_recovery"
    | string;
  serviceName: string;
  newServiceName?: string | null;
  hasPac: boolean;
  hasAutoDiscovery: boolean;
  changedFields: string[];
  failedSteps: string[];
  confirmToken?: string | null;
}

export interface SysProxyStatus {
  seq: number;
  supported: boolean;
  simulated: boolean;
  desired: boolean;
  state: SysProxyDisplayState;
  canEnable: boolean;
  corePort: number | null;
  activePort: number | null;
  serviceName: string | null;
  osHttpEnabled: boolean;
  osHttpsEnabled: boolean;
  osSocksEnabled: boolean;
  osPacEnabled: boolean;
  osAutoDiscovery: boolean;
  osMatchesPico: boolean;
  guardEnabled: boolean;
  guardIntervalSec: number;
  guardPaused: boolean;
  autoEnableOnStart: boolean;
  bypass: string[];
  hasPendingRecovery: boolean;
  lastNotice: string | null;
  error: string | null;
  conflict: SysProxyConflictInfo | null;
}

export interface AppSettings {
  revision?: number;
  source?: CoreStatus["source"];
  controllerUrl: string;
  socketPath?: string;
  secret: string;
  autoStart: boolean;
  showTraySpeed: boolean;
  monitor: MonitorSettings;
  retentionMinuteDays: number;
  retentionHourDays: number;
  language: "zh" | "en";
  overviewRefreshSec: number;
  delayTestUrl: string;
  delayTestTimeoutMs: number;
  hideUnavailableNodes: boolean;
  proxySortMode: ProxySortMode;
  privacyMode: boolean;
  favoriteNodes: string[];
  recentProxySwitches: RecentProxySwitch[];
  appearanceMode: AppearanceMode;
  themeId: ThemeId;
  accentId: AccentId;
  chartPaletteId: ChartPaletteId;
  vibrancy: VibrancyMode;
  sysproxyAutoEnable?: boolean;
  sysproxyGuard?: boolean;
  sysproxyGuardIntervalSec?: number;
  sysproxyBypass?: string[];
  coreFindProcessMode?: "always" | "profile";
}

export interface SavedFilterChip {
  kind: "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule" | "keyword";
  mode: "include" | "exclude";
  stableKey: string;
  label: string;
}

export interface SavedCompareCustomStart {
  date: string;
  time?: string;
  utcOffsetSec?: number;
}

export interface SavedViewConfig {
  rangeIntent: RangeIntent;
  isFixedDate: boolean;
  compareMode: CompareMode;
  compareCustomStart?: SavedCompareCustomStart | null;
  trafficScope: TrafficScope;
  protocol?: ProtocolFilter | null;
  chips: SavedFilterChip[];
}

export interface SavedViewDto {
  id: string;
  name: string;
  group: string;
  tags: string[];
  pinned: boolean;
  config: SavedViewConfig;
  createdAt: number;
  updatedAt: number;
}

export interface ResolvedSavedChipDto {
  kind: "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule" | "keyword";
  mode: "include" | "exclude";
  id?: number | null;
  value: string;
  stableKey: string;
  label: string;
}

export interface ResolvedSavedViewChipsDto {
  resolved: ResolvedSavedChipDto[];
  expired: SavedFilterChip[];
}

export interface QuickSearchItemDto {
  kind: "app" | "process" | "domain" | "rule" | "exitNode" | "entryGroup";
  id?: number | null;
  stableKey: string;
  name: string;
  subLabel?: string | null;
  iconCache?: string | null;
}

export interface SwitchCheckSummaryDto {
  id: number;
  group: string;
  fromNode?: string | null;
  toNode: string;
  switchedAt: number;
  expiresAt: number;
  preMatchedCount: number;
  truncated: boolean;
}

export interface CloseSwitchConnectionsRequest {
  checkId: number;
  ids: string[];
}

export interface SwitchCheckReportDto {
  status: "active" | "expired" | "reconnected" | "none" | string;
  summary?: SwitchCheckSummaryDto | null;
  staleConnections: LiveConnItem[];
  newConnections: LiveConnItem[];
  staleTotalCount: number;
  newTotalCount: number;
  truncated: boolean;
  checkedAt: number;
}

export interface ProxyNodeDto {
  name: string;
  nodeType: string;
  now?: string;
  all: string[];
  udp: boolean;
  /** Milliseconds, 0 on a failed probe, null without history. */
  delay?: number | null;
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
  updatedAt?: number;
  nodeCount?: number;
  subscriptionInfo?: SubscriptionInfoDto;
}

export interface ProxiesSnapshotDto {
  mode: string;
  groups: ProxyNodeDto[];
  nodes: Record<string, ProxyNodeDto>;
  subscriptions: SubscriptionCardDto[];
}

// Phase 2C: Entity Profile & Routing Audit

export type ProfileEntityType = "app" | "domain";
export type RoutingAuditTab = "split_route" | "match_fallback" | "ip_and_unknown";
export type IpClass = "public" | "private" | "fake_ip";

export interface EntityProfileRequest {
  entityType: ProfileEntityType;
  appId?: number | null;
  appKey?: string | null;
  appName?: string | null;
  domain?: string | null;
  intent: RangeIntent;
  zoom?: ExplicitRange | null;
  anchorTs?: number | null;
  filter: HistoryDimensionFilter;
}

export interface ProfileTotalsDto {
  proxyUp: number;
  proxyDown: number;
  directUp: number;
  directDown: number;
  rejectUp: number;
  rejectDown: number;
  unknownUp: number;
  unknownDown: number;
  tcpBytes: number;
  udpBytes: number;
  totalBytes: number;
  totalConns: number;
}

export interface DriftSlotSegmentDto {
  exitNode: string;
  proxyType: number;
  bytes: number;
  share: number;
}

export interface DriftSlotDto {
  startTs: number;
  endTs: number;
  totalBytes: number;
  upBytes: number;
  downBytes: number;
  coverageState: BucketCoverageState;
  dominantExit?: string | null;
  dominantProxyType?: number | null;
  mixed: boolean;
  segments: DriftSlotSegmentDto[];
}

export interface DriftLegendItemDto {
  exitNode: string;
  proxyType: number;
  totalBytes: number;
  share: number;
}

export interface ObservedRouteDto {
  ruleFull: string;
  ruleType: string;
  chainFull: string;
  entryGroup: string;
  exitNode: string;
  proxyType: number;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  tcpBytes: number;
  udpBytes: number;
  connCount: number;
  share: number;
}

export interface RelatedEntityDto {
  id?: number | null;
  key: string;
  name: string;
  iconCache?: string | null;
  isIp: boolean;
  ipClass?: IpClass | string | null;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  proxyBytes: number;
  directBytes: number;
  connCount: number;
  topRule?: string | null;
  topExit?: string | null;
}

export interface ProfileSubItemDto {
  id?: number | null;
  name: string;
  upBytes: number;
  downBytes: number;
  totalBytes: number;
  proxyBytes: number;
  directBytes: number;
  connCount: number;
}

export interface EntityProfileResponse {
  entityType: ProfileEntityType | string;
  appId?: number | null;
  appKey?: string | null;
  displayName: string;
  iconCache?: string | null;
  domain?: string | null;
  isIp: boolean;
  ipClass?: IpClass | string | null;
  range: ResolvedRangeMeta;
  dataTier: string;
  semanticsV2Ts?: number | null;
  crossesSemanticsCutoff: boolean;
  totals: ProfileTotalsDto;
  driftSlots: DriftSlotDto[];
  driftLegend: DriftLegendItemDto[];
  routes: ObservedRouteDto[];
  relatedEntities: RelatedEntityDto[];
  subItems: ProfileSubItemDto[];
  subItemsArchived: boolean;
}

export interface RoutingAuditRequest {
  auditTab: RoutingAuditTab;
  intent: RangeIntent;
  zoom?: ExplicitRange | null;
  anchorTs?: number | null;
  filter: HistoryDimensionFilter;
  hidePrivateIps: boolean;
  groupByNetwork: boolean;
  search: string;
  minBytes: number;
  minMixPercent: number;
  offset: number;
  limit: number;
}

export type AuditSide = "proxy" | "direct";

export type AuditDetail =
  | { kind: "ip_members"; prefix: string }
  | { kind: "unknown_app" }
  | { kind: "unknown_routing" }
  | { kind: "split_paths"; domain: string; side: AuditSide }
  | { kind: "split_domains"; domain: string; side: AuditSide };

export interface AuditDetailResponse {
  totalCount: number;
  members: IpMemberDto[];
  targets: UnknownTargetBriefDto[];
  paths: AuditPathBriefDto[];
}

export interface AuditPathBriefDto {
  ruleFull: string;
  chainFull: string;
  exitNode: string;
  totalBytes: number;
  tcpBytes: number;
  udpBytes: number;
}

export interface SplitRouteAuditItemDto {
  domain: string;
  totalBytes: number;
  proxyBytes: number;
  directBytes: number;
  minorBytes: number;
  minorShare: number;
  concurrentSplit: boolean;
  proxyTcpBytes: number;
  proxyUdpBytes: number;
  directTcpBytes: number;
  directUdpBytes: number;
  topAppId?: number | null;
  topAppName: string;
  topAppKey: string;
  topAppIcon?: string | null;
  entryGroups: string[];
}

export interface MatchFallbackAuditItemDto {
  domain: string;
  isIp: boolean;
  ipClass?: IpClass | string | null;
  matchBytes: number;
  domainTotalBytes: number;
  matchShare: number;
  proxyBytes: number;
  directBytes: number;
  tcpBytes: number;
  udpBytes: number;
  connCount: number;
  dominantProxyType: number;
  topAppId?: number | null;
  topAppName: string;
  topAppKey: string;
  topAppIcon?: string | null;
  topAppShare: number;
  topChain: string;
  topExit: string;
  topEntryGroup: string;
}

export interface IpMemberDto {
  ip: string;
  totalBytes: number;
  proxyBytes: number;
  directBytes: number;
  tcpBytes: number;
  udpBytes: number;
  topExit: string;
}

export interface IpGroupAuditItemDto {
  prefix: string;
  ipClass: IpClass | string;
  isIpv6: boolean;
  totalBytes: number;
  proxyBytes: number;
  directBytes: number;
  tcpBytes: number;
  udpBytes: number;
  connCount: number;
  ipCount: number;
  topExit: string;
  topChain: string;
  topAppId?: number | null;
  topAppName: string;
  topAppKey: string;
  topAppIcon?: string | null;
}

export interface UnknownTargetBriefDto {
  domain: string;
  totalBytes: number;
  connCount: number;
  topExit: string;
}

export interface UnknownAppSummaryDto {
  totalBytes: number;
  totalShare: number;
  proxyBytes: number;
  directBytes: number;
  connCount: number;
  targetCount: number;
}

export interface UnknownRoutingSummaryDto {
  unknownRuleBytes: number;
  unknownRuleConns: number;
  unknownExitBytes: number;
  unknownExitConns: number;
  targetCount: number;
}

export interface IpAndUnknownAuditDto {
  hiddenPrivateIpCount: number;
  hiddenPrivateIpBytes: number;
  ipGroups: IpGroupAuditItemDto[];
  unknownApp?: UnknownAppSummaryDto | null;
  unknownRouting?: UnknownRoutingSummaryDto | null;
}

export interface RoutingAuditResponse {
  auditTab: RoutingAuditTab | string;
  range: ResolvedRangeMeta;
  semanticsV2Ts?: number | null;
  crossesSemanticsCutoff: boolean;
  scopeIgnoredForAudit: boolean;
  totalCount: number;
  hasMore: boolean;
  splitItems: SplitRouteAuditItemDto[];
  matchItems: MatchFallbackAuditItemDto[];
  ipUnknown?: IpAndUnknownAuditDto | null;
}

export const monitorMetrics = ["network", "cpu", "memory", "temperature", "disk"] as const;
export type Metric = typeof monitorMetrics[number];
export type TemperatureSource = "cpuMax" | "gpuMax" | "ssd" | "battery";
export interface MonitorSettings {
  version: number;
  showIcon: boolean;
  enabled: Metric[];
  order: Metric[];
  intervalSec: 1 | 2 | 3 | 5;
  network: { source: "physical" | "mihomo" | "interface"; interfaceKey: string | null; mode: "downloadFirst" | "dominant" | "dual" };
  memoryMode: "percent" | "used";
  temperatureSource: TemperatureSource;
  leftClick: "showMain" | "system" | "popover";
}
export function defaultMonitor(): MonitorSettings {
  return {
    version: 1, showIcon: true, enabled: [], order: [...monitorMetrics], intervalSec: 2,
    network: { source: "mihomo", interfaceKey: null, mode: "downloadFirst" },
    memoryMode: "percent", temperatureSource: "cpuMax", leftClick: "showMain",
  };
}
export interface Navigation { id: number; page: NavPage; metric?: Metric | null; settingsTab?: SettingsTab | null }

export type UpdateAction = "status" | "check" | "enable" | "disable" | "download" | "defer" | "install" | "releases" | "previous";
export type UpdateError = "network" | "manifest" | "signature" | "codeSignature" | "architecture" |
  "space" | "permission" | "install" | "restore" | "flush" | "draft";
export interface UpdateStatus {
  revision: number;
  current: string;
  supported: boolean;
  automatic: boolean;
  phase: "idle" | "checking" | "downloading" | "verifying" | "ready" | "installing";
  progress: number;
  available: string | null;
  previous: string | null;
  deferred: string | null;
  checkedAt: number | null;
  notes: string;
  error: UpdateError | null;
}
export interface SystemCapabilities {
  platform: string; thermal: boolean; pressure: boolean; graphics: boolean;
  modules: Record<string, number>; interfaces: string[]; sensors: string[]; sensorState: string;
}
export type Reading<T> =
  | { state: "ok"; value: T; sampledAtMs: number }
  | { state: "warming" | "unsupported" | "denied" | "stale" | "error"; reason: string; sampledAtMs: number; value?: never };
export interface InterfaceSample {
  key: string; id: number; kind: string; status: string; physical: boolean;
  rx: string; tx: string; down: number | null; up: number | null;
}
export interface ProcessRow {
  name: string;
  executable?: string;
  pid?: number;
  user?: string | null;
  threads?: number | null;
  cpu: number | null;
  cpuMs: number;
  memory: number;
  read: number;
  written: number;
}
interface MemorySample {
  usedBytes: number; totalBytes: number; appEstimateBytes?: number;
  wiredBytes?: number; compressedBytes?: number; cacheEstimateBytes?: number;
}
export interface SystemSamples {
  cpu?: Reading<{ busyPct: number; userPct?: number; systemPct?: number; idlePct?: number;
    cores: {id: number; pct: number | null; kind?: string}[]; groups?: {kind: string; count: number}[] }>;
  memory?: Reading<MemorySample>;
  pressure?: Reading<string>;
  thermal?: Reading<string>;
  swap?: Reading<number>;
  interfaces?: Reading<InterfaceSample[]>;
  processes?: Reading<{
    rows: ProcessRow[];
    totalCount: number;
    matchedCount: number;
    offset: number;
    queryRevision?: number;
    private: boolean;
    basis: "footprint" | "rss";
  }>;
  sensors?: Reading<Record<string, number>>;
  ssd?: Reading<Record<string, number>>;
  batteryTemp?: Reading<Record<string, number>>;
  volume?: Reading<{ total: number; available: number; used: number; usedPct: number }>;
  io?: Reading<InterfaceSample[]>;
  battery?: Reading<{ percent: number; status: string; health?: string; healthPct?: number; cycles?: number; watts?: number }>;
}
export type MonitorPoint = [number, number | null, number | null];
export type NetworkPoint = [number, Record<string, [number, number]>];
export interface ProcessControl {
  revision: number;
  active: boolean;
}
export interface ProcessQuery {
  revision: number;
  query: string;
  sortBy: string;
  desc: boolean;
  offset: number;
  limit: number;
}
export interface MonitorFrame {
  processControl: ProcessControl;
  epoch: number; seq: number; tsMs: number; samples: SystemSamples;
  history: { full: boolean; cpu: MonitorPoint[]; memory: MonitorPoint[]; network: NetworkPoint[] };
}
export interface MonitorInit {
  subId: number; epoch: number;
  capabilities: Pick<SystemCapabilities, "platform" | "thermal" | "pressure" | "modules" | "graphics">;
}

export interface WindowSession {
  generation: number;
  revision: number;
  controls: ReturnType<typeof import("../stores/windowSession").captureWindowControls> | null;
}

export const logLevels = ["debug", "info", "warning", "error", "fatal"] as const;
export type LogLevel = typeof logLevels[number];
export type LogAction = "start" | "stop" | "clear";
export interface LogEntry {
  seq: number;
  time: number;
  level: LogLevel;
  kind: string;
  payload: string | null;
  reason: string | null;
}
export interface LogCursor {
  epoch: number;
  view: number;
  revision: number;
  seq: number;
}
export interface LogBatch {
  cursor: LogCursor;
  status: "off" | "waiting" | "connecting" | "live" | "retrying";
  first: number;
  snapshot: boolean;
  dropped: number;
  truncated: number;
  entries: LogEntry[];
}
