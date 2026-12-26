import { batch, createSignal } from "solid-js";
import type { ProtocolFilter, RangeIntent, TrafficScope } from "../ipc/types";
import { dimensionFilter } from "./filterStore";
import { auditTab } from "./profileStore";

// Retain audit controls across navigation without reading or writing Overview's filters.
export const [auditIntent, setAuditIntent] = createSignal<RangeIntent>({ kind: "rolling", preset: "24h" });
export const [auditScope, setAuditScope] = createSignal<TrafficScope>("proxy");
export const [auditProtocol, setAuditProtocol] = createSignal<ProtocolFilter>("all");
export const [auditSearch, setAuditSearch] = createSignal("");
export const [auditMinBytes, setAuditMinBytes] = createSignal(0);
export const [auditMinMixPercent, setAuditMinMixPercent] = createSignal(0);
export const [hidePrivateIps, setHidePrivateIps] = createSignal(true);
export const [groupByNetwork, setGroupByNetwork] = createSignal(false);
const [refreshTick, setRefreshTick] = createSignal(0);

export function auditContext() {
  void refreshTick();
  const scope = auditTab() === "split_route" ? "proxy_and_direct" : auditScope();
  return {
    intent: auditIntent(),
    anchorTs: Math.floor(Date.now() / 1000),
    filter: dimensionFilter(scope, auditProtocol()),
  };
}

export function refreshAudit() {
  setRefreshTick(n => n + 1);
}

export function clearAuditFilters() {
  batch(() => {
    setAuditSearch("");
    setAuditProtocol("all");
    setAuditScope("proxy");
    setAuditMinBytes(0);
    setAuditMinMixPercent(0);
  });
}
