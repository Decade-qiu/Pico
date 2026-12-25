import { createSignal } from "solid-js";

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
const rawSort = readLS("pico.conn.sortBy");
const initSort: ConnSortBy =
  rawSort === "total" || rawSort === "time" || rawSort === "rate" ? rawSort : "rate";

const [connTab, _setConnTab] = createSignal<ConnTab>(initTab);
const [connOnlyProxy, _setConnOnlyProxy] = createSignal<boolean>(initOnlyProxy);
const [connSearch, setConnSearch] = createSignal<string>("");
const [connSortBy, _setConnSortBy] = createSignal<ConnSortBy>(initSort);
const [connPaused, setConnPaused] = createSignal<boolean>(false);

const initNow = Math.floor(Date.now() / 1000);
const [waveHistory, setWaveHistory] = createSignal<[number[], number[], number[]]>([
  Array.from({ length: 60 }, (_, i) => initNow - 59 + i),
  Array(60).fill(0),
  Array(60).fill(0),
]);

export function setConnTab(next: ConnTab) {
  _setConnTab(next);
  writeLS("pico.conn.tab", next);
}

export function setConnOnlyProxy(next: boolean) {
  _setConnOnlyProxy(next);
  writeLS("pico.conn.onlyProxy", next ? "1" : "0");
}

export function setConnSortBy(next: ConnSortBy) {
  _setConnSortBy(next);
  writeLS("pico.conn.sortBy", next);
}

export function pushWaveTick(ts: number, downRate: number, upRate: number) {
  setWaveHistory((prev) => {
    if (prev[0][prev[0].length - 1] === ts) return prev;
    const nextTs = [...prev[0].slice(1), ts];
    const nextDown = [...prev[1].slice(1), downRate];
    const nextUp = [...prev[2].slice(1), upRate];
    return [nextTs, nextDown, nextUp];
  });
}

export {
  connOnlyProxy,
  connPaused,
  connSearch,
  connSortBy,
  connTab,
  setConnPaused,
  setConnSearch,
  setWaveHistory,
  waveHistory,
};
