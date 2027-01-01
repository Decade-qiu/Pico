interface IconProps {
  class?: string;
}

export function OverviewIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 13.5l3.5-4 3 2.5 4.2-6 2.3 1.8" />
      <path d="M2.5 15.2h13" opacity="0.45" />
    </svg>
  );
}

export function ConnectionsIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2 9h2.8l2-4.8 3.2 9.6 2.1-4.8H16" />
    </svg>
  );
}

export function SettingsIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 5.2h3.8M10.7 5.2h4.8M2.5 12.8h6.8M13.7 12.8h1.8" />
      <circle cx="8.5" cy="5.2" r="2.1" />
      <circle cx="11.5" cy="12.8" r="2.1" />
    </svg>
  );
}

export function SidebarToggleIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <rect x="2.2" y="3" width="13.6" height="12" rx="2.4" />
      <path d="M6.8 3.2v11.6" />
    </svg>
  );
}

export function RefreshIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M13.5 8a5.5 5.5 0 1 1-1.4-3.7" />
      <path d="M13.5 2.8v2.7h-2.7" />
    </svg>
  );
}

export function SearchIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <circle cx="7.2" cy="7.2" r="4.5" />
      <path d="M10.6 10.6L13.8 13.8" />
    </svg>
  );
}

export function ChevronRightIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M5 3.2L8.8 7L5 10.8" />
    </svg>
  );
}

export function EyeIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M1.8 8s2.3-4.2 6.2-4.2S14.2 8 14.2 8s-2.3 4.2-6.2 4.2S1.8 8 1.8 8Z" />
      <circle cx="8" cy="8" r="1.8" />
    </svg>
  );
}

export function EyeOffIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.2 2.2l11.6 11.6" />
      <path d="M6.4 4.1A6.5 6.5 0 0 1 8 3.8c3.9 0 6.2 4.2 6.2 4.2a10.4 10.4 0 0 1-1.9 2.4" />
      <path d="M9.6 11.9A6.5 6.5 0 0 1 8 12.2C4.1 12.2 1.8 8 1.8 8a10.6 10.6 0 0 1 2.4-2.8" />
    </svg>
  );
}

export function PauseIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="currentColor"
    >
      <rect x="4" y="3.2" width="2.6" height="9.6" rx="0.9" />
      <rect x="9.4" y="3.2" width="2.6" height="9.6" rx="0.9" />
    </svg>
  );
}

export function PlayIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="currentColor"
    >
      <path d="M4.6 3.4a.8.8 0 0 1 1.2-.7l7.1 4.6a.8.8 0 0 1 0 1.4l-7.1 4.6a.8.8 0 0 1-1.2-.7V3.4Z" />
    </svg>
  );
}

export function CloseIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.65"
      stroke-linecap="round"
    >
      <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
    </svg>
  );
}

export function FolderIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.8l1.4 1.5h4.8A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5v-7Z" />
    </svg>
  );
}

export function CompactIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M8 2v4M5.8 4.2L8 6.4l2.2-2.2" />
      <path d="M8 14v-4M5.8 11.8L8 9.6l2.2 2.2" />
      <path d="M2.5 8h11" opacity="0.5" />
    </svg>
  );
}

export function TrashIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.8 4.5h10.4M6 4.5V3.2A1.2 1.2 0 0 1 7.2 2h1.6A1.2 1.2 0 0 1 10 3.2v1.3" />
      <path d="M4.2 4.5l.6 8.3a1.2 1.2 0 0 0 1.2 1.2h4a1.2 1.2 0 0 0 1.2-1.2l.6-8.3" />
    </svg>
  );
}

export function FilterIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 3.5h11L9.4 8.2v4.1l-2.8 1.2V8.2L2.5 3.5Z" />
    </svg>
  );
}

export function BanIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
    >
      <circle cx="8" cy="8" r="5.5" />
      <path d="M4.2 4.2l7.6 7.6" />
    </svg>
  );
}

export function CopyIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M3.5 10.5H3a1.2 1.2 0 0 1-1.2-1.2V3A1.2 1.2 0 0 1 3 1.8h6.3A1.2 1.2 0 0 1 10.5 3v.5" />
    </svg>
  );
}

export function ArrowRightIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 7h9M8 3.5L11.5 7 8 10.5" />
    </svg>
  );
}

export function ProxiesIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <circle cx="9" cy="9" r="6.2" />
      <path d="M2.9 9h12.2" />
      <path d="M9 2.8a9.5 9.5 0 0 1 2.4 6.2A9.5 9.5 0 0 1 9 15.2a9.5 9.5 0 0 1-2.4-6.2A9.5 9.5 0 0 1 9 2.8Z" />
    </svg>
  );
}

export function BoltIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M9.1 1.9L3.5 9h4.3l-.9 5.1L12.5 7H8.2l.9-5.1Z" />
    </svg>
  );
}

export function SubscriptionIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 5.4L8 2.4l5.5 3L8 8.4l-5.5-3Z" />
      <path d="M2.5 8.5L8 11.5l5.5-3" />
      <path d="M2.5 11.3L8 14.2l5.5-2.9" opacity="0.65" />
    </svg>
  );
}

export function ExternalLinkIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M9.5 2.5h4v4" />
      <path d="M13.5 2.5L7.5 8.5" />
      <path d="M12.2 9.2v3.1a1.2 1.2 0 0 1-1.2 1.2H3.7a1.2 1.2 0 0 1-1.2-1.2V5a1.2 1.2 0 0 1 1.2-1.2h3.1" />
    </svg>
  );
}

export function CheckIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.8"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M3.2 8.4l3.1 3.1 6.5-6.6" />
    </svg>
  );
}

export function CalendarIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <rect x="2.2" y="3.2" width="11.6" height="10.6" rx="2" />
      <path d="M5.2 2v2.4M10.8 2v2.4M2.4 6.5h11.2" />
    </svg>
  );
}

export function ChevronDownIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M3.2 5.2L7 9l3.8-3.8" />
    </svg>
  );
}

export function ArrowLeftIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.6"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M11.5 7h-9M6 3.5L2.5 7 6 10.5" />
    </svg>
  );
}

export function PlusIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 14 14"
      class={props.class ?? "w-3 h-3 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.7"
      stroke-linecap="round"
    >
      <path d="M7 2.8v8.4M2.8 7h8.4" />
    </svg>
  );
}

export function WarningIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M8 2.4L14 13H2L8 2.4Z" />
      <path d="M8 6.4v3" />
      <circle cx="8" cy="11.2" r="0.65" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function CompareIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.2 11.5l3.2-3.5 2.8 2 5.6-5.8" />
      <path d="M2.2 7.2l3.2-2.2 2.8 1.6 5.6-3.4" stroke-dasharray="2.2 2.2" opacity="0.7" />
    </svg>
  );
}

export function StarIcon(props: IconProps & { filled?: boolean }) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill={props.filled ? "currentColor" : "none"}
      stroke="currentColor"
      stroke-width="1.45"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M8 2.1l1.8 3.6 4 .6-2.9 2.8.7 4L8 11.2 4.4 13.1l.7-4-2.9-2.8 4-.6L8 2.1Z" />
    </svg>
  );
}

export function ShieldIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M8 1.9L13.2 4v3.8c0 3.2-2.1 5.3-5.2 6.3-3.1-1-5.2-3.1-5.2-6.3V4L8 1.9Z" />
      <path d="M5.6 8.1l1.6 1.6 3.2-3.4" />
    </svg>
  );
}

export function CommandIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.45"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M5.5 5.5v5M10.5 5.5v5M5.5 5.5h5M5.5 10.5h5" />
      <path d="M5.5 5.5H4a1.5 1.5 0 1 1 1.5-1.5v1.5Z" />
      <path d="M10.5 5.5H12a1.5 1.5 0 1 0-1.5-1.5v1.5Z" />
      <path d="M5.5 10.5H4a1.5 1.5 0 1 0 1.5 1.5v-1.5Z" />
      <path d="M10.5 10.5H12a1.5 1.5 0 1 1-1.5 1.5v-1.5Z" />
    </svg>
  );
}

export function ExportIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M8 2.4v7.2M5.2 5.2L8 2.4l2.8 2.8" />
      <path d="M2.8 9.8v2.4a1.3 1.3 0 0 0 1.3 1.3h7.8a1.3 1.3 0 0 0 1.3-1.3V9.8" />
    </svg>
  );
}

export function ClockIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <circle cx="8" cy="8" r="5.6" />
      <path d="M8 4.8v3.4l2.4 1.4" />
    </svg>
  );
}

export function TagIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <path d="M2.5 8.1V3.5a1 1 0 0 1 1-1h4.6l5.4 5.4a1.2 1.2 0 0 1 0 1.7l-3.9 3.9a1.2 1.2 0 0 1-1.7 0L2.5 8.1Z" />
      <circle cx="5.6" cy="5.6" r="0.8" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function RouteIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 16 16"
      class={props.class ?? "w-3.5 h-3.5 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <circle cx="3.5" cy="4" r="1.7" />
      <circle cx="12.5" cy="12" r="1.7" />
      <path d="M5.2 4h3.5a2 2 0 0 1 0 4H7.3a2 2 0 0 0 0 4h3.5" />
    </svg>
  );
}

export function RoutingModeIcon(props: IconProps & { mode?: "rule" | "direct" | "global" }) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      {props.mode === "direct" ? (
        <>
          <path d="M2.4 8h10.8" />
          <path d="M9.6 4.4L13.2 8l-3.6 3.6" />
        </>
      ) : props.mode === "global" ? (
        <>
          <circle cx="8" cy="8" r="5.5" />
          <path d="M2.6 8h10.8" />
          <path d="M8 2.5a8.5 8.5 0 0 1 2.2 5.5A8.5 8.5 0 0 1 8 13.5a8.5 8.5 0 0 1-2.2-5.5A8.5 8.5 0 0 1 8 2.5Z" />
        </>
      ) : (
        <>
          <path d="M2.4 8h3.4c1.3 0 2-1.1 2.7-2.2S9.9 3.6 11.2 3.6h2" />
          <path d="M11.3 1.9l2 1.7-2 1.7" />
          <path d="M5.8 8c1.3 0 2 1.1 2.7 2.2s1.4 2.2 2.7 2.2h2" />
          <path d="M11.3 10.7l2 1.7-2 1.7" />
        </>
      )}
    </svg>
  );
}

export function SystemIcon(props: IconProps & { kind?: string }) {
  const paths: Record<string, string> = {
    cpu: "M4 4h10v10H4z M7 7h4v4H7z M6 2v2m3-2v2m3-2v2M6 14v2m3-2v2m3-2v2M2 6h2M2 9h2m-2 3h2m10-6h2m-2 3h2m-2 3h2",
    memory: "M2 4h14v9H2z M5 7v3m3-3v3m3-3v3m3-3v3M5 13v2m3-2v2m3-2v2m3-2v2",
    network: "M5 3v12m-3-3 3 3 3-3m5 3V3m-3 3 3-3 3 3",
    temperature: "M7 10V4a2 2 0 1 1 4 0v6a3.5 3.5 0 1 1-4 0M9 8v5m4-8h2m-2 3h1",
    processes: "M3 4h12M3 9h9M3 14h6",
    battery: "M2 5h12v8H2zM16 8v2M5 8v2m3-2v2",
    disk: "M2 10h14v5H2zM2 10l3-7h8l3 7M5 12.5h1m2 0h.5",
    grip: "M7 4h.2M11 4h.2M7 9h.2M11 9h.2M7 14h.2M11 14h.2",
    up: "M4 11l5-5 5 5", down: "M4 7l5 5 5-5",
  };
  return <svg aria-hidden="true" viewBox="0 0 18 18" class={props.class ?? "size-4 shrink-0"}
    fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
    <path d={paths[props.kind ?? "cpu"]} />
  </svg>;
}

export function SystemProxyIcon(props: IconProps) {
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 16 16"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
    >
      <circle cx="8" cy="8" r="5.5" />
      <path d="M2.8 8h10.4" />
      <path d="M8 2.5a7.5 7.5 0 0 1 2 5.5A7.5 7.5 0 0 1 8 13.5a7.5 7.5 0 0 1-2-5.5A7.5 7.5 0 0 1 8 2.5Z" />
    </svg>
  );
}

export function MoreIcon(props: IconProps) {
  return (
    <svg
      viewBox="0 0 18 18"
      class={props.class ?? "w-4 h-4 shrink-0"}
      fill="none"
      stroke="currentColor"
      stroke-width="1.55"
      stroke-linecap="round"
      aria-hidden="true"
    >
      <circle cx="3.5" cy="9" r="1.15" fill="currentColor" stroke="none" />
      <circle cx="9" cy="9" r="1.15" fill="currentColor" stroke="none" />
      <circle cx="14.5" cy="9" r="1.15" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function LogsIcon(props: IconProps) {
  return (
    <svg viewBox="0 0 18 18" class={props.class ?? "size-4"} fill="none"
      stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">
      <rect x="1.8" y="3" width="14.4" height="12" rx="2.4" />
      <path d="m5 7 2 2-2 2m4 0h3.5" />
    </svg>
  );
}
