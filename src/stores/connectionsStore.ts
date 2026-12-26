import { createSignal } from "solid-js";
import type { ProtocolFilter } from "../ipc/types";

export type ConnTab = "active" | "closed";
export type ConnSortBy = "rate" | "total" | "time";

function readLS(key: string): string | null {
  try {
    return typeof localStorage !== "undefined" ? localStorage.getItem(key) : null;
  } catch {
    return null;
  }
}

function writeLS(key: string, val: string) {
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(key, val);
  } catch {
    // ignore
  }
}

const initTab: ConnTab = readLS("pico.conn.tab") === "closed" ? "closed" : "active";
const initOnlyProxy = readLS("pico.conn.onlyProxy") === "1";
const rawProto = readLS("pico.conn.protocol");
const initProto: ProtocolFilter = rawProto === "tcp" || rawProto === "udp" ? rawProto : "all";
const rawSort = readLS("pico.conn.sortBy");
const initSort: ConnSortBy =
  rawSort === "total" || rawSort === "time" || rawSort === "rate" ? rawSort : "rate";

const [connTab, _setConnTab] = createSignal<ConnTab>(initTab);
const [connOnlyProxy, _setConnOnlyProxy] = createSignal<boolean>(initOnlyProxy);
const [connProtocol, _setConnProtocol] = createSignal<ProtocolFilter>(initProto);
const [connSearch, setConnSearch] = createSignal<string>("");
const [connSortBy, _setConnSortBy] = createSignal<ConnSortBy>(initSort);
const [connPaused, setConnPaused] = createSignal<boolean>(false);

const WAVE_WINDOW_SEC = 60;

const initNow = Math.floor(Date.now() / 1000);
const [waveHistory, setWaveHistory] = createSignal<[number[], number[], number[]]>([
  Array.from({ length: WAVE_WINDOW_SEC }, (_, i) => initNow - (WAVE_WINDOW_SEC - 1) + i),
  Array(WAVE_WINDOW_SEC).fill(0),
  Array(WAVE_WINDOW_SEC).fill(0),
]);

// Distinguishes real backend wave data from initial `initNow` placeholder zeros.
let hasLiveWaveTick = false;

function buildFreshWaveWindow(
  ts: number,
  downRate: number,
  upRate: number
): [number[], number[], number[]] {
  const nextTs = Array.from({ length: WAVE_WINDOW_SEC }, (_, i) => ts - (WAVE_WINDOW_SEC - 1) + i);
  const nextDown = Array<number>(WAVE_WINDOW_SEC).fill(0);
  const nextUp = Array<number>(WAVE_WINDOW_SEC).fill(0);
  nextDown[WAVE_WINDOW_SEC - 1] = downRate;
  nextUp[WAVE_WINDOW_SEC - 1] = upRate;
  return [nextTs, nextDown, nextUp];
}

export function setConnTab(next: ConnTab) {
  _setConnTab(next);
  writeLS("pico.conn.tab", next);
}

export function setConnOnlyProxy(next: boolean) {
  _setConnOnlyProxy(next);
  writeLS("pico.conn.onlyProxy", next ? "1" : "0");
}

export function setConnProtocol(next: ProtocolFilter) {
  _setConnProtocol(next);
  writeLS("pico.conn.protocol", next);
}

export function setConnSortBy(next: ConnSortBy) {
  _setConnSortBy(next);
  writeLS("pico.conn.sortBy", next);
}

export function pushWaveTick(ts: number, downRate: number, upRate: number) {
  if (!Number.isFinite(ts) || ts <= 0) return;
  const hadLiveTick = hasLiveWaveTick;
  hasLiveWaveTick = true;

  setWaveHistory((prev) => {
    if (!hadLiveTick || prev[0].length === 0) {
      return buildFreshWaveWindow(ts, downRate, upRate);
    }

    const lastTs = prev[0][prev[0].length - 1];
    if (ts === lastTs) return prev;

    const gap = ts - lastTs;
    // Ignore minor out-of-order / NTP rollback ticks instead of wiping the 60s window
    if (gap < 0 && gap > -WAVE_WINDOW_SEC) {
      return prev;
    }

    if (gap <= -WAVE_WINDOW_SEC || gap >= WAVE_WINDOW_SEC) {
      return buildFreshWaveWindow(ts, downRate, upRate);
    }

    if (gap === 1) {
      return [
        [...prev[0].slice(1), ts],
        [...prev[1].slice(1), downRate],
        [...prev[2].slice(1), upRate],
      ];
    }

    // Fill missed seconds with 0 so X-axis stays a strict 60s window
    const padCount = gap - 1;
    const padTs = Array.from({ length: padCount }, (_, i) => lastTs + 1 + i);
    const padZeros = Array<number>(padCount).fill(0);
    return [
      [...prev[0].slice(gap), ...padTs, ts],
      [...prev[1].slice(gap), ...padZeros, downRate],
      [...prev[2].slice(gap), ...padZeros, upRate],
    ];
  });
}

export function hydrateWaveHistory(history: [number[], number[], number[]]) {
  if (!history?.[0]?.length) return;
  const hadLiveTick = hasLiveWaveTick;
  hasLiveWaveTick = true;

  setWaveHistory((prev) => {
    const histLast = history[0][history[0].length - 1];
    const prevLast = prev[0][prev[0].length - 1];
    // Preserve any newer real live ticks that arrived on the channel before invoke() resolved
    if (hadLiveTick && prevLast > histLast && prevLast - histLast < WAVE_WINDOW_SEC) {
      const nextTs = [...history[0]];
      const nextDown = [...history[1]];
      const nextUp = [...history[2]];
      for (let i = 0; i < prev[0].length; i++) {
        const ts = prev[0][i];
        if (ts > histLast) {
          nextTs.push(ts);
          nextDown.push(prev[1][i]);
          nextUp.push(prev[2][i]);
        }
      }
      const start = Math.max(0, nextTs.length - WAVE_WINDOW_SEC);
      return [nextTs.slice(start), nextDown.slice(start), nextUp.slice(start)];
    }
    return history;
  });
}

export {
  connOnlyProxy,
  connPaused,
  connProtocol,
  connSearch,
  connSortBy,
  connTab,
  setConnPaused,
  setConnSearch,
  setWaveHistory,
  waveHistory,
};
