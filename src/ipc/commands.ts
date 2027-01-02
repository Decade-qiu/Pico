import { defaultMonitor } from "./types";
import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings, CoreStatus, SysProxyStatus, ServiceAction, TunAction,
  UpdateStatus, UpdateAction,
  WindowSession, LogAction, LogBatch, LogCursor,
  Navigation, ProcessControl, ProcessQuery, SystemCapabilities,
  AuditDetail,
  AuditDetailResponse,
  BucketInspectRequest,
  CloseSwitchConnectionsRequest,
  BucketInspectionDto,
  DiscoveredBackend,
  DomainMode,
  EntityProfileRequest,
  EntityProfileResponse,
  HistoryDimensionPageRequest,
  HistoryOverviewRequest,
  HistoryOverviewSnapshot,
  LocalTimeValidation,
  OverviewSnapshot,
  ProxiesSnapshotDto,
  ProxyMode,
  QuickSearchItemDto,
  RankItem,
  RankedDimensionPage,
  ResolvedSavedViewChipsDto,
  RoutingAuditRequest,
  RoutingAuditResponse,
  RoutingMode,
  SavedFilterChip,
  SavedViewDto,
  StorageStats,
  ProfileOptions, ProfileChange, ProfileDocument, ProfileEditSession, ProfileSummary,
  ProfileList,
  PreviewRuntime,
  ActiveRuntimeYaml,
  EditorDocKind,
  EditorPayload,
  EditorPreview,
  EditorScope,
  EditorWorkspace,
  PicoRule,
  ScriptTestResult,
  GeoStatus,
  SwitchCheckReportDto,
  SwitchCheckSummaryDto,
  TrafficFilter,
} from "./types";

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function getOverviewSnapshot(
  filter: TrafficFilter,
  domainMode: DomainMode,
  proxyMode: ProxyMode,
  automatic = false
): Promise<OverviewSnapshot> {
  if (!isTauri()) {
    const now = Math.floor(Date.now() / 1000);
    const span = filter.endTs - filter.startTs;
    const bucketSec = span > 300 ? 3600 : span > 120 ? 5 : 1;
    const timestamps = bucketSec === 3600
      ? [now - 3600, now]
      : Array.from({ length: Math.floor(span / bucketSec) + 1 }, (_, i) => filter.startTs + i * bucketSec);
    return {
      proxyUp: 0,
      proxyDown: 0,
      directUp: 0,
      directDown: 0,
      totalConns: 0,
      bucketSec,
      series: [timestamps, timestamps.map(() => 0), timestamps.map(() => 0)],
      topApps: [],
      topDomains: [],
      topProxies: [],
      topRules: [],
      coverage: [],
    };
  }
  return invoke<OverviewSnapshot>("get_overview_snapshot", {
    filter,
    domainMode,
    proxyMode,
    automatic,
  });
}

export async function validateCustomRange(params: {
  startDate: string;
  startTime?: string;
  startUtcOffsetSec?: number;
  endDate: string;
  endTime?: string;
  endUtcOffsetSec?: number;
  anchorTs?: number;
}): Promise<LocalTimeValidation> {
  if (!isTauri()) {
    const startTs = Math.floor(new Date(`${params.startDate}T${params.startTime || "00:00"}:00`).getTime() / 1000);
    const endDateObj = params.endTime
      ? new Date(`${params.endDate}T${params.endTime}:00`)
      : new Date(new Date(`${params.endDate}T00:00:00`).getTime() + 86400 * 1000);
    const endTs = Math.floor(endDateObj.getTime() / 1000);
    const now = params.anchorTs ?? Math.floor(Date.now() / 1000);
    if (startTs >= now) {
      return {
        ok: false,
        clippedToNow: false,
        errorCode: "future_start",
        startOffsetCandidates: [],
        endOffsetCandidates: [],
      };
    }
    if (endTs <= startTs) {
      return {
        ok: false,
        clippedToNow: false,
        errorCode: "inverted_or_empty_range",
        startOffsetCandidates: [],
        endOffsetCandidates: [],
      };
    }
    const clipped = endTs > now;
    return {
      ok: true,
      startTs,
      endTs: clipped ? now : endTs,
      clippedToNow: clipped,
      startOffsetCandidates: [],
      endOffsetCandidates: [],
    };
  }
  return invoke<LocalTimeValidation>("validate_custom_range", {
    startDate: params.startDate,
    startTime: params.startTime ?? null,
    startUtcOffsetSec: params.startUtcOffsetSec ?? null,
    endDate: params.endDate,
    endTime: params.endTime ?? null,
    endUtcOffsetSec: params.endUtcOffsetSec ?? null,
    anchorTs: params.anchorTs ?? null,
  });
}

export async function getHistoryOverview(
  request: HistoryOverviewRequest
): Promise<HistoryOverviewSnapshot> {
  if (!isTauri()) {
    const now = request.anchorTs ?? Math.floor(Date.now() / 1000);
    const start = now - 3600;
    const emptyPage: RankedDimensionPage = {
      items: [],
      totalCount: 0,
      offset: 0,
      limit: request.pageSize ?? 100,
      hasMore: false,
    };
    return {
      range: {
        requestedStartTs: start,
        requestedEndTs: now,
        effectiveStartTs: start,
        effectiveEndTs: now,
        cutoffTs: now,
        utcOffsetSec: -new Date().getTimezoneOffset() * 60,
        timezoneLabel: "UTC",
        isFixedHistory: false,
        isClippedToNow: false,
        isZoomed: Boolean(request.zoom),
        dataTier: "minute",
        bucketSec: 60,
        coarsenedForBucketCap: false,
      },
      staleFlushTimeout: false,
      totals: {
        proxyUp: 0,
        proxyDown: 0,
        directUp: 0,
        directDown: 0,
        rejectUp: 0,
        rejectDown: 0,
        totalConns: 0,
        activeTotalBytes: 0,
      },
      series: [[start, now], [0, 0], [0, 0]],
      bucketEnds: [start + 60, now + 60],
      bucketStates: ["unknown", "unknown"],
      bucketReasons: ["unknown", "unknown"],
      coverage: {
        totalSec: 3600,
        activeSec: 0,
        estimatedSec: 0,
        partialSec: 0,
        pausedSec: 0,
        disconnectedSec: 0,
        missingSec: 0,
        unknownSec: 3600,
        credibleForCompare: false,
        archivedPrecision: "exact",
        quality: "unknown",
        segments: [],
        segmentsTruncated: false,
      },
      apps: emptyPage,
      domains: emptyPage,
      proxies: emptyPage,
      rules: emptyPage,
    };
  }
  return invoke<HistoryOverviewSnapshot>("get_history_overview", { request });
}

export async function getHistoryDimensionPage(
  request: HistoryDimensionPageRequest
): Promise<RankedDimensionPage> {
  if (!isTauri()) {
    return {
      items: [],
      totalCount: 0,
      offset: request.offset,
      limit: request.limit,
      hasMore: false,
    };
  }
  return invoke<RankedDimensionPage>("get_history_dimension_page", { request });
}

export async function inspectTimeBucket(
  request: BucketInspectRequest
): Promise<BucketInspectionDto> {
  if (!isTauri()) {
    const dur = Math.max(1, request.endTs - request.startTs);
    return {
      startTs: request.startTs,
      endTs: request.endTs,
      upBytes: 0,
      downBytes: 0,
      totalBytes: 0,
      connCount: 0,
      dataTier: "minute",
      coverageState: "unknown",
      coveredSec: 0,
      durationSec: dur,
      topApps: [],
      topDomains: [],
      canZoomDirectly: dur >= 15,
      suggestedZoomStartTs: request.startTs,
      suggestedZoomEndTs: Math.max(request.endTs, request.startTs + 15),
    };
  }
  return invoke<BucketInspectionDto>("inspect_time_bucket", { request });
}

export async function getEntityProfile(
  request: EntityProfileRequest
): Promise<EntityProfileResponse> {
  if (!isTauri()) {
    const now = request.anchorTs ?? Math.floor(Date.now() / 1000);
    return {
      entityType: request.entityType,
      appId: request.appId ?? null,
      appKey: request.appKey ?? null,
      displayName: request.appName ?? request.domain ?? request.appKey ?? "Unknown",
      iconCache: null,
      domain: request.domain ?? null,
      isIp: false,
      ipClass: null,
      range: {
        requestedStartTs: now - 3600,
        requestedEndTs: now,
        effectiveStartTs: now - 3600,
        effectiveEndTs: now,
        cutoffTs: now,
        utcOffsetSec: -new Date().getTimezoneOffset() * 60,
        timezoneLabel: "UTC",
        isFixedHistory: false,
        isClippedToNow: false,
        isZoomed: Boolean(request.zoom),
        dataTier: "minute",
        bucketSec: 60,
        coarsenedForBucketCap: false,
      },
      dataTier: "minute",
      semanticsV2Ts: null,
      crossesSemanticsCutoff: false,
      totals: {
        proxyUp: 0,
        proxyDown: 0,
        directUp: 0,
        directDown: 0,
        rejectUp: 0,
        rejectDown: 0,
        unknownUp: 0,
        unknownDown: 0,
        tcpBytes: 0,
        udpBytes: 0,
        totalBytes: 0,
        totalConns: 0,
      },
      driftSlots: [],
      driftLegend: [],
      routes: [],
      relatedEntities: [],
      subItems: [],
      subItemsArchived: false,
    };
  }
  return invoke<EntityProfileResponse>("get_entity_profile", { request });
}

export async function getRoutingAudit(
  request: RoutingAuditRequest
): Promise<RoutingAuditResponse> {
  if (!isTauri()) {
    const now = request.anchorTs ?? Math.floor(Date.now() / 1000);
    return {
      auditTab: request.auditTab,
      range: {
        requestedStartTs: now - 3600,
        requestedEndTs: now,
        effectiveStartTs: now - 3600,
        effectiveEndTs: now,
        cutoffTs: now,
        utcOffsetSec: -new Date().getTimezoneOffset() * 60,
        timezoneLabel: "UTC",
        isFixedHistory: false,
        isClippedToNow: false,
        isZoomed: Boolean(request.zoom),
        dataTier: "minute",
        bucketSec: 60,
        coarsenedForBucketCap: false,
      },
      semanticsV2Ts: null,
      crossesSemanticsCutoff: false,
      scopeIgnoredForAudit: false,
      totalCount: 0,
      hasMore: false,
      splitItems: [],
      matchItems: [],
      ipUnknown:
        request.auditTab === "ip_and_unknown"
          ? {
              hiddenPrivateIpCount: 0,
              hiddenPrivateIpBytes: 0,
              ipGroups: [],
              unknownApp: null,
              unknownRouting: null,
            }
          : null,
    };
  }
  return invoke<RoutingAuditResponse>("get_routing_audit", { request });
}

export async function getRoutingAuditDetail(
  request: RoutingAuditRequest,
  detail: AuditDetail
): Promise<AuditDetailResponse> {
  if (!isTauri()) {
    return {
      totalCount: 0,
      members: [],
      targets: [],
      paths: [],
    };
  }
  return invoke<AuditDetailResponse>("get_routing_audit_detail", { request, detail });
}

export async function closeConnections(ids?: string[]): Promise<number> {
  if (!isTauri()) return 0;
  return invoke<number>("close_connections", { generation, ids: ids ?? null });
}

export async function discoverControllers(): Promise<DiscoveredBackend[]> {
  if (!isTauri()) return [];
  return invoke<DiscoveredBackend[]>("discover_controllers");
}

export async function getDomainChildren(
  filter: TrafficFilter,
  rootDomain: string,
  explicitHalfOpen?: boolean
): Promise<RankItem[]> {
  if (!isTauri()) return [];
  return invoke<RankItem[]>("get_domain_children", {
    filter,
    rootDomain,
    explicitHalfOpen: explicitHalfOpen ?? null,
  });
}

export async function getAppProcesses(
  filter: TrafficFilter,
  appId: number,
  explicitHalfOpen?: boolean
): Promise<RankItem[]> {
  if (!isTauri()) return [];
  return invoke<RankItem[]>("get_app_processes", {
    filter,
    appId,
    explicitHalfOpen: explicitHalfOpen ?? null,
  });
}

export async function getStorageStats(): Promise<StorageStats> {
  if (!isTauri()) {
    return {
      dbBytes: 0,
      dbMainBytes: 0,
      dbWalBytes: 0,
      iconsBytes: 0,
      iconsCount: 0,
      minuteRows: 0,
      hourRows: 0,
      dayRows: 0,
      processRows: 0,
      appCount: 0,
      processCount: 0,
      domainCount: 0,
      proxyCount: 0,
      ruleCount: 0,
    };
  }
  return invoke<StorageStats>("get_storage_stats");
}

export async function compactDatabase(): Promise<StorageStats> {
  if (!isTauri()) return getStorageStats();
  return invoke<StorageStats>("compact_database");
}

export async function clearIconCache(): Promise<StorageStats> {
  if (!isTauri()) return getStorageStats();
  return invoke<StorageStats>("clear_icon_cache");
}

export async function openDataDir(): Promise<void> {
  if (!isTauri()) return;
  return invoke<void>("open_data_dir");
}

export async function testControllerConnection(
  controllerUrl: string,
  secret: string, discovered = false
): Promise<string> {
  if (!isTauri()) return "mock";
  return invoke<string>("test_controller_connection", { controllerUrl, secret, discovered });
}

export async function getSettings(): Promise<AppSettings> {
  if (!isTauri()) {
    return {
      controllerUrl: "http://127.0.0.1:9090",
      secret: "",
      autoStart: false,
      showTraySpeed: false,
      monitor: defaultMonitor(),
      retentionMinuteDays: 7,
      retentionHourDays: 90,
      language: "zh",
      overviewRefreshSec: 1,
      delayTestUrl: "http://www.gstatic.com/generate_204",
      delayTestTimeoutMs: 5000,
      hideUnavailableNodes: false,
      proxySortMode: "default",
      privacyMode: false,
      favoriteNodes: [],
      recentProxySwitches: [],
      appearanceMode: "system",
      themeId: "native",
      accentId: "blue",
      chartPaletteId: "classic",
      vibrancy: "auto",
      sysproxyAutoEnable: false,
      sysproxyGuard: false,
      sysproxyGuardIntervalSec: 30,
      sysproxyBypass: [
        "127.0.0.1",
        "localhost",
        "*.local",
        "169.254.0.0/16",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "100.64.0.0/10",
        "fc00::/7",
        "fe80::/10",
        "::1",
        "*.crashlytics.com",
      ],
      coreFindProcessMode: "always",
    };
  }
  return invoke<AppSettings>("get_settings");
}

export async function applyWindowAppearance(prefs?: {
  appearanceMode?: string;
  themeId?: string;
  vibrancy?: string;
}): Promise<void> {
  if (!isTauri()) return;
  return invoke("apply_window_appearance", {
    appearanceMode: prefs?.appearanceMode,
    themeId: prefs?.themeId,
    vibrancy: prefs?.vibrancy,
  });
}

let generation = 0;
export function acceptCoreGeneration(next: number) { generation = next; }
export const getCoreStatus = () => invoke<CoreStatus>("get_core_status");
export const manageCoreService = (action: ServiceAction) =>
  invoke<CoreStatus>("manage_core_service", { action, generation });
export const manageTun = (action: TunAction) =>
  invoke<CoreStatus>("manage_tun", { action, generation });
export const importCoreProfile = (url?: string) =>
  invoke<CoreStatus>("import_core_profile", { url, generation });
export const activateProfile = (draft: string, port?: number) =>
  invoke<CoreStatus>("activate_profile", { draft, generation, port: port ?? null });
export const listProfiles = () => invoke<ProfileList>("list_profiles");
export const importRemoteProfile = (url:string,options:ProfileOptions,copy=false) =>
  invoke<string>("import_remote_profile",{url,options,copy,generation});
export const importLocalProfileFile = () =>
  invoke<ProfileList>("import_local_profile_file", { generation });
export const updateProfile = (uid: string) =>
  invoke<ProfileList>("update_profile", { uid, generation });
export const updateProfileMeta = ({uid,version}:ProfileSummary, options:ProfileOptions) =>
  invoke<ProfileList>("update_profile_meta", {uid,version,options});
export const deleteProfile = ({uid,version}:ProfileSummary) => invoke<ProfileList>("delete_profile", {uid,version});
export const previewRuntimeConfig = (uid: string, current = false) =>
  invoke<PreviewRuntime>("preview_runtime_config", { uid, current });
export const readActiveRuntimeYaml = () =>
  invoke<ActiveRuntimeYaml>("read_active_runtime_yaml");
export const authorizeProfileScript = (
  target: { uid?: string | null; version: string },
  scope: string,
  digest: string,
) =>
  invoke<ProfileList>("authorize_profile_script", {
    scope,
    uid: target.uid ?? null,
    version: target.version,
    digest,
  });
export const revokeProfileScriptAuthorization = (
  scope: EditorScope,
  uid: string | null,
  digest?: string | null,
) =>
  invoke<ProfileList>("revoke_profile_script_authorization", {
    scope,
    uid,
    digest: digest ?? null,
  });
export const readProfileWorkspace = (scope: EditorScope, uid: string | null = null) =>
  invoke<EditorWorkspace>("read_profile_workspace", { scope, uid });
export const saveProfileWorkspaceDraft = (
  scope: EditorScope,
  uid: string | null,
  version: string,
  docKind: EditorDocKind,
  body: string | null = null,
  picoRules: PicoRule[] | null = null,
) =>
  invoke<EditorWorkspace>("save_profile_workspace_draft", {
    request: {
      scope,
      uid,
      version,
      docKind,
      body,
      picoRules,
    },
  });
export const previewProfileWorkspace = (
  scope: EditorScope,
  uid: string | null,
  version: string,
  payload: EditorPayload,
) =>
  invoke<EditorPreview>("preview_profile_workspace", {
    scope,
    uid,
    version,
    payload,
    generation,
  });
export const applyProfileWorkspace = (previewToken: string) =>
  invoke<CoreStatus>("apply_profile_workspace", { previewToken, generation });
export const testProfileWorkspaceScript = (
  scope: EditorScope,
  uid: string | null,
  sampleUid: string,
  body: string,
) =>
  invoke<ScriptTestResult>("test_profile_workspace_script", {
    scope,
    uid,
    sampleUid,
    body,
    generation,
  });
export const testProfileScript = (uid: string) =>
  invoke<PreviewRuntime>("test_profile_script", { uid });
export const activateSavedProfile = ({uid,previewToken,revision}:PreviewRuntime) =>
  invoke<CoreStatus>("activate_saved_profile", {uid,generation,previewToken,revision});
export const setProfileEditing = (session: ProfileEditSession, editing: boolean) =>
  invoke<void>("set_profile_editing", { ...session, editing });
export const readProfileDocument = (uid:string) => invoke<ProfileDocument>("read_profile_document",{uid});
export const saveProfileDraft = (uid:string,version:string,body:string|null) =>
  invoke<ProfileDocument>("save_profile_draft",{uid,version,body});
export const copyProfileLocal = (uid:string,version:string,body:string) =>
  invoke<string>("copy_profile_local",{uid,version,body});
export const previewProfileChange = (uid:string,version:string,change:ProfileChange) =>
  invoke<PreviewRuntime>("preview_profile_change",{uid,version,change,generation});
export const getGeoStatus = () => invoke<GeoStatus>("get_geo_status");
export const updateGeo = () => invoke<GeoStatus>("update_geo", { generation });
export const restartCore = (port?: number) =>
  invoke<CoreStatus>("restart_core", { generation, port: port ?? null });
export const clearCoreOwnerConflict = () =>
  invoke<CoreStatus>("clear_core_owner_conflict", { generation });
export const reclaimCoreOwnerConflict = () =>
  invoke<CoreStatus>("reclaim_core_owner_conflict", { generation });
export const leaveManagedCore = (resume: boolean) =>
  invoke<CoreStatus>("leave_managed_core", { resume, generation });

const MOCK_SYSPROXY_STATUS: SysProxyStatus = {
  seq: 0,
  supported: false,
  simulated: false,
  desired: false,
  state: "unsupported",
  canEnable: false,
  corePort: null,
  activePort: null,
  serviceName: null,
  osHttpEnabled: false,
  osHttpsEnabled: false,
  osSocksEnabled: false,
  osPacEnabled: false,
  osAutoDiscovery: false,
  osMatchesPico: false,
  guardEnabled: false,
  guardIntervalSec: 30,
  guardPaused: false,
  autoEnableOnStart: false,
  bypass: [],
  hasPendingRecovery: false,
  lastNotice: null,
  error: null,
  conflict: null,
};

export async function getSystemProxyStatus(): Promise<SysProxyStatus> {
  if (!isTauri()) return MOCK_SYSPROXY_STATUS;
  return invoke<SysProxyStatus>("get_system_proxy_status");
}

export async function cancelSystemProxyPacConfirmation(): Promise<SysProxyStatus> {
  if (!isTauri()) return MOCK_SYSPROXY_STATUS;
  return invoke<SysProxyStatus>("cancel_system_proxy_pac_confirmation");
}

export async function setSystemProxy(
  enabled: boolean,
  confirmToken?: string | null
): Promise<SysProxyStatus> {
  if (!isTauri()) return MOCK_SYSPROXY_STATUS;
  return invoke<SysProxyStatus>("set_system_proxy", {
    generation,
    enabled,
    confirmToken: confirmToken ?? null,
  });
}

export async function restoreSystemProxy(
  forceRestoreAmbiguous?: boolean
): Promise<SysProxyStatus> {
  if (!isTauri()) return MOCK_SYSPROXY_STATUS;
  return invoke<SysProxyStatus>("restore_system_proxy", {
    forceRestoreAmbiguous: forceRestoreAmbiguous ?? null,
  });
}

export async function resetSysproxyBypass(): Promise<SysProxyStatus> {
  if (!isTauri()) return MOCK_SYSPROXY_STATUS;
  return invoke<SysProxyStatus>("reset_sysproxy_bypass", { generation });
}

export async function saveSettings(settings: AppSettings, patch: Partial<AppSettings>, discovered = false): Promise<AppSettings> {
  if (!isTauri()) return settings;
  return invoke<AppSettings>("save_settings", { patch, revision: settings.revision, discovered });
}

/** Preserve zero-valued probes for the timeout filter. */
export async function getProxiesSnapshot(): Promise<ProxiesSnapshotDto> {
  if (!isTauri()) {
    return {
      mode: "rule",
      groups: [],
      nodes: {},
      subscriptions: [],
    };
  }
  return invoke<ProxiesSnapshotDto>("get_proxies_snapshot");
}

export async function setProxyMode(mode: RoutingMode): Promise<string> {
  if (!isTauri()) {
    return mode === "direct" ? "Direct" : mode === "global" ? "Global" : "Rule";
  }
  return invoke<string>("set_proxy_mode", { generation, mode });
}

export async function selectProxyNode(
  group: string,
  node: string,
  fromNode?: string
): Promise<SwitchCheckSummaryDto | null> {
  if (!isTauri()) return null;
  return invoke<SwitchCheckSummaryDto | null>("select_proxy_node", { generation,
    group,
    node,
    fromNode: fromNode ?? null,
  });
}

export async function closeSwitchConnections({ checkId, ids }: CloseSwitchConnectionsRequest): Promise<number> {
  if (!isTauri()) return 0;
  return invoke<number>("close_switch_connections", { generation, checkId, ids });
}

export async function inspectSwitchConnections(): Promise<SwitchCheckReportDto> {
  if (!isTauri()) {
    return {
      status: "none",
      summary: null,
      staleConnections: [],
      newConnections: [],
      staleTotalCount: 0,
      newTotalCount: 0,
      truncated: false,
      checkedAt: Math.floor(Date.now() / 1000),
    };
  }
  return invoke<SwitchCheckReportDto>("inspect_switch_connections");
}

export async function dismissSwitchCheck(): Promise<void> {
  if (!isTauri()) return;
  return invoke<void>("dismiss_switch_check");
}

export async function listSavedViews(): Promise<SavedViewDto[]> {
  if (!isTauri()) return [];
  return invoke<SavedViewDto[]>("list_saved_views");
}

export async function saveSavedView(view: SavedViewDto): Promise<SavedViewDto> {
  if (!isTauri()) return view;
  return invoke<SavedViewDto>("save_saved_view", { view });
}

export async function deleteSavedView(id: string): Promise<boolean> {
  if (!isTauri()) return true;
  return invoke<boolean>("delete_saved_view", { id });
}

export async function resolveSavedViewChips(
  chips: SavedFilterChip[]
): Promise<ResolvedSavedViewChipsDto> {
  if (!isTauri()) {
    return {
      resolved: chips.map((c) => ({
        kind: c.kind,
        mode: c.mode,
        id: null,
        value: c.stableKey,
        stableKey: c.stableKey,
        label: c.label,
      })),
      expired: [],
    };
  }
  return invoke<ResolvedSavedViewChipsDto>("resolve_saved_view_chips", { chips });
}

export async function quickSearchEntities(
  query: string,
  kindFilter?: string | null,
  limit = 30
): Promise<QuickSearchItemDto[]> {
  if (!isTauri()) return [];
  return invoke<QuickSearchItemDto[]>("quick_search_entities", {
    query,
    kindFilter: kindFilter ?? null,
    limit: Math.min(30, Math.max(1, limit)),
  });
}

export async function testProxyDelay(node: string): Promise<number | null> {
  if (!isTauri()) return null;
  return invoke<number | null>("test_proxy_delay", { generation, node });
}

export async function testGroupDelay(group: string): Promise<Record<string, number>> {
  if (!isTauri()) return {};
  return invoke<Record<string, number>>("test_group_delay", { generation, group });
}

export async function updateProxyProvider(name: string): Promise<ProxiesSnapshotDto> {
  if (!isTauri()) return getProxiesSnapshot();
  return invoke<ProxiesSnapshotDto>("update_proxy_provider", { generation, name });
}

export function setProcessMonitor(subId: number, control: ProcessControl): Promise<void> {
  return invoke("set_process_monitor", { subId, control });
}

export function setProcessQuery(subId: number, query: ProcessQuery): Promise<void> {
  if (!isTauri()) return Promise.resolve();
  return invoke("set_process_query", { subId, query });
}

export async function getSystemCapabilities(retry = false): Promise<SystemCapabilities> {
  if (!isTauri()) return {
    platform: "browser", thermal: false, pressure: false, graphics: false,
    modules: {}, interfaces: [], sensors: [], sensorState: "unsupported",
  };
  return invoke<SystemCapabilities>("get_system_capabilities", { retry });
}

export const takePendingNavigation = () => invoke<Navigation | null>("take_pending_navigation");

export const getWindowSession = () => invoke<WindowSession>("get_window_session");
export const saveWindowSession = (session: WindowSession) =>
  invoke<void>("save_window_session", { session });
export const mainWindowReady = (generation: number) =>
  invoke<void>("main_window_ready", { generation });
export const appUpdate = (action: UpdateAction) => invoke<UpdateStatus>("app_update", { action });
export const setEditorPending = (generation: number, revision: number, pending: boolean) =>
  invoke<void>("set_editor_pending", { generation, revision, pending });

export const openLogView = () => invoke<LogBatch | null>("open_log_view");
export const detachLogView = (view: number) => invoke<void>("detach_log_view", { view });
export const controlLogs = (cursor: LogCursor, action: LogAction) =>
  invoke<LogBatch | null>("control_logs", { cursor, action });
export const nextLogBatch = (cursor: LogCursor) =>
  invoke<LogBatch | null>("next_log_batch", { cursor });
