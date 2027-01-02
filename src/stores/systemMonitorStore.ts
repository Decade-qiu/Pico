import { batch, createEffect, createMemo, createRoot, createSignal, onCleanup } from "solid-js";
import { subscribeSystemMonitor } from "../ipc/channels";
import { setProcessMonitor, setProcessQuery } from "../ipc/commands";
import type { MonitorFrame, NetworkPoint, ProcessControl, ProcessQuery, SystemSamples } from "../ipc/types";
import {
  appendPoint,
  createExclusiveTimeout,
  networkSeries,
  PROCESS_GRACE_MS,
  type Point,
} from "../utils/systemMonitor";
import { activePage, committedPage, windowVisible } from "./appStore";
import { networkInterface as key, setNetworkInterface as setKey } from "./windowSession";
import { privacyMode } from "./privacyStore";

// Only a visible, unfocused panel gets process grace. A reconnect replaces all trends.
export const systemMonitor = createRoot((dispose) => {
  import.meta.hot?.dispose(() => {
    grace.clear();
    dispose();
  });
  const [snapshot, setSamples] = createSignal<SystemSamples>();
  const samples = (): SystemSamples => snapshot() ?? {};
  const [platform, setPlatform] = createSignal("");
  const [failure, setFailure] = createSignal("");
  const [retry, setRetry] = createSignal(0);
  const [cpu, setCpu] = createSignal<Point[]>([]);
  const [memory, setMemory] = createSignal<Point[]>([]);
  const [interfaces, setInterfaces] = createSignal<NetworkPoint[]>([]);
  // Only the expanded network chart subscribes to this projection.
  // History includes tray samples up to five seconds apart.
  const trayGapMs = 5800;
  const network = () => networkSeries(interfaces(), key(), trayGapMs);
  const [subscription, setSubscription] = createSignal<number>();
  const [processesActive, setProcessesActive] = createSignal(false);
  const [processesWanted, setProcessesWanted] = createSignal(false);
  const [graceActive, setGraceActive] = createSignal(false);
  let revision = 0;
  let queryRevision = 0;
  let lastQuery: Omit<ProcessQuery, "revision"> | undefined;
  let graceDeadline = 0;
  const grace = createExclusiveTimeout();
  const visible = () => activePage() === "system" && committedPage() === "system" && windowVisible();
  const subscribed = createMemo(visible);

  function clearGrace() {
    grace.clear();
    graceDeadline = 0;
    setGraceActive(false);
  }

  function clearProcesses() {
    setProcessesWanted(false);
    setProcessesActive(false);
    lastQuery = undefined;
    setSamples((prev) => (prev?.processes ? { ...prev, processes: undefined } : prev));
  }

  function updateProcessQuery(next: Omit<ProcessQuery, "revision">, force = false) {
    if (
      !force &&
      lastQuery &&
      lastQuery.query === next.query &&
      lastQuery.sortBy === next.sortBy &&
      lastQuery.desc === next.desc &&
      lastQuery.offset === next.offset &&
      lastQuery.limit === next.limit
    ) {
      return;
    }
    lastQuery = { ...next };
    const id = subscription();
    if (id === undefined || !processesWanted()) return;
    const payload: ProcessQuery = { ...next, revision: ++queryRevision };
    void setProcessQuery(id, payload).catch(() => {});
  }

  function pauseNative() {
    const id = subscription();
    if (id === undefined) return;
    const control: ProcessControl = { revision: ++revision, active: false };
    void setProcessMonitor(id, control).catch(() => {
      if (subscription() !== id || control.revision !== revision) return;
      clearProcesses();
      setRetry((v) => v + 1);
    });
  }

  function expireGrace(force = false) {
    if (!processesWanted()) {
      clearGrace();
      return;
    }
    const focused = typeof document === "undefined" || document.hasFocus();
    if (!force && visible() && focused) {
      clearGrace();
      return;
    }
    pauseNative();
    clearProcesses();
    clearGrace();
  }

  function startGrace() {
    if (!processesWanted() || grace.pending()) return;
    graceDeadline = Date.now() + PROCESS_GRACE_MS;
    setGraceActive(true);
    grace.start(PROCESS_GRACE_MS, () => expireGrace(false));
  }

  function resumeIfWanted() {
    if (!processesWanted() || !visible()) return;
    if (graceDeadline && Date.now() >= graceDeadline) {
      expireGrace(true);
      return;
    }
    clearGrace();
    if (!processesActive()) setProcesses(true);
  }

  function handleClosed(id?: number, force = false) {
    if (!force && (id === undefined || subscription() !== id)) return;
    batch(() => {
      clearGrace();
      clearProcesses();
      if (visible()) setRetry((v) => v + 1);
    });
  }

  function setProcesses(active: boolean) {
    const id = subscription();
    if (active) {
      if (id === undefined || !visible() || processesActive()) return;
      const control: ProcessControl = { revision: ++revision, active: true };
      setProcessesWanted(true);
      setProcessesActive(true);
      clearGrace();
      void setProcessMonitor(id, control)
        .then(() => {
          if (subscription() === id && lastQuery) {
            updateProcessQuery(lastQuery, true);
          }
        })
        .catch((e) => {
        if (subscription() !== id || control.revision !== revision) return;
        // Focus can lag visibility when returning from the background. Keep the
        // opened list and retry on the next focus instead of collapsing it.
        if (String(e).includes("hidden") && processesWanted()) {
          setProcessesActive(false);
          return;
        }
        clearProcesses();
        setRetry((v) => v + 1);
      });
      return;
    }
    clearGrace();
    if (!processesActive() && !processesWanted()) return;
    clearProcesses();
    if (id === undefined) return;
    const control: ProcessControl = { revision: ++revision, active: false };
    void setProcessMonitor(id, control).catch(() => {
      if (subscription() !== id || control.revision !== revision) return;
      clearProcesses();
      setRetry((v) => v + 1);
    });
  }

  function receive({ samples: next, history, processControl }: MonitorFrame) {
    batch(() => {
      if (processControl.revision === revision && !processControl.active) {
        // A native pause during the grace window must not collapse the list.
        if (!(graceActive() && processesWanted() && Date.now() < graceDeadline)) {
          setProcessesActive(false);
          setProcessesWanted(false);
        } else {
          setProcessesActive(false);
        }
      }
      if (
        !processesWanted() ||
        processControl.revision !== revision ||
        (next.processes?.value && next.processes.value.private !== privacyMode())
      ) {
        delete next.processes;
      }
      setSamples((prev) => {
        if (processesWanted() && !next.processes && !history.full && prev?.processes) {
          next.processes = prev.processes;
        }
        return next;
      });
      if (key() && next.interfaces?.value && !next.interfaces.value.some((r) => r.key === key())) {
        setKey("");
      }
      setCpu((prev) => appendPoint(history.full ? [] : prev, history.cpu, trayGapMs));
      setMemory((prev) => appendPoint(history.full ? [] : prev, history.memory, trayGapMs));
      setInterfaces((prev) => {
        const first = history.network[0]?.[0];
        const reset = history.full || (first !== undefined && first < (prev.at(-1)?.[0] ?? 0));
        const rows = reset ? history.network : prev.concat(history.network);
        const end = rows.at(-1)?.[0] ?? 0;
        return rows.slice(-300).filter(([ts]) => end - ts < 300000);
      });
    });
  }

  createEffect(() => {
    if (visible() && document.hasFocus()) resumeIfWanted();
  });

  createEffect(() => {
    retry();
    const privacy = privacyMode();
    const alive = subscribed();
    clearGrace();
    clearProcesses();
    revision = 0;
    queryRevision = 0;
    if (!alive) return;
    let disposed = false;
    let timer: number | undefined;
    let channel: Awaited<ReturnType<typeof subscribeSystemMonitor>> | undefined;
    setFailure("");
    const connect = async (tries = 0) => {
      try {
        let closed = false;
        const result = await subscribeSystemMonitor(
          (next) => {
            if (!disposed && !closed && privacy === privacyMode() && subscribed()) receive(next);
          },
          () => {
            closed = true;
            if (!disposed && privacy === privacyMode()) {
              handleClosed(channel?.subId);
            }
          }
        );
        if (disposed) return result.close();
        if (closed) {
          result.close();
          handleClosed(undefined, true);
          return;
        }
        channel = result;
        setSubscription(result.subId);
        setPlatform(result.platform);
      } catch (e) {
        if (disposed) return;
        if (String(e).includes("hidden") && tries < 5)
          timer = window.setTimeout(() => void connect(tries + 1), 150);
        else setFailure(String(e).includes("browser") ? "browser" : "error");
      }
    };
    void connect();
    onCleanup(() => {
      disposed = true;
      setSubscription(undefined);
      window.clearTimeout(timer);
      channel?.close();
    });
  });

  if (typeof window !== "undefined") {
    const onFocus = () => resumeIfWanted();
    const onBlur = () => startGrace();
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    onCleanup(() => {
      grace.clear();
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
    });
  } else {
    onCleanup(() => grace.clear());
  }

  return {
    samples,
    processesActive,
    processesWanted,
    setProcesses,
    setProcessQuery: updateProcessQuery,
    connected: () => subscription() !== undefined,
    ready: () => Boolean(platform() && snapshot()),
    cpu,
    memory,
    network,
    key,
    visible,
    platform,
    failure,
    retry: () => setRetry((v) => v + 1),
    select: setKey,
  };
});
