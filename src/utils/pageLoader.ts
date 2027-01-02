import { createSignal, lazy, type Component } from "solid-js";
import type { NavPage } from "../ipc/types";

export type PreloadTarget = NavPage | "entityProfileDrawer";

export const PRELOAD_PRIORITY: readonly PreloadTarget[] = [
  "connections",
  "proxies",
  "audit",
  "profiles",
  "system",
  "logs",
  "settings",
  "entityProfileDrawer",
] as const;

const loadedTargets = new Set<PreloadTarget>(["overview"]);
const inflightTargets = new Map<PreloadTarget, Promise<void>>();
const [loadedVersion, setLoadedVersion] = createSignal(0);

function markTargetLoaded(key: PreloadTarget) {
  if (!loadedTargets.has(key)) {
    loadedTargets.add(key);
    setLoadedVersion((v) => v + 1);
  }
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function createTrackedLazy<T extends Component<any>>(
  key: PreloadTarget,
  loader: () => Promise<{ default: T }>
) {
  return lazy(() =>
    loader().then((mod) => {
      markTargetLoaded(key);
      return mod;
    })
  );
}

export const ConnectionsPage = createTrackedLazy("connections", () =>
  import("../pages/ConnectionsPage").then((m) => ({ default: m.ConnectionsPage }))
);
export const ProxiesPage = createTrackedLazy("proxies", () =>
  import("../pages/ProxiesPage").then((m) => ({ default: m.ProxiesPage }))
);
export const ProfilesPage = createTrackedLazy("profiles", () =>
  import("../pages/ProfilesPage").then((m) => ({ default: m.ProfilesPage }))
);
export const SettingsPage = createTrackedLazy("settings", () =>
  import("../pages/SettingsPage").then((m) => ({ default: m.SettingsPage }))
);
export const LogsPage = createTrackedLazy("logs", () => import("../pages/LogsPage"));
export const SystemResourcesPage = createTrackedLazy(
  "system",
  () => import("../pages/SystemResourcesPage")
);
export const RoutingAuditPage = createTrackedLazy("audit", () =>
  import("../pages/RoutingAuditPage").then((m) => ({ default: m.RoutingAuditPage }))
);
export const EntityProfileDrawer = createTrackedLazy("entityProfileDrawer", () =>
  import("../components/overview/EntityProfileDrawer").then((m) => ({
    default: m.EntityProfileDrawer,
  }))
);

type Preloadable = { preload: () => Promise<unknown> };

const LAZY_REGISTRY: Record<Exclude<PreloadTarget, "overview">, Preloadable> = {
  connections: ConnectionsPage,
  proxies: ProxiesPage,
  profiles: ProfilesPage,
  audit: RoutingAuditPage,
  settings: SettingsPage,
  logs: LogsPage,
  system: SystemResourcesPage,
  entityProfileDrawer: EntityProfileDrawer,
};

export function isTargetLoaded(target: PreloadTarget): boolean {
  void loadedVersion();
  return loadedTargets.has(target);
}

export function isPageLoaded(page: NavPage): boolean {
  return isTargetLoaded(page);
}

export function preloadTarget(target: PreloadTarget): Promise<void> {
  if (target === "overview" || loadedTargets.has(target)) {
    return Promise.resolve();
  }
  const existing = inflightTargets.get(target);
  if (existing) return existing;

  const entry = LAZY_REGISTRY[target];
  const promise = Promise.resolve(entry.preload())
    .then(() => {
      markTargetLoaded(target);
    })
    .finally(() => {
      inflightTargets.delete(target);
    });
  inflightTargets.set(target, promise);
  return promise;
}

export function preloadPage(page: NavPage): Promise<void> {
  return preloadTarget(page);
}

/**
 * Defer heavy work until after the browser completes Frame 1 Paint & Composite.
 * A single requestAnimationFrame callback runs BEFORE Frame 1 Paint in WebKit,
 * so we yield to the next macrotask inside rAF and keep a bounded fallback
 * timer in case rAF is throttled while hidden or switching macOS Spaces.
 */
export function scheduleAfterPaint(fn: () => void, fallbackMs = 48): () => void {
  let done = false;
  let rafId: number | undefined;
  let fallbackTimer: ReturnType<typeof setTimeout> | undefined;
  let postPaintTimer: ReturnType<typeof setTimeout> | undefined;

  const cleanup = () => {
    if (rafId !== undefined && typeof globalThis.cancelAnimationFrame === "function") {
      globalThis.cancelAnimationFrame(rafId);
      rafId = undefined;
    }
    if (fallbackTimer !== undefined) {
      globalThis.clearTimeout(fallbackTimer);
      fallbackTimer = undefined;
    }
    if (postPaintTimer !== undefined) {
      globalThis.clearTimeout(postPaintTimer);
      postPaintTimer = undefined;
    }
  };

  const run = () => {
    if (done) return;
    done = true;
    cleanup();
    fn();
  };

  if (typeof globalThis.requestAnimationFrame === "function") {
    fallbackTimer = globalThis.setTimeout(run, fallbackMs);
    rafId = globalThis.requestAnimationFrame(() => {
      rafId = undefined;
      if (done) return;
      postPaintTimer = globalThis.setTimeout(run, 0);
    });
  } else {
    postPaintTimer = globalThis.setTimeout(run, 0);
  }

  return () => {
    done = true;
    cleanup();
  };
}

type IdleCallbackWindow = typeof globalThis & {
  requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number;
  cancelIdleCallback?: (id: number) => void;
};

/**
 * Schedule an idle task compatible with WKWebView versions lacking requestIdleCallback.
 */
export function scheduleIdle(fn: () => void, timeoutMs = 1500): () => void {
  const g = globalThis as IdleCallbackWindow;
  if (typeof g.requestIdleCallback === "function") {
    const id = g.requestIdleCallback(fn, { timeout: timeoutMs });
    return () => g.cancelIdleCallback?.(id);
  }
  let cancelled = false;
  let rafId: number | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  if (typeof globalThis.requestAnimationFrame === "function") {
    rafId = globalThis.requestAnimationFrame(() => {
      rafId = undefined;
      if (cancelled) return;
      timer = globalThis.setTimeout(() => {
        timer = undefined;
        if (!cancelled) fn();
      }, 120);
    });
  } else {
    timer = globalThis.setTimeout(() => {
      timer = undefined;
      if (!cancelled) fn();
    }, 120);
  }
  return () => {
    cancelled = true;
    if (rafId !== undefined && typeof globalThis.cancelAnimationFrame === "function") {
      globalThis.cancelAnimationFrame(rafId);
      rafId = undefined;
    }
    if (timer !== undefined) {
      globalThis.clearTimeout(timer);
      timer = undefined;
    }
  };
}

export interface DebouncedFlusher<T> {
  schedule(value: T): void;
  flush(): void;
  cancel(): void;
  pending(): boolean;
}

export function createDebouncedFlusher<T>(
  delayMs: number,
  onFlush: (value: T) => void
): DebouncedFlusher<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let hasPending = false;
  let latestValue!: T;

  const clearTimer = () => {
    if (timer !== undefined) {
      globalThis.clearTimeout(timer);
      timer = undefined;
    }
  };

  const flush = () => {
    if (!hasPending) return;
    clearTimer();
    hasPending = false;
    const val = latestValue;
    onFlush(val);
  };

  return {
    schedule(value: T) {
      latestValue = value;
      hasPending = true;
      clearTimer();
      timer = globalThis.setTimeout(flush, delayMs);
    },
    flush,
    cancel() {
      clearTimer();
      hasPending = false;
    },
    pending() {
      return hasPending;
    },
  };
}

export interface IdlePreloadQueue {
  start(): void;
  pause(): void;
  resume(): void;
  stop(): void;
}

export function createIdlePreloadQueue<K>(
  keys: readonly K[],
  load: (key: K) => Promise<unknown>,
  isLoaded: (key: K) => boolean,
  options?: {
    isVisible?: () => boolean;
    initialDelayMs?: number;
    idleTimeoutMs?: number;
    scheduleIdleFn?: (fn: () => void, timeoutMs?: number) => () => void;
  }
): IdlePreloadQueue {
  const isVisible = options?.isVisible ?? (() => true);
  const initialDelayMs = options?.initialDelayMs ?? 300;
  const idleTimeoutMs = options?.idleTimeoutMs ?? 1500;
  const scheduleFn = options?.scheduleIdleFn ?? scheduleIdle;

  let started = false;
  let paused = false;
  let stopped = false;
  let inFlight = false;
  let index = 0;
  let initialTimer: ReturnType<typeof setTimeout> | undefined;
  let cancelIdle: (() => void) | undefined;

  const advance = () => {
    if (stopped || paused || inFlight || cancelIdle) return;
    if (!isVisible()) return;

    while (index < keys.length && isLoaded(keys[index])) {
      index += 1;
    }
    if (index >= keys.length) {
      stopped = true;
      return;
    }

    cancelIdle = scheduleFn(() => {
      cancelIdle = undefined;
      if (stopped || paused || !isVisible()) return;
      while (index < keys.length && isLoaded(keys[index])) {
        index += 1;
      }
      if (index >= keys.length) {
        stopped = true;
        return;
      }
      const key = keys[index++];
      inFlight = true;
      Promise.resolve(load(key))
        .catch(() => {})
        .finally(() => {
          inFlight = false;
          advance();
        });
    }, idleTimeoutMs);
  };

  return {
    start() {
      if (started || stopped) return;
      started = true;
      if (initialDelayMs > 0) {
        initialTimer = globalThis.setTimeout(() => {
          initialTimer = undefined;
          advance();
        }, initialDelayMs);
      } else {
        advance();
      }
    },
    pause() {
      paused = true;
      if (initialTimer !== undefined) {
        globalThis.clearTimeout(initialTimer);
        initialTimer = undefined;
      }
      cancelIdle?.();
      cancelIdle = undefined;
    },
    resume() {
      if (stopped) return;
      paused = false;
      if (started && initialTimer === undefined) {
        advance();
      }
    },
    stop() {
      stopped = true;
      if (initialTimer !== undefined) {
        globalThis.clearTimeout(initialTimer);
        initialTimer = undefined;
      }
      cancelIdle?.();
      cancelIdle = undefined;
    },
  };
}

export interface NavigationSchedulerOptions<P> {
  getActive: () => P;
  getCommitted: () => P;
  isHot: (page: P) => boolean;
  isVisible: () => boolean;
  onStart: (next: P, prev: P, immediate: boolean) => void;
  onCommit: (next: P, prevCommitted: P) => void;
  onPreload?: (next: P) => void;
  scheduleAfterPaintFn?: (fn: () => void) => () => void;
}

export function createNavigationScheduler<P>(options: NavigationSchedulerOptions<P>) {
  const scheduleFn = options.scheduleAfterPaintFn ?? scheduleAfterPaint;
  let navSeq = 0;
  let cancelPending: (() => void) | undefined;

  const cancel = () => {
    ++navSeq;
    cancelPending?.();
    cancelPending = undefined;
  };

  const navigate = (next: P, navOptions?: { immediate?: boolean }) => {
    const prev = options.getActive();
    const prevCommitted = options.getCommitted();
    if (next === prev && next === prevCommitted) {
      cancel();
      return;
    }

    cancel();
    const seq = navSeq;
    options.onPreload?.(next);

    const immediate =
      Boolean(navOptions?.immediate) || !options.isVisible() || options.isHot(next);

    options.onStart(next, prev, immediate);
    if (immediate) {
      options.onCommit(next, prevCommitted);
      return;
    }

    cancelPending = scheduleFn(() => {
      if (seq !== navSeq) return;
      cancelPending = undefined;
      options.onCommit(next, options.getCommitted());
    });
  };

  return {
    navigate,
    cancel,
    pendingSeq: () => navSeq,
  };
}
