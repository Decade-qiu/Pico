import { batch, createEffect, createRoot, createSignal, onCleanup } from "solid-js";
import { subscribeSystemMonitor } from "../ipc/channels";
import { setProcessMonitor } from "../ipc/commands";
import type { MonitorFrame, NetworkPoint, ProcessControl, SystemSamples } from "../ipc/types";
import { appendPoint, networkSeries, type Point } from "../utils/systemMonitor";
import { activePage, windowVisible } from "./appStore";
import { privacyMode } from "./privacyStore";

// Keep the most recent frame while changing pages. The IPC subscription is
// still tied to visibility and the first frame on reconnect replaces all trends.
export const systemMonitor = createRoot((dispose) => {
  import.meta.hot?.dispose(dispose);
  const [snapshot, setSamples] = createSignal<SystemSamples>();
  const samples = (): SystemSamples => snapshot() ?? {};
  const [platform, setPlatform] = createSignal("");
  const [failure, setFailure] = createSignal("");
  const [retry, setRetry] = createSignal(0);
  const [cpu, setCpu] = createSignal<Point[]>([]);
  const [memory, setMemory] = createSignal<Point[]>([]);
  const [interfaces, setInterfaces] = createSignal<NetworkPoint[]>([]);
  const [key, setKey] = createSignal("");
  // Only the expanded network chart subscribes to this projection.
  const network = () => networkSeries(interfaces(), key());
  const [subscription, setSubscription] = createSignal<number>();
  const [processesActive, setProcessesActive] = createSignal(false);
  let revision = 0;
  const visible = () => activePage() === "system" && windowVisible();

  function clearProcesses() {
    setProcessesActive(false);
    setSamples((prev) => (prev?.processes ? { ...prev, processes: undefined } : prev));
  }

  function setProcesses(active: boolean) {
    const id = subscription();
    if (id === undefined || !visible() || active === processesActive()) return;
    const control: ProcessControl = { revision: ++revision, active };
    if (active) setProcessesActive(true);
    else clearProcesses();
    void setProcessMonitor(id, control).catch(() => {
      if (subscription() !== id || control.revision !== revision) return;
      // A failed Pause must still release the native sampler. A new subscription
      // always starts collapsed and invalidates the old subscription ID.
      clearProcesses();
      setRetry((v) => v + 1);
    });
  }

  function receive({ samples: next, history, processControl }: MonitorFrame) {
    batch(() => {
      if (processControl.revision === revision && !processControl.active) setProcessesActive(false);
      if (
        !processesActive() ||
        processControl.revision !== revision ||
        (next.processes?.value && next.processes.value.private !== privacyMode())
      ) {
        delete next.processes;
      }
      setSamples((prev) => {
        if (processesActive() && !next.processes && !history.full && prev?.processes) {
          next.processes = prev.processes;
        }
        return next;
      });
      if (key() && next.interfaces?.value && !next.interfaces.value.some((r) => r.key === key())) {
        setKey("");
      }
      setCpu((prev) => appendPoint(history.full ? [] : prev, history.cpu));
      setMemory((prev) => appendPoint(history.full ? [] : prev, history.memory));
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
    retry();
    const privacy = privacyMode();
    clearProcesses();
    revision = 0;
    if (!visible()) return;
    let disposed = false;
    let timer: number | undefined;
    let channel: Awaited<ReturnType<typeof subscribeSystemMonitor>> | undefined;
    setFailure("");
    const connect = async (tries = 0) => {
      try {
        const result = await subscribeSystemMonitor((next) => {
          if (!disposed && privacy === privacyMode() && visible()) receive(next);
        });
        if (disposed) return result.close();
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
      clearProcesses();
      window.clearTimeout(timer);
      channel?.close();
    });
  });
  return {
    samples,
    processesActive,
    setProcesses,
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
