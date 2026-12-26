import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import type { DeltaRankItem, ProtocolFilter, TrafficScope } from "../../ipc/types";
import type { FilterChip } from "../../stores/filterStore";
import {
  maskAppName,
  maskChipDisplay,
  maskDomain,
  maskProxyGroup,
  maskProxyNode,
  maskRule,
  privacyMode,
} from "../../stores/privacyStore";
import { csvCell } from "../../utils/csv";
import { formatBytes } from "../../utils/format";
import { CheckIcon, CloseIcon, CopyIcon, ExportIcon, ShieldIcon } from "../common/Icons";

type ExportFormat = "markdown" | "csv" | "json";

export interface ExportPreviewPayload {
  rangeLabel: string;
  scope: TrafficScope;
  protocol: ProtocolFilter;
  chips: FilterChip[];
  proxyDown: number;
  proxyUp: number;
  directDown: number;
  directUp: number;
  totalConns: number;
  apps: DeltaRankItem[];
  domains: DeltaRankItem[];
  proxies: DeltaRankItem[];
  proxyMode: "exit" | "group";
  rules: DeltaRankItem[];
}

interface ExportPreviewModalProps {
  onClose: () => void;
  payload: ExportPreviewPayload;
}

export function ExportPreviewModal(props: ExportPreviewModalProps) {
  const [format, setFormat] = createSignal<ExportFormat>("markdown");
  const [anonymize, setAnonymize] = createSignal(privacyMode());
  const [copied, setCopied] = createSignal(false);

  createEffect(() => {
    setAnonymize(privacyMode());
    setCopied(false);
  });

  const maskedData = createMemo(() => {
    const mask = anonymize();
    const p = props.payload;
    const apps = p.apps.slice(0, 20).map((it) => ({
      name: maskAppName(it.name, it.key, mask),
      downBytes: it.downBytes,
      upBytes: it.upBytes,
      totalBytes: it.totalBytes,
      connCount: it.connCount,
      sharePct: Number((it.share * 100).toFixed(1)),
    }));
    const domains = p.domains.slice(0, 20).map((it) => ({
      name: maskDomain(it.name, mask),
      downBytes: it.downBytes,
      upBytes: it.upBytes,
      totalBytes: it.totalBytes,
      connCount: it.connCount,
      sharePct: Number((it.share * 100).toFixed(1)),
    }));
    const proxies = p.proxies.slice(0, 20).map((it) => ({
      name:
        p.proxyMode === "group"
          ? maskProxyGroup(it.name, mask)
          : maskProxyNode(it.name, mask),
      downBytes: it.downBytes,
      upBytes: it.upBytes,
      totalBytes: it.totalBytes,
      sharePct: Number((it.share * 100).toFixed(1)),
    }));
    const rules = p.rules.slice(0, 20).map((it) => ({
      name: maskRule(it.name, mask),
      downBytes: it.downBytes,
      upBytes: it.upBytes,
      totalBytes: it.totalBytes,
      sharePct: Number((it.share * 100).toFixed(1)),
    }));
    const filters = p.chips.map((c) => {
      const prefix = c.mode === "exclude" ? `${t("filter.excludePrefix")} ` : "";
      return `${prefix}${maskChipDisplay(c, mask)}`;
    });
    return {
      range: p.rangeLabel,
      scope: p.scope,
      protocol: p.protocol,
      anonymized: mask,
      filters,
      summary: {
        proxyDownBytes: p.proxyDown,
        proxyUpBytes: p.proxyUp,
        proxyTotalBytes: p.proxyDown + p.proxyUp,
        directDownBytes: p.directDown,
        directUpBytes: p.directUp,
        directTotalBytes: p.directDown + p.directUp,
        totalConns: p.totalConns,
      },
      apps,
      domains,
      proxies,
      rules,
    };
  });

  const previewText = createMemo(() => {
    const d = maskedData();
    if (format() === "json") {
      return JSON.stringify(d, null, 2);
    }
    if (format() === "csv") {
      const lines: string[] = [
        "dimension,name,total_bytes,down_bytes,up_bytes,share_pct",
      ];
      for (const a of d.apps) {
        lines.push(
          [
            "app",
            csvCell(a.name),
            a.totalBytes,
            a.downBytes,
            a.upBytes,
            a.sharePct,
          ].join(",")
        );
      }
      for (const dom of d.domains) {
        lines.push(
          [
            "domain",
            csvCell(dom.name),
            dom.totalBytes,
            dom.downBytes,
            dom.upBytes,
            dom.sharePct,
          ].join(",")
        );
      }
      for (const pr of d.proxies) {
        lines.push(
          [
            "proxy",
            csvCell(pr.name),
            pr.totalBytes,
            pr.downBytes,
            pr.upBytes,
            pr.sharePct,
          ].join(",")
        );
      }
      for (const r of d.rules) {
        lines.push(
          [
            "rule",
            csvCell(r.name),
            r.totalBytes,
            r.downBytes,
            r.upBytes,
            r.sharePct,
          ].join(",")
        );
      }
      return lines.join("\n");
    }

    // Markdown report
    const lines: string[] = [
      `# ${t("export.reportTitle")}${d.anonymized ? ` (${t("privacy.badge")})` : ""}`,
      "",
      `- ${t("export.fieldRange")}: ${d.range}`,
      `- ${t("export.fieldScope")}: ${d.scope}${d.protocol !== "all" ? ` · ${d.protocol.toUpperCase()}` : ""}`,
      ...(d.filters.length > 0
        ? [`- ${t("filter.activeFilters")}: ${d.filters.join(", ")}`]
        : []),
      `- ${t("overview.scopeTotal.proxy")}: ${formatBytes(d.summary.proxyTotalBytes)} (↓ ${formatBytes(d.summary.proxyDownBytes)} / ↑ ${formatBytes(d.summary.proxyUpBytes)})`,
      `- ${t("overview.scopeTotal.direct")}: ${formatBytes(d.summary.directTotalBytes)} (↓ ${formatBytes(d.summary.directDownBytes)} / ↑ ${formatBytes(d.summary.directUpBytes)})`,
      `- ${t("overview.kpi.totalConns")}: ${d.summary.totalConns.toLocaleString()}`,
      "",
      `## ${t("overview.dim.app")}`,
      ...d.apps.map(
        (a, i) =>
          `${i + 1}. **${a.name}** — ${formatBytes(a.totalBytes)} (${a.sharePct}%) · ↓ ${formatBytes(a.downBytes)} ↑ ${formatBytes(a.upBytes)}`
      ),
      "",
      `## ${t("overview.dim.domain")}`,
      ...d.domains.map(
        (dom, i) =>
          `${i + 1}. \`${dom.name}\` — ${formatBytes(dom.totalBytes)} (${dom.sharePct}%)`
      ),
      "",
      `## ${t("overview.dim.proxy")}`,
      ...d.proxies.map(
        (pr, i) =>
          `${i + 1}. **${pr.name}** — ${formatBytes(pr.totalBytes)} (${pr.sharePct}%)`
      ),
      "",
      `## ${t("overview.dim.rule")}`,
      ...d.rules.map(
        (rule, i) =>
          `${i + 1}. **${rule.name}** — ${formatBytes(rule.totalBytes)} (${rule.sharePct}%)`
      ),
    ];
    return lines.join("\n");
  });

  const handleCopy = async () => {
    try {
      await navigator.clipboard?.writeText(previewText());
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      // ignore clipboard errors
    }
  };

  const handleDownload = () => {
    const ext = format() === "json" ? "json" : format() === "csv" ? "csv" : "md";
    const mime =
      format() === "json"
        ? "application/json;charset=utf-8"
        : format() === "csv"
        ? "text/csv;charset=utf-8"
        : "text/markdown;charset=utf-8";
    const blob = new Blob([previewText()], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `pico-traffic-summary${anonymize() ? "-redacted" : ""}.${ext}`;
    a.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  return (
    <div
      class="fixed inset-0 z-50 flex items-center justify-center p-4"
      style={{ background: "rgba(0, 0, 0, 0.36)" }}
      onClick={props.onClose}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          props.onClose();
        }
      }}
    >
      <div
        onClick={(e) => e.stopPropagation()}
        class="w-full max-w-[640px] max-h-[82vh] rounded-2xl border flex flex-col overflow-hidden text-xs"
        style={{
          background: "var(--surface-popover)",
          "border-color": "var(--separator)",
          "box-shadow": "var(--shadow-popover)",
          "backdrop-filter": "blur(24px)",
          "-webkit-backdrop-filter": "blur(24px)",
        }}
      >
        {/* Header */}
        <div
          class="px-4 py-3 border-b flex flex-wrap items-center justify-between gap-2 shrink-0"
          style={{ "border-color": "var(--separator)" }}
        >
          <div class="flex items-center gap-2">
            <ExportIcon class="w-4 h-4 opacity-80" />
            <h3 class="text-[13.5px] font-semibold">{t("export.title")}</h3>
          </div>
          <div class="flex items-center gap-2">
            <div class="macos-segmented">
              <For
                each={[
                  { id: "markdown" as ExportFormat, label: "Markdown" },
                  { id: "csv" as ExportFormat, label: "CSV" },
                  { id: "json" as ExportFormat, label: "JSON" },
                ]}
              >
                {(opt) => (
                  <button
                    type="button"
                    data-active={format() === opt.id}
                    onClick={() => setFormat(opt.id)}
                    class="macos-segmented-btn !py-0.5 !px-2 !text-[11px]"
                  >
                    {opt.label}
                  </button>
                )}
              </For>
            </div>
            <button
              type="button"
              onClick={props.onClose}
              class="macos-icon-btn !w-6 !h-6"
            >
              <CloseIcon class="w-3 h-3" />
            </button>
          </div>
        </div>

        {/* Redaction Control Bar */}
        <div
          class="px-4 py-2 border-b flex items-center justify-between gap-3 shrink-0"
          style={{
            background: anonymize() ? "var(--accent-soft)" : "var(--surface-subtle)",
            "border-color": "var(--separator)",
          }}
        >
          <div class="flex items-center gap-2 min-w-0">
            <ShieldIcon
              class="w-3.5 h-3.5 shrink-0"
            />
            <span
              class="text-[11.5px] font-medium truncate"
              style={{
                color: anonymize() ? "var(--accent)" : "var(--label-secondary)",
              }}
            >
              {anonymize() ? t("export.privacyOnHint") : t("export.privacyOffHint")}
            </span>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={anonymize()}
            onClick={() => setAnonymize(!anonymize())}
            class="macos-switch"
          >
            <span class="macos-switch-thumb" />
          </button>
        </div>

        {/* Preview Body */}
        <div class="flex-1 overflow-y-auto p-4 min-h-[240px]">
          <pre
            class="w-full rounded-xl p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap break-all select-text tabular-nums"
            style={{
              background: "var(--surface-subtle)",
              color: "var(--label-primary)",
            }}
          >
            {previewText()}
          </pre>
        </div>

        {/* Footer */}
        <div
          class="px-4 py-3 border-t flex items-center justify-between gap-2 shrink-0"
          style={{ "border-color": "var(--separator)" }}
        >
          <span class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
            {t("export.topLimitHint" as I18nKey)}
          </span>
          <div class="flex items-center gap-2">
            <button
              type="button"
              onClick={() => void handleCopy()}
              class="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-medium cursor-pointer"
              style={{
                background: "var(--surface-control)",
                color: "var(--label-primary)",
              }}
            >
              <Show when={copied()} fallback={<CopyIcon class="w-3.5 h-3.5" />}>
                <CheckIcon class="w-3.5 h-3.5" />
              </Show>
              <span>{copied() ? t("export.copied") : t("export.copy")}</span>
            </button>
            <button
              type="button"
              onClick={handleDownload}
              class="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-medium text-white cursor-pointer"
              style={{ background: "var(--accent)" }}
            >
              <ExportIcon class="w-3.5 h-3.5" />
              <span>{t("export.download")}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
