import { createSignal } from "solid-js";
import { setActivePage } from "./appStore";
import type { HistoryDimensionFilter, ProfileEntityType, RangeIntent, RoutingAuditTab } from "../ipc/types";
import {
  loadRuleFormatPreference,
  saveRuleFormatPreference,
  type ClashRuleFormat,
} from "../utils/clashRule";

export interface ProfileTarget {
  entityType: ProfileEntityType;
  appId?: number | null;
  appKey?: string | null;
  appName?: string | null;
  domain?: string | null;
  label: string;
  auditContext?: { anchorTs: number; intent: RangeIntent; filter: HistoryDimensionFilter };
}

const MAX_STACK_DEPTH = 16;

const [profileStack, setProfileStack] = createSignal<ProfileTarget[]>([]);
const [auditTab, setAuditTab] = createSignal<RoutingAuditTab>("ip_and_unknown");
const [ruleFormat, _setRuleFormat] = createSignal<ClashRuleFormat>(loadRuleFormatPreference());

export function setRuleFormat(next: ClashRuleFormat) {
  _setRuleFormat(next);
  saveRuleFormatPreference(next);
}

export function currentProfileTarget(): ProfileTarget | null {
  const stack = profileStack();
  return stack.length > 0 ? stack[stack.length - 1] : null;
}

export function profileDrawerOpen(): boolean {
  return profileStack().length > 0;
}

export function openEntityProfile(target: ProfileTarget) {
  setProfileStack([target]);
}

export function pushEntityProfile(target: ProfileTarget) {
  setProfileStack((prev) => {
    const top = prev[prev.length - 1];
    if (
      top &&
      top.entityType === target.entityType &&
      ((target.entityType === "app" &&
        ((top.appId != null && top.appId === target.appId) ||
          (top.appKey && top.appKey === target.appKey))) ||
        (target.entityType === "domain" && top.domain === target.domain))
    ) {
      return prev;
    }
    const next = [...prev, { ...target, auditContext: top?.auditContext }];
    return next.length > MAX_STACK_DEPTH ? next.slice(next.length - MAX_STACK_DEPTH) : next;
  });
}

export function popEntityProfile() {
  setProfileStack((prev) => (prev.length > 1 ? prev.slice(0, -1) : []));
}

export function closeEntityProfile() {
  setProfileStack([]);
}

export function openAuditView(tab?: RoutingAuditTab) {
  if (tab) setAuditTab(tab);
  setActivePage("audit");
}

export { auditTab, profileStack, ruleFormat, setAuditTab };
