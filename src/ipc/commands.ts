import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  DiscoveredBackend,
  DomainMode,
  OverviewSnapshot,
  ProxiesSnapshotDto,
  ProxyMode,
  RankItem,
  StorageStats,
  SubscriptionInfoDto,
  TrafficFilter,
} from "./types";

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function getOverviewSnapshot(
  filter: TrafficFilter,
  domainMode: DomainMode,
  proxyMode: ProxyMode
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
  });
}

export async function closeConnections(ids?: string[]): Promise<number> {
  if (!isTauri()) return 0;
  return invoke<number>("close_connections", { ids: ids ?? null });
}

export async function discoverControllers(): Promise<DiscoveredBackend[]> {
  if (!isTauri()) return [];
  return invoke<DiscoveredBackend[]>("discover_controllers");
}

export async function getDomainChildren(
  filter: TrafficFilter,
  rootDomain: string
): Promise<RankItem[]> {
  if (!isTauri()) return [];
  return invoke<RankItem[]>("get_domain_children", { filter, rootDomain });
}

export async function getAppProcesses(
  filter: TrafficFilter,
  appId: number
): Promise<RankItem[]> {
  if (!isTauri()) return [];
  return invoke<RankItem[]>("get_app_processes", { filter, appId });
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
  secret: string
): Promise<string> {
  if (!isTauri()) return "mock";
  return invoke<string>("test_controller_connection", { controllerUrl, secret });
}

export async function getSettings(): Promise<AppSettings> {
  if (!isTauri()) {
    return {
      controllerUrl: "http://127.0.0.1:9090",
      secret: "",
      autoStart: false,
      showTraySpeed: false,
      retentionMinuteDays: 7,
      retentionHourDays: 90,
      language: "zh",
      overviewRefreshSec: 1,
      delayTestUrl: "http://www.gstatic.com/generate_204",
      delayTestTimeoutMs: 5000,
      hideUnavailableNodes: false,
      proxySortMode: "default",
    };
  }
  return invoke<AppSettings>("get_settings");
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  if (!isTauri()) return settings;
  return invoke<AppSettings>("save_settings", { settings });
}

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

export async function selectProxyNode(group: string, node: string): Promise<void> {
  if (!isTauri()) return;
  return invoke<void>("select_proxy_node", { group, node });
}

export async function testProxyDelay(node: string): Promise<number | null> {
  if (!isTauri()) return null;
  return invoke<number | null>("test_proxy_delay", { node });
}

export async function testGroupDelay(group: string): Promise<Record<string, number>> {
  if (!isTauri()) return {};
  return invoke<Record<string, number>>("test_group_delay", { group });
}

export async function updateProxyProvider(name: string): Promise<ProxiesSnapshotDto> {
  if (!isTauri()) return getProxiesSnapshot();
  return invoke<ProxiesSnapshotDto>("update_proxy_provider", { name });
}

export async function refreshProfileUserinfo(
  profileId: string
): Promise<SubscriptionInfoDto | null> {
  if (!isTauri()) return null;
  return invoke<SubscriptionInfoDto | null>("refresh_profile_userinfo", { profileId });
}

export async function openClashClient(clientName: string): Promise<void> {
  if (!isTauri()) return;
  return invoke<void>("open_clash_client", { clientName });
}
