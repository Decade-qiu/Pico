import { Channel, invoke } from "@tauri-apps/api/core";
import type { MonitorInit, MonitorFrame, ConnViewQuery, LiveConnItem, RealtimeWaveTick, WaveSubInit } from "./types";

const isTauri = () => typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function subscribeRealtimeWave(
  includeHistory: boolean,
  onTick: (tick: RealtimeWaveTick) => void,
  onInit?: (init: WaveSubInit) => void
): Promise<() => void> {
  if (!isTauri()) {
    return () => {};
  }
  const channel = new Channel<RealtimeWaveTick>();
  channel.onmessage = onTick;
  const res = await invoke<WaveSubInit>("subscribe_realtime_wave", { onEvent: channel, includeHistory });
  onInit?.(res);
  return () => {
    void invoke("unsubscribe_stream", { subId: res.subId });
  };
}

export async function subscribeConnectionsView(
  query: ConnViewQuery,
  onFrame: (items: LiveConnItem[]) => void
): Promise<() => void> {
  if (!isTauri()) {
    return () => {};
  }
  const channel = new Channel<LiveConnItem[]>();
  channel.onmessage = onFrame;
  const subId = await invoke<number>("subscribe_connections_view", {
    query,
    onEvent: channel,
  });
  return () => {
    void invoke("unsubscribe_stream", { subId });
  };
}

type MonitorChannelMessage = MonitorFrame | { epoch: number; closed: true };

export async function subscribeSystemMonitor(
  onFrame: (frame: MonitorFrame) => void,
  onClosed?: () => void
) {
  if (!isTauri()) throw new Error("browser");
  const channel = new Channel<MonitorChannelMessage>();
  let epoch: number | undefined;
  const pending: MonitorChannelMessage[] = [];
  let last = -1;
  channel.onmessage = (frame) => {
    if (epoch === undefined) {
      pending.push(frame);
      return;
    }
    if (frame.epoch !== epoch) return;
    if ("closed" in frame) {
      if (frame.closed) {
        epoch = -1;
        onClosed?.();
      }
      return;
    }
    if (frame.seq > last) {
      last = frame.seq;
      onFrame(frame);
    }
  };
  const init = await invoke<MonitorInit>("subscribe_system_monitor", { onEvent: channel });
  epoch = init.epoch;
  for (const frame of pending.splice(0)) channel.onmessage(frame);
  const subId = init.subId;
  return {
    subId,
    platform: init.capabilities.platform,
    close() {
      epoch = -1;
      void invoke("unsubscribe_stream", { subId }).catch(() => {});
    },
  };
}
