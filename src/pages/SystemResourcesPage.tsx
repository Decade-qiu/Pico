import { createEffect, createMemo, createSignal, For, Index, onCleanup, Show } from "solid-js";
import { UnifiedToolbar } from "../components/layout/UnifiedToolbar";
import { SettingsIcon, SystemIcon } from "../components/common/Icons";
import { label, pct, reason, SectionTitle, SortHeader } from "../components/system/common";
import { ProcessTable } from "../components/system/ProcessTable";
import { timeLabel, Trend } from "../components/system/Trend";
import { t } from "../i18n";
import type { Reading } from "../ipc/types";
import { openSettings, setFocusMonitorSettings, setSystemTarget, systemTarget } from "../stores/appStore";
import { systemMonitor as m } from "../stores/systemMonitorStore";
import { formatBytes, formatRate } from "../utils/format";
import {
  interfaceRates,
  memoryPercent,
  nextSort,
  sortInterfaces,
  type InterfaceColumn,
  type Sort,
} from "../utils/systemMonitor";
import "../styles/system.css";

const bytes = (n?: number | null) => (n == null ? "—" : formatBytes(n));
const rate = (n?: number | null) => (n == null ? "—" : formatRate(n));
const tone = (s?: string) =>
  !s
    ? "var(--label-secondary)"
    : ["normal", "nominal"].includes(s)
      ? "var(--status-ok)"
      : ["critical", "serious"].includes(s)
        ? "var(--status-danger)"
        : "var(--status-warn)";

function Fields(props: { values: [string, string | undefined][] }) {
  return (
    <dl class="res-fields">
      <Index each={props.values.filter((row) => row[1] != null)}>
        {(row) => (
          <div>
            <dt>{label(row()[0])}</dt>
            <dd>{row()[1]}</dd>
          </div>
        )}
      </Index>
    </dl>
  );
}

function locate(id: string) {
  const target = document.getElementById("res-" + id);
  target?.scrollIntoView({ behavior: "smooth", block: "nearest" });
  target?.focus({ preventScroll: true });
}

// Both disclosures sit at the end of the page. Bring newly mounted rows into
// view without stealing keyboard focus or moving an already visible section.
function reveal(id: string) {
  const frame = requestAnimationFrame(() =>
    document.getElementById(id)?.scrollIntoView({ block: "nearest", behavior: "smooth" }),
  );
  onCleanup(() => cancelAnimationFrame(frame));
}

function Summary(props: { id: string; title: string; main: string; sub: string; color?: string }) {
  return (
    <button class="res-summary" onClick={() => locate(props.id)}>
      <div>
        <SystemIcon kind={props.id} />
        {props.title}
      </div>
      <strong style={{ color: props.color }}>{props.main}</strong>
      <small title={props.sub}>{props.sub}</small>
    </button>
  );
}

export default function SystemResourcesPage() {
  const s = m.samples;
  const [seconds, setSeconds] = createSignal(60);
  const [networkOpen, setNetworkOpen] = createSignal(false);
  const [order, setOrder] = createSignal<Sort<InterfaceColumn>>({ key: "down", desc: true });
  const headings = { key: "interfaces", down: "download", up: "upload", rx: "rx", tx: "tx" };
  const cpu = () => s().cpu?.value;
  const mem = () => s().memory?.value;
  const cards = () => s().interfaces?.value ?? [];
  const sorted = createMemo(() => (networkOpen() ? sortInterfaces(cards(), order()) : []));
  const networkTrend = createMemo(() => (networkOpen() ? m.network() : []));
  createEffect(() => {
    if (!m.visible()) setNetworkOpen(false);
  });
  createEffect(() => {
    if (networkOpen()) reveal("res-network");
  });
  createEffect(() => {
    if (m.processesWanted()) reveal("res-processes");
  });
  const rates = createMemo(() => interfaceRates(cards(), m.key()));
  const thermal = () => s().thermal?.value;
  const source = () => m.key() || label("physical");
  const sensorName = (key: string) => label(key === "battery" ? "batteryTemp" : key);
  const probes = () => [s().sensors, s().ssd, s().batteryTemp];
  const sensors = createMemo(() => {
    const rows: { key: string; value: number; ts: number }[] = [];
    for (const item of probes()) {
      if (item?.value)
        for (const [key, value] of Object.entries(item.value))
          rows.push({ key, value, ts: item.sampledAtMs });
    }
    return rows;
  });
  const sensorSummary = () => {
    const temp = sensors().find((r) => !r.key.startsWith("fan"));
    return temp
      ? sensorName(temp.key) + " " + temp.value.toFixed(1) + " °C"
      : reason(s().thermal) || "ProcessInfo";
  };
  const noProbes = () => probes().every((r) => r?.state === "unsupported");
  const probeStatus = () => probes().find((r) => r && r.state !== "unsupported");
  const networkNote = () => {
    if (s().interfaces?.state !== "ok") return reason(s().interfaces);
    if (rates().missing) return label(m.key() ? "missing" : "noPhysical");
    return rates().up == null ? label("warming") : "↑ " + rate(rates().up);
  };
  createEffect(() => {
    const target = systemTarget();
    if (!target || !m.visible() || !m.ready()) return;
    const id = requestAnimationFrame(() => {
      locate(target);
      setSystemTarget(undefined);
    });
    onCleanup(() => cancelAnimationFrame(id));
  });
  const unavailable = (r?: Reading<unknown>) => <p class="res-muted">— {reason(r)}</p>;
  const speed = (down?: number | null, up?: number | null) => (
    <div class="res-speed">
      <span>↓ {rate(down)}</span>
      <span>↑ {rate(up)}</span>
    </div>
  );

  return (
    <>
      <UnifiedToolbar
        title={t("nav.system")}
        right={
          <>
            <span class="res-range-label">{label("trendRange")}</span>
            <div
              class="macos-segmented"
              role="group"
              aria-label={label("trendRange")}
              title={label("trendHint")}
            >
              <For each={[60, 300]}>
                {(n) => (
                  <button
                    class="macos-segmented-btn"
                    data-active={seconds() === n}
                    aria-pressed={seconds() === n}
                    onClick={() => setSeconds(n)}
                  >
                    {t(n === 60 ? "time.1m" : "time.5m")}
                  </button>
                )}
              </For>
            </div>
            <button
              class="res-settings-link"
              onClick={() => {
                setFocusMonitorSettings(true);
                openSettings("general");
              }}
            >
              <SettingsIcon />
              {label("menu")}
            </button>
          </>
        }
      />
      <div class="res-scroll tabular-nums">
        <Show when={m.failure()}>
          <div class="res-error">
            {label(m.failure())}
            <Show when={m.failure() === "error"}>
              <button class="res-link ml-2" onClick={m.retry}>
                {label("reconnect")}
              </button>
            </Show>
          </div>
        </Show>
        <Show
          when={m.ready()}
          fallback={
            <Show when={!m.failure()}>
              <p class="res-muted">{label("warming")}</p>
            </Show>
          }
        >
          <div class="res-grid">
            <div class="res-summaries">
              <Summary
                id="cpu"
                title="CPU"
                main={pct(cpu()?.busyPct)}
                sub={
                  cpu()?.userPct != null
                    ? label("user") +
                      " " +
                      pct(cpu()?.userPct) +
                      " · " +
                      label("system") +
                      " " +
                      pct(cpu()?.systemPct)
                    : reason(s().cpu) || label("cores")
                }
              />
              <Summary
                id="memory"
                title={label("memory")}
                main={pct(memoryPercent(s().memory))}
                sub={mem() ? bytes(mem()?.usedBytes) + " / " + bytes(mem()?.totalBytes) : reason(s().memory)}
              />
              <Summary id="network" title={source()} main={"↓ " + rate(rates().down)} sub={networkNote()} />
              <Show when={s().thermal?.state !== "unsupported"}>
                <Summary
                  id="temperature"
                  title={label("thermal")}
                  main={thermal() ? label(thermal()!) : "—"}
                  sub={sensorSummary()}
                  color={tone(thermal())}
                />
              </Show>
            </div>
            <section class="res-card" id="res-cpu" tabindex="-1">
              <SectionTitle name="cpu">
                <Show when={cpu()?.userPct != null}>
                  <div class="res-cpu-split">
                    <span>
                      {label("user")} <b>{pct(cpu()?.userPct)}</b>
                    </span>
                    <span>
                      {label("system")} <b>{pct(cpu()?.systemPct)}</b>
                    </span>
                    <span>
                      {label("idle")} <b>{pct(cpu()?.idlePct)}</b>
                    </span>
                  </div>
                </Show>
              </SectionTitle>
              <Trend kind="cpu" data={m.cpu()} seconds={seconds()} />
              <Show when={!cpu()}>{unavailable(s().cpu)}</Show>
              <div class="res-row res-subhead">
                <b>{label("cores")}</b>
                <small>
                  {cpu()
                    ?.groups?.map((g) => g.count + " " + label(g.kind))
                    .join(" · ")}
                </small>
              </div>
              <div class="res-cores">
                <Index each={cpu()?.cores ?? []}>
                  {(item) => (
                    <div>
                      <span>
                        {item().kind || label("core")} {item().id + 1}
                      </span>
                      <div class="res-track">
                        <i
                          style={{
                            width: (item().pct ?? 0) + "%",
                            background: item().kind === "E" ? "var(--status-ok)" : "var(--accent)",
                          }}
                        />
                      </div>
                      <b>{item().pct == null ? "—" : Math.round(item().pct!) + "%"}</b>
                    </div>
                  )}
                </Index>
              </div>
            </section>
            <section class="res-card" id="res-memory" tabindex="-1">
              <SectionTitle name="memory">
                <b>
                  {bytes(mem()?.usedBytes)} / {bytes(mem()?.totalBytes)}
                </b>
              </SectionTitle>
              <Trend kind="memory" data={m.memory()} seconds={seconds()} />
              <Show when={mem()} fallback={unavailable(s().memory)}>
                <Fields
                  values={[
                    ["used", bytes(mem()?.usedBytes)],
                    ["app", mem()?.appEstimateBytes == null ? undefined : bytes(mem()?.appEstimateBytes)],
                    ["wired", mem()?.wiredBytes == null ? undefined : bytes(mem()?.wiredBytes)],
                    [
                      "compressed",
                      mem()?.compressedBytes == null ? undefined : bytes(mem()?.compressedBytes),
                    ],
                    [
                      "cache",
                      mem()?.cacheEstimateBytes == null ? undefined : bytes(mem()?.cacheEstimateBytes),
                    ],
                    ["Swap", s().swap?.value == null ? "— " + reason(s().swap) : bytes(s().swap?.value)],
                  ]}
                />
              </Show>
              <Show when={s().pressure?.state !== "unsupported"}>
                <div class="res-row res-subhead">
                  {label("pressure")}
                  <b style={{ color: tone(s().pressure?.value) }}>
                    {s().pressure?.value ? label(s().pressure!.value!) : reason(s().pressure)}
                  </b>
                </div>
              </Show>
            </section>
            <div class="res-wide res-hardware">
              <Show when={s().thermal?.state !== "unsupported" || !noProbes()}>
                <section class="res-card" id="res-temperature" tabindex="-1">
                  <SectionTitle name="temperature">
                    <Show when={s().thermal?.state !== "unsupported"}>
                      <b style={{ color: tone(thermal()) }}>
                        {label("thermal")} · {thermal() ? label(thermal()!) : reason(s().thermal)}
                      </b>
                    </Show>
                  </SectionTitle>
                  <Show when={!noProbes()}>
                    <Index each={sensors()} fallback={unavailable(probeStatus())}>
                      {(item) => {
                        const fan = () => item().key.startsWith("fan");
                        return (
                          <div class="res-row res-reading">
                            <span>
                              {fan() ? label("fan") + " " + item().key.slice(3) : sensorName(item().key)}
                            </span>
                            <small>
                              {m.platform() === "linux"
                                ? item().key === "battery"
                                  ? "power_supply"
                                  : "hwmon"
                                : item().key === "battery"
                                  ? "IOKit"
                                  : "SMC"}{" "}
                              · {timeLabel(item().ts)}
                            </small>
                            <b>
                              {item().value.toFixed(fan() ? 0 : 1)} {fan() ? "RPM" : "°C"}
                            </b>
                          </div>
                        );
                      }}
                    </Index>
                  </Show>
                </section>
              </Show>
              <div class="res-devices">
                <section class="res-card" id="res-disk" tabindex="-1">
                  <SectionTitle name="disk">
                    <b>
                      {label("used")} {pct(s().volume?.value?.usedPct)}
                    </b>
                  </SectionTitle>
                  <Show when={s().volume?.value} fallback={unavailable(s().volume)}>
                    {(v) => (
                      <>
                        <div class="res-row">
                          {label("volume")}
                          <small>{timeLabel(s().volume?.sampledAtMs)}</small>
                        </div>
                        <div class="res-track res-volume">
                          <i style={{ width: v().usedPct + "%" }} />
                        </div>
                        <Fields
                          values={[
                            ["used", bytes(v().used)],
                            ["available", bytes(v().available)],
                            ["total", bytes(v().total)],
                          ]}
                        />
                      </>
                    )}
                  </Show>
                  <Show
                    when={
                      s().io?.state === "error" || s().io?.state === "denied" || s().io?.state === "stale"
                    }
                  >
                    {unavailable(s().io)}
                  </Show>
                  <Index each={s().io?.value ?? []}>
                    {(d, i) => (
                      <div class="res-row res-reading">
                        {m.platform() === "windows" ? label("volume") : label("device") + " " + (i + 1)}
                        <span>
                          {label("read")} {rate(d().down)}
                        </span>
                        <span>
                          {label("write")} {rate(d().up)}
                        </span>
                      </div>
                    )}
                  </Index>
                </section>
                <Show when={s().battery?.state !== "unsupported"}>
                  <section class="res-card" id="res-battery">
                    <SectionTitle name="battery">
                      <Show when={s().battery?.value}>
                        {(b) => (
                          <div class="res-row">
                            <small>{timeLabel(s().battery?.sampledAtMs)}</small>
                            <b>
                              {label(b().status)} · {pct(b().percent)}
                            </b>
                          </div>
                        )}
                      </Show>
                    </SectionTitle>
                    <Show when={s().battery?.value} fallback={unavailable(s().battery)}>
                      {(b) => (
                        <Fields
                          values={[
                            ["health", b().healthPct == null ? b().health : pct(b().healthPct)],
                            ["cycles", b().cycles?.toString()],
                            [
                              (b().watts ?? 0) > 0 ? "in" : "out",
                              b().watts == null ? undefined : Math.abs(b().watts!).toFixed(1) + " W",
                            ],
                          ]}
                        />
                      )}
                    </Show>
                  </section>
                </Show>
              </div>
            </div>
            <ProcessTable
              sample={s().processes}
              platform={m.platform()}
              active={m.processesWanted()}
              connected={m.connected()}
              onToggle={m.setProcesses}
              onQueryChange={m.setProcessQuery}
            />
            <section class="res-card res-wide" id="res-network" tabindex="-1">
              <div class="res-row res-heading">
                <h2>
                  <button
                    class="res-disclosure"
                    aria-expanded={networkOpen()}
                    title={label(networkOpen() ? "collapseNetwork" : "expandNetwork")}
                    onClick={() => setNetworkOpen((open) => !open)}
                  >
                    <SystemIcon kind="network" />
                    {label("network")}
                    <SystemIcon kind={networkOpen() ? "up" : "down"} class="size-3" />
                  </button>
                </h2>
                <div class="res-actions">
                  {speed(rates().down, rates().up)}
                  <select
                    aria-label={label("choose")}
                    value={m.key()}
                    onChange={(e) => m.select(e.currentTarget.value)}
                  >
                    <option value="">{label("physical")}</option>
                    <For each={cards().map((r) => r.key)}>
                      {(key) => (
                        <option value={key} selected={m.key() === key}>
                          {key}
                        </option>
                      )}
                    </For>
                  </select>
                </div>
              </div>
              <Show when={networkOpen()}>
                <Show when={s().interfaces?.state !== "ok"}>{unavailable(s().interfaces)}</Show>
                <Show when={rates().missing && s().interfaces?.state === "ok"}>
                  <p class="res-muted">{label(m.key() ? "missing" : "noPhysical")}</p>
                </Show>
                <Show when={rates().partial}>
                  <p class="res-muted">{label("partial")}</p>
                </Show>
                <Trend kind="network" data={networkTrend()} seconds={seconds()} />
                <div class="res-table-wrap">
                  <table>
                    <thead>
                      <tr>
                        <For each={Object.keys(headings) as InterfaceColumn[]}>
                          {(key) => (
                            <SortHeader
                              name={headings[key]}
                              active={order().key === key}
                              desc={order().desc}
                              sort={() => setOrder((prev) => nextSort(prev, key))}
                            />
                          )}
                        </For>
                      </tr>
                    </thead>
                    <tbody>
                      <Index each={sorted()}>
                        {(row) => (
                          <tr data-selected={m.key() ? row().key === m.key() : row().physical}>
                            <td>
                              <button onClick={() => m.select(row().key)}>{row().key}</button>{" "}
                              <small>
                                {label(row().kind)} · {label(row().status)}
                              </small>
                            </td>
                            <td>{rate(row().down)}</td>
                            <td>{rate(row().up)}</td>
                            <td>{bytes(Number(row().rx))}</td>
                            <td>{bytes(Number(row().tx))}</td>
                          </tr>
                        )}
                      </Index>
                    </tbody>
                  </table>
                </div>
                <small>{label("counterNote")}</small>
              </Show>
            </section>
          </div>
        </Show>
      </div>
    </>
  );
}
