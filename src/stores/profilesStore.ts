import { createEffect, createMemo, createRoot, createSignal, onCleanup } from "solid-js";
import { listen } from "@tauri-apps/api/event";
import { listProfiles, updateProfile } from "../ipc/commands";
import type {
  EditorTab,
  PicoRule,
  ProfileList,
  ProfileSummary,
} from "../ipc/types";
import { activePage, committedPage, coreStatus, refreshCoreStatus, setActivePage, windowVisible } from "./appStore";
import { profileNames } from "../utils/profiles";
import { maskSubscriptionName } from "./privacyStore";

export type EditorIntent =
  | { scope: "global"; tab: EditorTab }
  | { scope: "profile"; uid: string; tab: EditorTab; prefillRule?: Omit<PicoRule, "id"> };

const [list, setList] = createSignal<ProfileList>();
export const [readError, setReadError] = createSignal(false);
export const [targetUid, setTargetUid] = createSignal<string>();
export const [editorIntent, setEditorIntent] = createSignal<EditorIntent>();
export const [batching, setBatching] = createSignal(false);
export const [batchResult, setBatchResult] = createSignal<{
  success: number;
  failed: string[];
  partial: boolean;
  unchanged: number;
  incoming: number;
}>();
const [jobs, setJobs] = createSignal(new Set<string>());
export const profiles = () => list()?.items;
export const globalSummary = () => list()?.globalSummary;
const names = createRoot(() => createMemo(() => profileNames(profiles() ?? [])));
export const displayName = (item: ProfileSummary) =>
  maskSubscriptionName(names().get(item.uid) ?? item.name);
export const currentUid = () => (coreStatus()?.source === "managed" ? list()?.current : null);
export const updating = (item: ProfileSummary) => jobs().has(item.uid) || item.updating;

let readId = 0;
export async function reloadProfiles() {
  const id = ++readId;
  try {
    const next = await listProfiles();
    if (id === readId && next.serial >= (list()?.serial ?? 0)) {
      setList(next);
      setReadError(false);
    }
  } catch {
    if (id === readId) setReadError(true);
  }
}

export function watchProfiles(owner: "profiles" | "proxies") {
  const source = createMemo(() => coreStatus()?.source);
  createEffect(() => {
    if (activePage() !== owner || committedPage() !== owner || !windowVisible()) return;
    if (owner === "proxies" && source() !== "managed") return;
    let disposed = false;
    let timer: number | undefined;
    const schedule = () => {
      if (disposed) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(reloadProfiles, 50);
    };
    const subscription = listen<{ serial: number; uid: string | null }>(
      "pico://profiles-updated",
      schedule,
    )
      .catch(() => undefined);
    // Listen before reading so no update is missed during the initial request.
    void subscription.then(() => {
      if (disposed) return;
      window.clearTimeout(timer);
      void reloadProfiles();
    });
    onCleanup(() => {
      disposed = true;
      window.clearTimeout(timer);
      void subscription.then((stop) => stop?.());
    });
  });
}

export function locateProfile(uid: string) {
  setTargetUid(uid);
  setActivePage("profiles");
}

export function openGlobalEditor(tab: EditorTab) {
  setEditorIntent({ scope: "global", tab });
  setActivePage("profiles");
}

export function openProfileRuleDraft(uid: string, prefillRule: Omit<PicoRule, "id">) {
  setEditorIntent({ scope: "profile", uid, tab: "rules", prefillRule });
  setActivePage("profiles");
}

export async function updateOne(uid: string) {
  const item = profiles()?.find((p) => p.uid === uid);
  if (!item || item.kind !== "remote" || updating(item)) return false;
  setJobs((prev) => new Set(prev).add(uid));
  try {
    const after = (await updateProfile(uid)).items.find((p) => p.uid === uid);
    return after?.conflict ? "incoming" : after?.revision === item.revision ? "unchanged" : "changed";
  } finally {
    await refreshCoreStatus().catch(() => {});
    await reloadProfiles();
    setJobs((prev) => {
      const next = new Set(prev);
      next.delete(uid);
      return next;
    });
  }
}

export async function updateMany(ids: string[]) {
  if (batching()) return;
  setBatching(true);
  setBatchResult(undefined);
  let success = 0,
    partial = false,
    unchanged = 0,
    incoming = 0;
  const failed: string[] = [];
  try {
    for (const uid of ids) {
      try {
        const result = await updateOne(uid);
        if (result) success++;
        if (result === "unchanged") unchanged++;
        if (result === "incoming") incoming++;
      } catch (e) {
        if (String(e) === "selection_partial") {
          partial = true;
          success++;
        } else if (!["missing_profile", "updating"].includes(String(e))) failed.push(uid);
      }
    }
    setBatchResult({ success, failed, partial, unchanged, incoming });
  } finally {
    setBatching(false);
  }
}
