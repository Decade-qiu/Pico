import { t } from "../../i18n";
import { createResource, createSignal, For, onMount, Show } from "solid-js";
import { getSystemCapabilities } from "../../ipc/commands";
import {
  defaultMonitor,
  type SystemCapabilities,
  type MonitorSettings,
  type Metric,
  type TemperatureSource,
} from "../../ipc/types";
import {
  appSettings,
  focusMonitorSettings,
  setFocusMonitorSettings,
  updateAppSettingsPatch,
} from "../../stores/appStore";
import { reorder } from "../../utils/systemMonitor";
import { SystemIcon } from "../common/Icons";
import { label } from "./common";
import "../../styles/system.css";

const sources: TemperatureSource[] = ["cpuMax", "gpuMax", "ssd", "battery"];
type Network = MonitorSettings["network"];
type Change = (cfg: MonitorSettings) => Partial<MonitorSettings>;

function MonitorSelect<T extends string>(props: {
  title: string;
  value: T;
  items: readonly T[];
  save: (value: T) => void;
  text?: (value: T) => string;
}) {
  return (
    <select
      aria-label={label(props.title)}
      value={props.value}
      onChange={(e) => {
        const next = e.currentTarget.value as T;
        e.currentTarget.value = props.value;
        props.save(next);
      }}
    >
      <For each={props.items}>
        {(key) => (
          <option value={key} selected={key === props.value}>
            {(props.text ?? label)(key)}
          </option>
        )}
      </For>
    </select>
  );
}

export default function MonitorPreferences() {
  let section!: HTMLElement;
  const [caps, { refetch }] = createResource<SystemCapabilities | null>((_, info) =>
    getSystemCapabilities(Boolean(info.refetching)).catch(() => null),
  );
  const [failed, setFailed] = createSignal(false);
  const [drag, setDrag] = createSignal<Metric>();
  const cfg = () => appSettings().monitor;
  const enabled = (id: Metric) => cfg().enabled.includes(id);
  const interfaces = () => caps()?.interfaces ?? [];
  const temps = () => sources.filter((source) => caps()?.sensors.includes(source));
  const missing = () =>
    cfg().network.source === "interface" && !interfaces().includes(cfg().network.interfaceKey ?? "");
  const graphics = () => caps()?.graphics;
  onMount(() => {
    if (focusMonitorSettings()) {
      setFocusMonitorSettings(false);
      requestAnimationFrame(() => section.scrollIntoView({ block: "start" }));
    }
  });

  function change(updater: Change) {
    setFailed(false);
    void updateAppSettingsPatch((prev) => {
      const monitor = { ...prev.monitor, ...updater(prev.monitor) };
      return {
        monitor,
        showTraySpeed: monitor.enabled.includes("network") && monitor.network.source === "mihomo",
      };
    }).catch(() => {
      setFailed(true);
    });
  }
  const net = (patch: Partial<Network>) => change((prev) => ({ network: { ...prev.network, ...patch } }));
  const move = (from: Metric, to?: Metric) => {
    if (to && to !== from) change((prev) => ({ order: reorder(prev.order, from, to) }));
  };
  const examples = () =>
    cfg()
      .order.filter(enabled)
      .flatMap((key): [string, string][] => {
        switch (key) {
          case "cpu":
            return [["20%", "CPU"]];
          case "memory":
            return [[cfg().memoryMode === "percent" ? "76%" : "9.9 GB", "MEM"]];
          case "temperature":
            return [["43°C", "SEN"]];
          case "disk":
            return [["68%", "DISK"]];
          case "network":
            return cfg().network.mode === "dual"
              ? [
                  ["8.0 MB/s", "DOWN"],
                  ["2.1 MB/s", "UP"],
                ]
              : [["8.0 MB/s", cfg().network.mode === "dominant" ? "UP" : "DOWN"]];
        }
      });
  return (
    <section ref={section} class="res-config space-y-2 tabular-nums">
      <div class="res-row px-1">
        <h2 class="text-section font-semibold">{label("settings")}</h2>
        <Show when={cfg().version === 1}>
          <div class="flex items-center gap-3">
            <button class="res-link" disabled={caps.loading} onClick={() => void refetch(true)}>
              {label("retry")}
            </button>
            <button class="res-link" onClick={() => change(defaultMonitor)}>
              {label("reset")}
            </button>
          </div>
        </Show>
      </div>
      <Show when={cfg().version === 1} fallback={<p>{label("future")}</p>}>
        <div class="macos-settings-group">
          <div class="macos-settings-row">
            <span class="text-body font-medium">{label("preview")}</span>
            <div class="res-preview">
              <Show when={graphics() && (cfg().showIcon || !cfg().enabled.length)}>
                <span class="res-preview-icon" aria-hidden="true" />
              </Show>
              <For each={examples()} fallback={<small>{label("noMetrics")}</small>}>
                {([value, caption]) => (
                  <span class="res-example">
                    <b>{value}</b>
                    <span>{caption}</span>
                  </span>
                )}
              </For>
            </div>
          </div>
          <Show when={graphics()}>
            <div class="macos-settings-row">
              <span class="text-body font-medium">{label("showIcon")}</span>
              <button
                role="switch"
                class="macos-switch"
                aria-label={label("showIcon")}
                aria-checked={!cfg().enabled.length || cfg().showIcon}
                disabled={!cfg().enabled.length}
                onClick={() => change((prev) => ({ showIcon: !prev.showIcon }))}
              >
                <span class="macos-switch-thumb" />
              </button>
            </div>
          </Show>
          <For each={cfg().order}>
            {(key, idx) => {
              const disabled = () => key === "temperature" && !temps().length && !enabled(key);
              return (
                <div
                  class="macos-settings-row res-pref"
                  draggable
                  onDragStart={(ev) => {
                    ev.dataTransfer?.setData("text/plain", key);
                    setDrag(key);
                  }}
                  onDragOver={(ev) => {
                    if (drag()) ev.preventDefault();
                  }}
                  onDragEnd={() => setDrag(undefined)}
                  onDrop={(ev) => {
                    ev.preventDefault();
                    if (drag()) move(drag()!, key);
                    setDrag(undefined);
                  }}
                >
                  <div class="res-row">
                    <span class="res-order-name text-body font-medium">
                      <SystemIcon kind="grip" />
                      {label(key)}
                    </span>
                    <div class="res-actions">
                      <Show when={key === "network"}>
                        <MonitorSelect
                          title="source"
                          value={cfg().network.source}
                          items={["mihomo", "physical", "interface"] as const}
                          save={(source) => net({ source })}
                        />
                        <MonitorSelect
                          title="network"
                          value={cfg().network.mode}
                          items={
                            graphics()
                              ? (["downloadFirst", "dominant", "dual"] as const)
                              : (["downloadFirst", "dominant"] as const)
                          }
                          save={(mode) => net({ mode })}
                        />
                      </Show>
                      <Show when={key === "memory"}>
                        <MonitorSelect
                          title="memory"
                          value={cfg().memoryMode}
                          items={["percent", "used"] as const}
                          save={(memoryMode) => change(() => ({ memoryMode }))}
                          text={(v) => label(v === "used" ? "usedGB" : v)}
                        />
                      </Show>
                      <Show when={key === "disk"}>
                        <small>{label("diskUsed")}</small>
                      </Show>
                      <Show when={key === "temperature"}>
                        <Show
                          when={temps().length}
                          fallback={<small>{caps.loading ? label("warming") : label("noSensor")}</small>}
                        >
                          <MonitorSelect
                            title="temperature"
                            value={cfg().temperatureSource}
                            items={[...new Set([cfg().temperatureSource, ...temps()])]}
                            save={(temperatureSource) => change(() => ({ temperatureSource }))}
                            text={(v) => label(v) + (temps().includes(v) ? "" : " —")}
                          />
                        </Show>
                      </Show>
                      <button
                        disabled={idx() === 0}
                        class="macos-icon-btn"
                        aria-label={label("moveUp") + " " + label(key)}
                        onClick={() => move(key, cfg().order[idx() - 1])}
                      >
                        <SystemIcon kind="up" />
                      </button>
                      <button
                        disabled={idx() === cfg().order.length - 1}
                        class="macos-icon-btn"
                        aria-label={label("moveDown") + " " + label(key)}
                        onClick={() => move(key, cfg().order[idx() + 1])}
                      >
                        <SystemIcon kind="down" />
                      </button>
                      <button
                        role="switch"
                        class="macos-switch"
                        aria-label={label(key)}
                        aria-checked={enabled(key)}
                        disabled={disabled()}
                        onClick={() =>
                          change((prev) => {
                            const turnOn = !prev.enabled.includes(key);
                            const patch: Partial<MonitorSettings> = {
                              enabled: turnOn
                                ? [...prev.enabled, key]
                                : prev.enabled.filter((v) => v !== key),
                            };
                            if (
                              key === "temperature" &&
                              turnOn &&
                              !temps().includes(prev.temperatureSource) &&
                              temps().length
                            ) {
                              patch.temperatureSource = temps()[0];
                            }
                            return patch;
                          })
                        }
                      >
                        <span class="macos-switch-thumb" />
                      </button>
                    </div>
                  </div>
                  <Show when={key === "network" && cfg().network.source === "interface"}>
                    <div class="res-row">
                      <small>{label(missing() ? "missing" : "interface")}</small>
                      <MonitorSelect
                        title="choose"
                        value={cfg().network.interfaceKey ?? ""}
                        items={[...new Set(["", ...interfaces(), cfg().network.interfaceKey ?? ""])]}
                        save={(v) => net({ interfaceKey: v || null })}
                        text={(v) => v || label("choose")}
                      />
                    </div>
                  </Show>
                </div>
              );
            }}
          </For>
          <div class="macos-settings-row res-other">
            <label class="text-body font-medium">
              {label("interval")}
              <MonitorSelect
                title="interval"
                value={String(cfg().intervalSec)}
                items={["1", "2", "3", "5"]}
                save={(v) => change(() => ({ intervalSec: +v as MonitorSettings["intervalSec"] }))}
                text={(v) => v + "s"}
              />
            </label>
            <label class="text-body font-medium">
              {label("leftClick")}
              <MonitorSelect
                title="leftClick"
                value={cfg().leftClick}
                items={
                  graphics() ? (["showMain", "system", "popover"] as const) : (["showMain", "system"] as const)
                }
                save={(leftClick) => change(() => ({ leftClick }))}
                text={(v) => (v === "system" ? t("nav.system") : label(v))}
              />
            </label>
          </div>
        </div>
        <Show when={caps()?.sensorState === "denied" || (!graphics() && !caps.loading)}>
          <div class="res-row px-1">
            <p class="res-muted">
              {caps()?.sensorState === "denied" ? label("denied") : ""}
              {!graphics() && !caps.loading ? (caps()?.sensorState === "denied" ? " · " : "") + label("fallback") : ""}
            </p>
          </div>
        </Show>
        <Show when={failed()}>
          <p role="alert" class="res-error">
            {label("failed")}
          </p>
        </Show>
      </Show>
    </section>
  );
}
