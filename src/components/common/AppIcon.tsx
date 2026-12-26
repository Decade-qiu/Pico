import { convertFileSrc } from "@tauri-apps/api/core";
import { createEffect, createSignal, Match, Show, Switch } from "solid-js";
import { maskAppName, privacyMode } from "../../stores/privacyStore";

interface AppIconProps {
  name: string;
  stableKey?: string;
  iconCache?: string;
  size?: number;
}

const CLI_TOOLS = new Set([
  "node",
  "nodejs",
  "deno",
  "bun",
  "python",
  "python3",
  "cargo",
  "rustc",
  "rustup",
  "git",
  "curl",
  "wget",
  "ssh",
  "scp",
  "go",
  "ruby",
  "java",
  "zsh",
  "bash",
  "sh",
  "fish",
  "docker",
  "kubectl",
  "npm",
  "pnpm",
  "yarn",
  "uv",
  "pip",
  "pip3",
  "brew",
  "gh",
  "claude",
  "codex",
  "gemini",
]);

const AVATAR_TINTS = [
  "bg-blue-500/14 text-blue-600 dark:text-blue-400",
  "bg-emerald-500/14 text-emerald-600 dark:text-emerald-400",
  "bg-indigo-500/14 text-indigo-600 dark:text-indigo-400",
  "bg-amber-500/14 text-amber-700 dark:text-amber-300",
  "bg-rose-500/14 text-rose-600 dark:text-rose-400",
  "bg-cyan-500/14 text-cyan-700 dark:text-cyan-300",
];

type FallbackKind = "cli" | "icloud" | "daemon" | "letter";

function classifyFallback(name: string): FallbackKind {
  const lower = name.trim().toLowerCase();
  if (!lower) return "daemon";
  if (CLI_TOOLS.has(lower)) return "cli";
  if (lower.includes("icloud") || lower === "cloudd") return "icloud";
  if (
    lower.includes("macos") ||
    lower.includes("system") ||
    lower.includes("unknown") ||
    lower.includes("apple") ||
    lower.includes("系统") ||
    lower.endsWith("d") && /^[a-z0-9._-]+d$/.test(lower) && lower.length >= 4
  ) {
    return "daemon";
  }
  return "letter";
}

function tintFor(name: string): string {
  let h = 0;
  for (let i = 0; i < name.length; i++) {
    h = (h * 31 + name.charCodeAt(i)) >>> 0;
  }
  return AVATAR_TINTS[h % AVATAR_TINTS.length];
}

export function AppIcon(props: AppIconProps) {
  const [failed, setFailed] = createSignal(false);
  createEffect(() => {
    void props.iconCache;
    setFailed(false);
  });

  const px = () => props.size ?? 24;
  const masked = () => privacyMode();
  const displayName = () => (masked() ? maskAppName(props.name, props.stableKey) : props.name);
  const initial = () => (displayName()?.trim()[0] ?? "?").toUpperCase();
  const kind = () => (masked() ? "letter" : classifyFallback(props.name ?? ""));
  const iconUrl = () =>
    !masked() && props.iconCache ? convertFileSrc(props.iconCache, "pico-icon") : "";

  return (
    <Show
      when={!masked() && props.iconCache && !failed()}
      fallback={
        <Switch>
          <Match when={kind() === "cli"}>
            <div
              style={{ width: `${px()}px`, height: `${px()}px` }}
              class="shrink-0 rounded-[6px] bg-zinc-800 dark:bg-zinc-700 text-emerald-400 flex items-center justify-center shadow-2xs"
            >
              <svg
                viewBox="0 0 16 16"
                style={{ width: `${Math.round(px() * 0.62)}px`, height: `${Math.round(px() * 0.62)}px` }}
                fill="none"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <path d="M3.5 5L7 8L3.5 11" />
                <path d="M8.5 11H12.5" />
              </svg>
            </div>
          </Match>
          <Match when={kind() === "icloud"}>
            <div
              style={{ width: `${px()}px`, height: `${px()}px` }}
              class="shrink-0 rounded-[6px] bg-sky-500/15 text-sky-600 dark:text-sky-400 flex items-center justify-center"
            >
              <svg
                viewBox="0 0 16 16"
                style={{ width: `${Math.round(px() * 0.64)}px`, height: `${Math.round(px() * 0.64)}px` }}
                fill="currentColor"
              >
                <path d="M4.5 12.5h7.2a2.8 2.8 0 0 0 .5-5.55A4 4 0 0 0 4.6 5.9 2.6 2.6 0 0 0 4.5 12.5Z" />
              </svg>
            </div>
          </Match>
          <Match when={kind() === "daemon"}>
            <div
              style={{ width: `${px()}px`, height: `${px()}px` }}
              class="shrink-0 rounded-[6px] bg-zinc-500/14 text-zinc-600 dark:text-zinc-300 flex items-center justify-center"
            >
              <svg
                viewBox="0 0 16 16"
                style={{ width: `${Math.round(px() * 0.62)}px`, height: `${Math.round(px() * 0.62)}px` }}
                fill="none"
                stroke="currentColor"
                stroke-width="1.5"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <circle cx="8" cy="8" r="2.2" />
                <path d="M8 2.3v1.4M8 12.3v1.4M2.3 8h1.4M12.3 8h1.4M4 4l1 1M11 11l1 1M12 4l-1 1M5 11l-1 1" />
              </svg>
            </div>
          </Match>
          <Match when={kind() === "letter"}>
            <div
              style={{ width: `${px()}px`, height: `${px()}px` }}
              class={`shrink-0 rounded-[6px] flex items-center justify-center text-[11px] font-semibold ${tintFor(
                displayName() ?? ""
              )}`}
            >
              {initial()}
            </div>
          </Match>
        </Switch>
      }
    >
      <img
        src={iconUrl()}
        alt={displayName()}
        width={px()}
        height={px()}
        loading="lazy"
        onError={() => setFailed(true)}
        style={{ width: `${px()}px`, height: `${px()}px` }}
        class="shrink-0 rounded-[5px] object-contain"
      />
    </Show>
  );
}
