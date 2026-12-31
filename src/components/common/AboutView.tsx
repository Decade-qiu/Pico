import picoLogo from "../../assets/pico-logo.png";

interface AboutPayload {
  name?: string;
  version?: string;
  description?: string;
  lang?: "en" | "zh";
}

declare global {
  interface Window {
    __PICO_ABOUT__?: AboutPayload;
  }
}

export function AboutView() {
  const info = typeof window !== "undefined" ? window.__PICO_ABOUT__ : undefined;
  const isEn = info?.lang === "en";
  const name = info?.name?.trim() || "Pico";
  const version = info?.version?.trim() || "";
  const description =
    info?.description?.trim() ||
    (isEn
      ? "Ultra-lightweight Clash / Mihomo traffic analytics"
      : "超轻量 Clash / Mihomo 流量分析工具");

  return (
    <main
      class="flex h-screen w-screen flex-col items-center justify-center px-6 text-center select-none"
      style={{
        background: "var(--surface-canvas)",
        color: "var(--label-primary)",
      }}
    >
      <img
        src={picoLogo}
        alt={name}
        width={64}
        height={64}
        class="mb-3 h-16 w-16 rounded-2xl shadow-sm"
        draggable={false}
      />
      <h1 class="text-title font-semibold tracking-tight">{name}</h1>
      {version && (
        <p
          class="mt-1 text-control tabular-nums"
          style={{ color: "var(--label-secondary)" }}
        >
          {isEn ? `Version ${version}` : `版本 ${version}`}
        </p>
      )}
      <p
        class="mt-2.5 max-w-[240px] text-control leading-relaxed"
        style={{ color: "var(--label-tertiary)" }}
      >
        {description}
      </p>
    </main>
  );
}
