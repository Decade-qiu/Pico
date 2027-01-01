import { createEffect, createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { t, type I18nKey } from "../../i18n";
import { quickSearchEntities } from "../../ipc/commands";
import type { QuickSearchItemDto, RollingPreset } from "../../ipc/types";
import {
  activePage,
  closeCommandPalette,
  commandPaletteOpen,
  inspectInConnections,
  canControlCore,
  coreStatus,
  routingMode,
  setActivePage,
  setExportPreviewOpen,
  switchRoutingMode,
  sysproxyStatus,
  toggleSidebar,
  toggleSystemProxyFromBar,
} from "../../stores/appStore";
import {
  addExcludeChip,
  addIncludeChip,
  canCompare,
  clearAllChips,
  manualRefresh,
  protocolFilter,
  selectPreset,
  setProtocolFilter,
  toggleChip,
  toggleCompare,
  type FilterChip,
} from "../../stores/filterStore";
import {
  maskAppName,
  maskDomain,
  maskProcessName,
  maskProxyGroup,
  maskProxyNode,
  maskRule,
  privacyMode,
  togglePrivacyMode,
} from "../../stores/privacyStore";
import { proxiesSnapshot, setProxySearch } from "../../stores/proxiesStore";
import { openGlobalEditor } from "../../stores/profilesStore";
import {
  auditContext, auditProtocol, clearAuditFilters, refreshAudit,
  setAuditIntent, setAuditProtocol, setAuditSearch,
} from "../../stores/auditStore";
import { openEntityProfile } from "../../stores/profileStore";
import { AppIcon } from "./AppIcon";
import {
  ArrowRightIcon,
  BanIcon,
  CloseIcon,
  CommandIcon,
  FilterIcon,
  SearchIcon,
  ShieldIcon,
} from "./Icons";

interface PaletteEntry {
  key: string;
  section: "keyword" | "entity" | "action";
  title: string;
  subtitle?: string;
  badge?: string;
  shortcut?: string;
  entity?: QuickSearchItemDto;
  keyword?: string;
  run: () => void;
}

function entityDisplayTitle(item: QuickSearchItemDto): string {
  switch (item.kind) {
    case "app":
      return maskAppName(item.name, item.stableKey);
    case "process":
      return maskProcessName(item.name, item.stableKey);
    case "domain":
      return maskDomain(item.name);
    case "exitNode":
      return maskProxyNode(item.name);
    case "entryGroup":
      return maskProxyGroup(item.name);
    case "rule":
      return maskRule(item.name);
  }
}

function entityKindLabel(kind: QuickSearchItemDto["kind"]): string {
  const map: Record<QuickSearchItemDto["kind"], I18nKey> = {
    app: "overview.chip.app",
    process: "overview.chip.process",
    domain: "overview.chip.domain",
    exitNode: "overview.chip.exitNode",
    entryGroup: "overview.chip.entryGroup",
    rule: "overview.chip.rule",
  };
  return t(map[kind]);
}

function entityToFilterChip(item: QuickSearchItemDto): FilterChip {
  return {
    kind: item.kind,
    id: item.id ?? undefined,
    value: item.kind === "process" && item.id != null ? String(item.id) : item.stableKey,
    stableKey: item.stableKey,
    label: item.name,
  };
}

export function CommandPalette() {
  const [query, setQuery] = createSignal("");
  const [entities, setEntities] = createSignal<QuickSearchItemDto[]>([]);
  const [searching, setSearching] = createSignal(false);
  const [selectedIdx, setSelectedIdx] = createSignal(0);

  let inputRef: HTMLInputElement | undefined;
  let searchSeq = 0;

  createEffect(() => {
    if (!commandPaletteOpen()) return;
    setQuery("");
    setSelectedIdx(0);
    requestAnimationFrame(() => inputRef?.focus());
    const onWinKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closeCommandPalette();
      }
    };
    window.addEventListener("keydown", onWinKey, true);
    onCleanup(() => window.removeEventListener("keydown", onWinKey, true));
  });

  // On-demand debounced SQLite entity search (strictly <= 30 results, never preloads full DB)
  createEffect(() => {
    const seq = ++searchSeq;
    setEntities([]);
    if (!commandPaletteOpen()) {
      setSearching(false);
      return;
    }
    const q = query();
    setSearching(true);

    const timer = window.setTimeout(() => {
      void quickSearchEntities(q, null, 30)
        .then((rows) => {
          if (seq !== searchSeq) return;

          // Merge live proxy nodes/groups from currently loaded snapshot (if any) without exceeding 30 total
          const merged = [...rows];
          const snap = proxiesSnapshot();
          if (snap) {
            const seen = new Set(merged.map((r) => `${r.kind}\0${r.stableKey}`));
            const needle = q.trim().toLowerCase();
            for (const g of snap.groups) {
              if (merged.length >= 30) break;
              if (needle && !g.name.toLowerCase().includes(needle)) continue;
              const k = `entryGroup\0${g.name}`;
              if (!seen.has(k)) {
                seen.add(k);
                merged.push({
                  kind: "entryGroup",
                  stableKey: g.name,
                  name: g.name,
                  subLabel: g.nodeType,
                });
              }
            }
            for (const n of Object.values(snap.nodes)) {
              if (merged.length >= 30) break;
              if (n.all.length > 0) continue;
              if (needle && !n.name.toLowerCase().includes(needle)) continue;
              const k = `exitNode\0${n.name}`;
              if (!seen.has(k)) {
                seen.add(k);
                merged.push({
                  kind: "exitNode",
                  stableKey: n.name,
                  name: n.name,
                  subLabel: n.nodeType,
                });
              }
            }
          }

          setEntities(merged.slice(0, 30));
          setSearching(false);
        })
        .catch(() => {
          if (seq !== searchSeq) return;
          setEntities([]);
          setSearching(false);
        });
    }, 120);

    onCleanup(() => window.clearTimeout(timer));
  });

  const inAudit = () => activePage() === "audit";
  const currentProtocol = () => inAudit() ? auditProtocol() : protocolFilter();
  function changePreset(preset: RollingPreset) {
    if (inAudit()) setAuditIntent({ kind: "rolling", preset });
    else {
      setActivePage("overview");
      selectPreset(preset);
    }
  }
  function toggleProtocol(protocol: "tcp" | "udp") {
    const next = currentProtocol() === protocol ? "all" : protocol;
    if (inAudit()) setAuditProtocol(next);
    else {
      setActivePage("overview");
      setProtocolFilter(next);
    }
  }

  const actionItems = createMemo<PaletteEntry[]>(() => {
    const needle = query().trim().toLowerCase();
    const all: PaletteEntry[] = [
      {
        key: "act:overview",
        section: "action",
        title: t("cmd.action.goOverview"),
        shortcut: "⌘1",
        run: () => {
          setActivePage("overview");
          closeCommandPalette();
        },
      },
      {
        key: "act:audit",
        section: "action",
        title: t("cmd.action.goAudit"),
        shortcut: "⌘4",
        run: () => {
          setActivePage("audit");
          closeCommandPalette();
        },
      },
      {
        key: "act:system",
        section: "action",
        title: t("nav.system"),
        shortcut: "⌘5",
        run: () => {
          setActivePage("system");
          closeCommandPalette();
        },
      },
      {
        key: "act:logs",
        section: "action",
        title: t("nav.logs"),
        run: () => {
          setActivePage("logs");
          closeCommandPalette();
        },
      },
      {
        key: "act:connections",
        section: "action",
        title: t("cmd.action.goConnections"),
        shortcut: "⌘2",
        run: () => {
          setActivePage("connections");
          closeCommandPalette();
        },
      },
      {
        key: "act:proxies",
        section: "action",
        title: t("cmd.action.goProxies"),
        shortcut: "⌘3",
        run: () => {
          setActivePage("proxies");
          closeCommandPalette();
        },
      },
      {
        key: "act:profiles",
        section: "action",
        title: t("cmd.action.goProfiles"),
        run: () => {
          setActivePage("profiles");
          closeCommandPalette();
        },
      },
      {
        key: "act:global-rules",
        section: "action",
        title: t("cmd.action.globalRules"),
        run: () => {
          openGlobalEditor("rules");
          closeCommandPalette();
        },
      },
      {
        key: "act:global-merge",
        section: "action",
        title: t("cmd.action.globalMerge"),
        run: () => {
          openGlobalEditor("merge");
          closeCommandPalette();
        },
      },
      {
        key: "act:global-script",
        section: "action",
        title: t("cmd.action.globalScript"),
        run: () => {
          openGlobalEditor("script");
          closeCommandPalette();
        },
      },
      {
        key: "act:settings",
        section: "action",
        title: t("cmd.action.goSettings"),
        shortcut: "⌘,",
        run: () => {
          setActivePage("settings");
          closeCommandPalette();
        },
      },
      {
        key: "act:privacy",
        section: "action",
        title: privacyMode() ? t("cmd.action.privacyOff") : t("cmd.action.privacyOn"),
        badge: privacyMode() ? t("privacy.on") : t("privacy.off"),
        shortcut: "⇧⌘P",
        run: () => {
          togglePrivacyMode();
          closeCommandPalette();
        },
      },
      ...(coreStatus()?.source === "managed" &&
      sysproxyStatus()?.supported &&
      (sysproxyStatus()?.state === "active" || sysproxyStatus()?.canEnable)
        ? ([
            {
              key: "act:sysproxy-toggle",
              section: "action" as const,
              title:
                sysproxyStatus()?.state === "active"
                  ? t("cmd.action.sysproxyOff")
                  : t("cmd.action.sysproxyOn"),
              badge:
                sysproxyStatus()?.state === "active"
                  ? t("sysproxy.on")
                  : t("sysproxy.off"),
              run: () => {
                closeCommandPalette();
                void toggleSystemProxyFromBar();
              },
            },
          ] as PaletteEntry[])
        : []),
      ...(canControlCore()
        ? ([
            {
              key: "act:mode-rule",
              section: "action" as const,
              title: t("cmd.action.modeRule"),
              subtitle: t("mode.ruleDesc"),
              badge: routingMode() === "rule" ? t("mode.currentBadge") : undefined,
              run: () => {
                void switchRoutingMode("rule");
                closeCommandPalette();
              },
            },
            {
              key: "act:mode-direct",
              section: "action" as const,
              title: t("cmd.action.modeDirect"),
              subtitle: t("mode.directDesc"),
              badge: routingMode() === "direct" ? t("mode.currentBadge") : undefined,
              run: () => {
                void switchRoutingMode("direct");
                closeCommandPalette();
              },
            },
            {
              key: "act:mode-global",
              section: "action" as const,
              title: t("cmd.action.modeGlobal"),
              subtitle: t("mode.globalDesc"),
              badge: routingMode() === "global" ? t("mode.currentBadge") : undefined,
              run: () => {
                void switchRoutingMode("global");
                closeCommandPalette();
              },
            },
          ] as PaletteEntry[])
        : []),
      {
        key: "act:export-preview",
        section: "action",
        title: t("cmd.action.exportPreview"),
        run: () => {
          closeCommandPalette();
          setActivePage("overview");
          setExportPreviewOpen(true);
        },
      },
      {
        key: "act:1h",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.1h")}`,
        run: () => {
          changePreset("1h");
          closeCommandPalette();
        },
      },
      {
        key: "act:6h",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.6h")}`,
        run: () => {
          changePreset("6h");
          closeCommandPalette();
        },
      },
      {
        key: "act:12h",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.12h")}`,
        run: () => {
          changePreset("12h");
          closeCommandPalette();
        },
      },
      {
        key: "act:24h",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.24h")}`,
        run: () => {
          changePreset("24h");
          closeCommandPalette();
        },
      },
      {
        key: "act:7d",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.7d")}`,
        run: () => {
          changePreset("7d");
          closeCommandPalette();
        },
      },
      {
        key: "act:30d",
        section: "action",
        title: `${t("cmd.action.switchRange")} · ${t("time.30d")}`,
        run: () => {
          changePreset("30d");
          closeCommandPalette();
        },
      },
      {
        key: "act:proto-tcp",
        section: "action",
        title: t("cmd.action.filterTcp"),
        badge: currentProtocol() === "tcp" ? "✓" : undefined,
        run: () => {
          toggleProtocol("tcp");
          closeCommandPalette();
        },
      },
      {
        key: "act:proto-udp",
        section: "action",
        title: t("cmd.action.filterUdp"),
        badge: currentProtocol() === "udp" ? "✓" : undefined,
        run: () => {
          toggleProtocol("udp");
          closeCommandPalette();
        },
      },
      ...(canCompare()
        ? [
            {
              key: "act:compare",
              section: "action" as const,
              title: t("cmd.action.toggleCompare"),
              run: () => {
                setActivePage("overview");
                toggleCompare(true);
                closeCommandPalette();
              },
            },
          ]
        : []),
      {
        key: "act:clear-filters",
        section: "action",
        title: t("cmd.action.clearFilters"),
        run: () => {
          if (inAudit()) clearAuditFilters();
          else clearAllChips();
          closeCommandPalette();
        },
      },
      {
        key: "act:refresh",
        section: "action",
        title: t("filter.refresh"),
        run: () => {
          if (inAudit()) refreshAudit();
          else if (activePage() === "overview") manualRefresh();
          closeCommandPalette();
        },
      },
      {
        key: "act:sidebar",
        section: "action",
        title: t("cmd.action.toggleSidebar"),
        shortcut: "⌘\\",
        run: () => {
          toggleSidebar();
          closeCommandPalette();
        },
      },
    ];

    if (!needle) return all.slice(0, 7);
    return all.filter(
      (a) =>
        (a.key === "act:proxies" && /^(节点|node|nodes)$/.test(needle)) ||
        a.title.toLowerCase().includes(needle) ||
        (a.badge ?? "").toLowerCase().includes(needle)
    );
  });

  const entityItems = createMemo<PaletteEntry[]>(() =>
    entities().filter((item) => !inAudit() || (item.kind !== "process" && item.kind !== "rule")).map((item) => ({
      key: `ent:${item.kind}:${item.stableKey}`,
      section: "entity",
      title: entityDisplayTitle(item),
      subtitle:
        item.subLabel && item.kind === "app" && !privacyMode()
          ? item.subLabel
          : item.kind === "domain" && item.subLabel === "subdomain"
          ? t("cmd.subdomain")
          : item.kind === "rule" && item.subLabel
          ? item.subLabel
          : undefined,
      badge: entityKindLabel(item.kind),
      entity: item,
      run: () => {
        if (inAudit()) {
          setAuditSearch(item.name);
          closeCommandPalette();
          return;
        }
        const chip = entityToFilterChip(item);
        setActivePage("overview");
        toggleChip({ ...chip, mode: "include" });
        closeCommandPalette();
      },
    }))
  );

  const keywordItems = createMemo<PaletteEntry[]>(() => {
    const trimmed = query().trim();
    if (!trimmed) return [];
    const normalized = trimmed.toLowerCase();
    return [
      {
        key: `kw:${normalized}`,
        section: "keyword",
        title: (inAudit() ? t("cmd.keyword.auditTitle") : t("cmd.keyword.overviewTitle")).replace(
          "{q}",
          trimmed
        ),
        subtitle: inAudit() ? t("cmd.keyword.auditSubtitle") : t("cmd.keyword.overviewSubtitle"),
        badge: inAudit() ? t("nav.audit") : t("overview.chip.keyword"),
        keyword: trimmed,
        run: () => {
          if (inAudit()) {
            setAuditSearch(trimmed);
            closeCommandPalette();
            return;
          }
          setActivePage("overview");
          addIncludeChip({
            kind: "keyword",
            value: normalized,
            stableKey: normalized,
            label: trimmed,
          });
          closeCommandPalette();
        },
      },
    ];
  });

  const flatEntries = createMemo<PaletteEntry[]>(() => [
    ...keywordItems(),
    ...entityItems(),
    ...actionItems(),
  ]);

  createEffect(() => {
    const len = flatEntries().length;
    if (selectedIdx() >= len) {
      setSelectedIdx(Math.max(0, len - 1));
    }
  });

  const handleKeyDown = (e: KeyboardEvent) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closeCommandPalette();
      return;
    }
    const list = flatEntries();
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (list.length > 0) setSelectedIdx((i) => (i + 1) % list.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (list.length > 0) setSelectedIdx((i) => (i - 1 + list.length) % list.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = list[selectedIdx()];
      if (!target) return;
      if (searching() && target.section !== "keyword") return;
      target.run();
    }
  };

  return (
    <Show when={commandPaletteOpen()}>
      <div
        class="fixed inset-0 z-50 flex items-start justify-center pt-[11vh] px-4"
        style={{ background: "rgba(0, 0, 0, 0.34)" }}
        onClick={closeCommandPalette}
      >
        <div
          onClick={(e) => e.stopPropagation()}
          onKeyDown={handleKeyDown}
          class="w-full max-w-[560px] rounded-2xl border overflow-hidden flex flex-col"
          style={{
            background: "var(--surface-popover)",
            "border-color": "var(--popover-border)",
            "box-shadow": "var(--shadow-popover)",
            "backdrop-filter": "blur(26px)",
            "-webkit-backdrop-filter": "blur(26px)",
          }}
        >
          {/* Search Input Row */}
          <div
            class="px-3.5 py-2.5 border-b flex items-center gap-2.5"
            style={{ "border-color": "var(--separator)" }}
          >
            <SearchIcon class="w-4 h-4 shrink-0 opacity-60" />
            <input
              ref={inputRef}
              type="text"
              value={query()}
              onInput={(e) => {
                setQuery(e.currentTarget.value);
                setSelectedIdx(0);
              }}
              placeholder={t("cmd.placeholder")}
              class="flex-1 bg-transparent text-body focus:outline-none"
              style={{ color: "var(--label-primary)" }}
            />
            <Show when={privacyMode()}>
              <span
                class="inline-flex items-center gap-1 px-1.5 py-0.5 rounded text-micro font-medium shrink-0"
                style={{ background: "var(--accent-soft)", color: "var(--accent)" }}
              >
                <ShieldIcon class="w-3 h-3" />
                <span>{t("privacy.badge")}</span>
              </span>
            </Show>
            <Show when={query().length > 0}>
              <button
                type="button"
                onClick={() => {
                  setQuery("");
                  setSelectedIdx(0);
                  inputRef?.focus();
                }}
                class="macos-icon-btn !w-6 !h-6"
              >
                <CloseIcon class="w-3 h-3" />
              </button>
            </Show>
            <kbd
              class="px-1.5 py-0.5 rounded text-micro font-mono shrink-0"
              style={{
                background: "var(--surface-control)",
                color: "var(--label-tertiary)",
              }}
            >
              ESC
            </kbd>
          </div>

          {/* Results List */}
          <div class="max-h-[380px] overflow-y-auto p-1.5 space-y-0.5 text-control">
            <Show
              when={flatEntries().length > 0}
              fallback={
                <div
                  class="py-10 text-center text-control"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {searching() ? t("cmd.searching") : t("cmd.empty")}
                </div>
              }
            >
              <For each={flatEntries()}>
                {(entry, idx) => {
                  const isSelected = () => selectedIdx() === idx();
                  const showSectionHeader = () => {
                    const i = idx();
                    if (i === 0) return true;
                    return flatEntries()[i - 1]?.section !== entry.section;
                  };
                  const sectionTitle = () =>
                    entry.section === "keyword"
                      ? t("cmd.section.keyword")
                      : entry.section === "entity"
                      ? `${t("cmd.section.entities")} (${entityItems().length}/30)`
                      : t("cmd.section.actions");

                  const canExclude = () =>
                    entry.entity &&
                    (entry.entity.kind === "app" ||
                      entry.entity.kind === "domain" ||
                      entry.entity.kind === "exitNode" ||
                      entry.entity.kind === "process");

                  return (
                    <>
                      <Show when={showSectionHeader()}>
                        <div
                          class="px-2.5 pt-2 pb-1 text-micro font-semibold uppercase tracking-wider"
                          style={{ color: "var(--label-tertiary)" }}
                        >
                          {sectionTitle()}
                        </div>
                      </Show>

                      <div
                        role="button"
                        tabIndex={-1}
                        onMouseEnter={() => setSelectedIdx(idx())}
                        onClick={() => entry.run()}
                        class="group px-2.5 py-2 rounded-lg flex items-center justify-between gap-2 cursor-pointer transition-colors"
                        style={{
                          background: isSelected() ? "var(--accent-soft)" : "transparent",
                        }}
                      >
                        <div class="flex items-center gap-2.5 min-w-0 flex-1">
                          <Show
                            when={entry.entity?.kind === "app"}
                            fallback={
                              <span
                                class="w-5 h-5 rounded-md inline-flex items-center justify-center shrink-0"
                                style={{
                                  background: isSelected()
                                    ? "var(--accent)"
                                    : "var(--surface-control)",
                                  color: isSelected()
                                    ? "#ffffff"
                                    : "var(--label-secondary)",
                                }}
                              >
                                <Show
                                  when={entry.section === "keyword"}
                                  fallback={
                                    <Show
                                      when={entry.section === "entity"}
                                      fallback={<CommandIcon class="w-3 h-3" />}
                                    >
                                      <FilterIcon class="w-3 h-3" />
                                    </Show>
                                  }
                                >
                                  <SearchIcon class="w-3 h-3" />
                                </Show>
                              </span>
                            }
                          >
                            <AppIcon
                              name={entry.entity!.name}
                              stableKey={entry.entity!.stableKey}
                              iconCache={entry.entity!.iconCache ?? undefined}
                              size={20}
                            />
                          </Show>

                          <div class="min-w-0 flex-1">
                            <div
                              class="font-medium truncate"
                              style={{
                                color: isSelected()
                                  ? "var(--accent)"
                                  : "var(--label-primary)",
                              }}
                            >
                              {entry.title}
                            </div>
                            <Show when={entry.subtitle}>
                              <div
                                class="text-micro truncate"
                                style={{ color: "var(--label-tertiary)" }}
                              >
                                {entry.subtitle}
                              </div>
                            </Show>
                          </div>
                        </div>

                        <div class="flex items-center gap-1.5 shrink-0">
                          {/* Secondary quick actions on keyword rows */}
                          <Show when={entry.keyword}>
                            {(kw) => (
                              <div class="hidden sm:flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity">
                                <Show when={!inAudit()}>
                                  <button
                                    type="button"
                                    title={t("ctx.exclude")}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      const normalized = kw().toLowerCase();
                                      setActivePage("overview");
                                      addExcludeChip({
                                        kind: "keyword",
                                        value: normalized,
                                        stableKey: normalized,
                                        label: kw(),
                                      });
                                      closeCommandPalette();
                                    }}
                                    class="p-1 rounded hover:bg-black/8 dark:hover:bg-white/10 cursor-pointer"
                                    style={{ color: "var(--status-danger)" }}
                                  >
                                    <BanIcon class="w-3 h-3" />
                                  </button>
                                </Show>
                                <button
                                  type="button"
                                  title={t("ctx.inspectLive")}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    inspectInConnections(kw());
                                    closeCommandPalette();
                                  }}
                                  class="p-1 rounded hover:bg-black/8 dark:hover:bg-white/10 cursor-pointer"
                                  style={{ color: "var(--label-secondary)" }}
                                >
                                  <ArrowRightIcon class="w-3 h-3" />
                                </button>
                              </div>
                            )}
                          </Show>

                          {/* Secondary quick actions on entity rows */}
                          <Show when={entry.entity}>
                            {(ent) => (
                              <div class="hidden sm:flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity">
                                <Show when={!inAudit() && canExclude()}>
                                  <button
                                    type="button"
                                    title={t("ctx.exclude")}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      setActivePage("overview");
                                      addExcludeChip(entityToFilterChip(ent()));
                                      closeCommandPalette();
                                    }}
                                    class="p-1 rounded hover:bg-black/8 dark:hover:bg-white/10 cursor-pointer"
                                    style={{ color: "var(--status-danger)" }}
                                  >
                                    <BanIcon class="w-3 h-3" />
                                  </button>
                                </Show>
                                <Show
                                  when={
                                    ent().kind === "exitNode" || ent().kind === "entryGroup"
                                  }
                                >
                                  <button
                                    type="button"
                                    title={t("cmd.openInProxies")}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      setProxySearch(ent().name);
                                      setActivePage("proxies");
                                      closeCommandPalette();
                                    }}
                                    class="px-1.5 py-0.5 rounded text-micro font-medium cursor-pointer"
                                    style={{
                                      background: "var(--surface-control)",
                                      color: "var(--label-secondary)",
                                    }}
                                  >
                                    {t("nav.proxies")}
                                  </button>
                                </Show>
                                <Show when={ent().kind === "app" || ent().kind === "domain"}>
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      const item = ent();
                                      if (item.kind === "app") {
                                        openEntityProfile({
                                          entityType: "app",
                                          appId: item.id ?? null,
                                          appKey: item.stableKey,
                                          appName: item.name,
                                          label: item.name,
                                          auditContext: inAudit() ? auditContext() : undefined,
                                        });
                                      } else {
                                        openEntityProfile({
                                          entityType: "domain",
                                          domain: item.name,
                                          label: item.name,
                                          auditContext: inAudit() ? auditContext() : undefined,
                                        });
                                      }
                                      closeCommandPalette();
                                    }}
                                    class="px-1.5 py-0.5 rounded text-micro font-medium cursor-pointer"
                                    style={{
                                      background: "var(--accent-soft)",
                                      color: "var(--accent)",
                                    }}
                                  >
                                    {t("cmd.openProfile")}
                                  </button>
                                </Show>
                                <button
                                  type="button"
                                  title={t("ctx.inspectLive")}
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    const item = ent();
                                    inspectInConnections(
                                      item.kind === "process" ? item.subLabel ?? item.name : item.name
                                    );
                                    closeCommandPalette();
                                  }}
                                  class="p-1 rounded hover:bg-black/8 dark:hover:bg-white/10 cursor-pointer"
                                  style={{ color: "var(--label-secondary)" }}
                                >
                                  <ArrowRightIcon class="w-3 h-3" />
                                </button>
                              </div>
                            )}
                          </Show>

                          <Show when={entry.badge}>
                            <span
                              class="px-1.5 py-0.5 rounded text-micro font-medium"
                              style={{
                                background: "var(--surface-control)",
                                color: "var(--label-secondary)",
                              }}
                            >
                              {entry.badge}
                            </span>
                          </Show>

                          <Show when={entry.shortcut}>
                            <kbd
                              class="px-1.5 py-0.5 rounded text-micro font-mono"
                              style={{
                                background: "var(--surface-control)",
                                color: "var(--label-tertiary)",
                              }}
                            >
                              {entry.shortcut}
                            </kbd>
                          </Show>
                        </div>
                      </div>
                    </>
                  );
                }}
              </For>
              <Show when={searching() && entityItems().length === 0}>
                <div
                  class="px-2.5 py-2.5 text-center text-control"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("cmd.searching")}
                </div>
              </Show>
            </Show>
          </div>

          {/* Footer Hint */}
          <div
            class="px-3.5 py-2 border-t flex items-center justify-between text-micro"
            style={{
              background: "var(--surface-subtle)",
              "border-color": "var(--separator)",
              color: "var(--label-tertiary)",
            }}
          >
            <span>{t("cmd.footerHint")}</span>
            <span>{t("cmd.capHint")}</span>
          </div>
        </div>
      </div>
    </Show>
  );
}
