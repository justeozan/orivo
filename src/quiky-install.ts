/* ---------------------------------------------------------------------------
   Quiky — the plugin-gated installer.

   Quiky ships as a plugin, not as part of Orivo, so every call in this file has
   to survive its absence. A host without the plugin, a host with an older host
   binary that has no `get_quiky_status` command, a browser with no Tauri at all:
   all three answer the same thing, an unavailable status, and the Store then
   renders exactly what it rendered before this feature existed.
   --------------------------------------------------------------------------- */

import { invoke } from "./host";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { t } from "./i18n";

export interface QuikyTitle {
  slug: string;
  title: string;
  /** Normalised alternative titles used to match a store card. */
  matchTitles: string[];
  downloadBytes: number;
  /** `fitgirl`, `inno` or `nsis`; only used as a badge. */
  source?: string;
  installed: boolean;
  /** True when the repack/installer is already downloaded in cache and ready to unpack. */
  cached?: boolean;
  installPath: string | null;
}

export interface QuikyTools {
  /** Label of the detected Wine runtime (e.g. `Whisky`, `Wine-Staging`), or null. */
  wine: string | null;
  aria2: boolean;
  innoextract: boolean;
  /** False on Windows, where installers run natively without Wine. */
  wineRequired?: boolean;
  /** False outside macOS, where `innoextract` is not used. */
  innoextractRequired?: boolean;
}

export type QuikyInstallableTool = "innoextract" | "aria2";

export interface QuikyStatus {
  /** False when the plugin is absent: the whole feature stays hidden. */
  available: boolean;
  /** True when the plugin also declares a searchable source. */
  searchable?: boolean;
  pluginName: string;
  version: string;
  message: string;
  titles: QuikyTitle[];
  /** Installs already running on the host when this status was fetched. */
  active?: QuikyProgress[];
  /** Availability of host tools needed to download and unpack repacks. */
  tools?: QuikyTools;
}

export type QuikyPhase =
  | "queued"
  | "downloading"
  | "extracting"
  | "installed"
  | "failed"
  | "cancelled";

export interface QuikyProgress {
  slug: string;
  title?: string;
  gameId?: string | null;
  phase: QuikyPhase;
  /** 0..100, already smoothed by the host. */
  percent: number;
  message: string;
  installPath: string | null;
}

/**
 * The host side of the feature. The Store only ever talks to this interface, so
 * a test can hand it a recorder and never touch Tauri.
 */
export interface QuikyClient {
  getStatus(signal: AbortSignal): Promise<QuikyStatus>;
  /** Optional so an older host (or a test double) still satisfies the client. */
  search?(query: string, signal: AbortSignal): Promise<QuikyTitle[]>;
  /** Install an allowlisted host tool (e.g. innoextract or aria2) and return updated tool status. */
  installTool?(tool: QuikyInstallableTool, signal?: AbortSignal): Promise<QuikyTools>;
  /** Fetch the tail of `quiky-install.log` for Settings diagnostics. */
  getLogs?(limit?: number, signal?: AbortSignal): Promise<string[]>;
  /** Subscribe to live lines appended to `quiky-install.log`. */
  subscribeLogs?(onLine: (line: string) => void): () => void;
  startInstall(slug: string, gameId: string | null, signal: AbortSignal): Promise<void>;
  cancelInstall(slug: string, signal: AbortSignal): Promise<void>;
  subscribe(onProgress: (progress: QuikyProgress) => void): () => void;
}

/** One live install session, owned by one activation of the Store page. */
export interface QuikyController {
  load(signal: AbortSignal): Promise<void>;
  status(): QuikyStatus;
  /** Search the plugin's source and merge the results into `status().titles`. */
  search(query: string, signal: AbortSignal): Promise<QuikyTitle[]>;
  progressFor(slug: string): QuikyProgress | null;
  /** Title bound to a given game id via an active or tracked install. */
  titleForGame(gameId: string): QuikyTitle | null;
  install(slug: string, gameId?: string | null): Promise<void>;
  cancel(slug: string): Promise<void>;
  onChange(callback: () => void): () => void;
  dispose(): void;
}

/** The single event the host pushes while an install runs. */
export const QUIKY_PROGRESS_EVENT = "quiky-install-status";
/** Real-time installer log lines mirrored from `quiky-install.log`. */
export const QUIKY_LOG_EVENT = "quiky-install-log";
export const MAX_QUIKY_LOG_LINES = 250;

/**
 * Format a host log line (`<epochSeconds> [phase] ...`) with a readable local
 * `HH:MM:SS` timestamp, leaving unprefixed lines untouched.
 */
export function formatQuikyLogLine(raw: string): string {
  const match = /^(\d{9,12})\s+(.*)$/.exec(raw.trim());
  if (!match) return raw;
  const seconds = Number(match[1]);
  if (!Number.isFinite(seconds)) return raw;
  const date = new Date(seconds * 1000);
  const pad = (n: number): string => String(n).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())} ${match[2]}`;
}

const BUSY_PHASES: ReadonlySet<QuikyPhase> = new Set<QuikyPhase>([
  "queued",
  "downloading",
  "extracting",
]);

/** What the Store sees whenever Quiky is missing, broken or unreachable. */
export function unavailableQuikyStatus(): QuikyStatus {
  return {
    available: false,
    searchable: false,
    pluginName: "",
    version: "",
    message: "",
    titles: [],
  };
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function assertActive(signal: AbortSignal): void {
  if (signal.aborted) throw new DOMException("La requête Quiky a été annulée.", "AbortError");
}

export function quikyErrorMessage(error: unknown): string {
  if (typeof error === "string" && error.trim()) return error.trim();
  if (error instanceof Error && error.message.trim()) return error.message.trim();
  return t("runners.quiky.error");
}

/**
 * The catalog comes from a plugin, which is to say from outside Orivo. A row
 * missing its slug is dropped rather than trusted: a card whose button cannot
 * name what it installs is worse than a card with no button.
 */
function readQuikyTitle(value: unknown): QuikyTitle[] {
  if (!value || typeof value !== "object") return [];
  const raw = value as Partial<QuikyTitle>;
  if (typeof raw.slug !== "string" || !raw.slug) return [];
  return [
    {
      slug: raw.slug,
      title: typeof raw.title === "string" && raw.title ? raw.title : raw.slug,
      matchTitles: Array.isArray(raw.matchTitles)
        ? raw.matchTitles.filter((entry): entry is string => typeof entry === "string")
        : [],
      downloadBytes: typeof raw.downloadBytes === "number" ? raw.downloadBytes : 0,
      source: typeof raw.source === "string" ? raw.source : undefined,
      installed: raw.installed === true,
      cached: raw.cached === true,
      installPath: typeof raw.installPath === "string" ? raw.installPath : null,
    },
  ];
}

function readQuikyTitles(value: unknown): QuikyTitle[] {
  return Array.isArray(value) ? value.flatMap(readQuikyTitle) : [];
}

const VALID_PHASES: ReadonlySet<string> = new Set<QuikyPhase>([
  "queued",
  "downloading",
  "extracting",
  "installed",
  "failed",
  "cancelled",
]);

function readQuikyProgress(value: unknown): QuikyProgress[] {
  if (!value || typeof value !== "object") return [];
  const raw = value as Partial<QuikyProgress>;
  if (typeof raw.slug !== "string" || !raw.slug) return [];
  if (typeof raw.phase !== "string" || !VALID_PHASES.has(raw.phase)) return [];
  return [
    {
      slug: raw.slug,
      title: typeof raw.title === "string" && raw.title ? raw.title : undefined,
      gameId: typeof raw.gameId === "string" && raw.gameId ? raw.gameId : null,
      phase: raw.phase as QuikyPhase,
      percent: typeof raw.percent === "number" && Number.isFinite(raw.percent) ? raw.percent : 0,
      message: typeof raw.message === "string" ? raw.message : "",
      installPath: typeof raw.installPath === "string" ? raw.installPath : null,
    },
  ];
}

function readQuikyTools(value: unknown): QuikyTools | undefined {
  if (!value || typeof value !== "object") return undefined;
  const raw = value as Partial<QuikyTools>;
  return {
    wine: typeof raw.wine === "string" && raw.wine.trim() ? raw.wine.trim() : null,
    aria2: raw.aria2 === true,
    innoextract: raw.innoextract === true,
    wineRequired: typeof raw.wineRequired === "boolean" ? raw.wineRequired : true,
    innoextractRequired: typeof raw.innoextractRequired === "boolean" ? raw.innoextractRequired : true,
  };
}

export function quikyMissingTools(tools: QuikyTools | null | undefined): string[] {
  if (!tools) return [];
  const missing: string[] = [];
  if (tools.wineRequired !== false && !tools.wine) missing.push("Wine / Whisky");
  if (!tools.aria2) missing.push("aria2");
  if (tools.innoextractRequired !== false && !tools.innoextract) missing.push("innoextract");
  return missing;
}

function readQuikyStatus(value: unknown): QuikyStatus {
  if (!value || typeof value !== "object") return unavailableQuikyStatus();
  const raw = value as Partial<QuikyStatus>;
  const tools = readQuikyTools(raw.tools);
  if (raw.available !== true) {
    return tools ? { ...unavailableQuikyStatus(), tools } : unavailableQuikyStatus();
  }
  return {
    available: true,
    searchable: raw.searchable === true,
    pluginName: typeof raw.pluginName === "string" ? raw.pluginName : "",
    version: typeof raw.version === "string" ? raw.version : "",
    message: typeof raw.message === "string" ? raw.message : "",
    titles: readQuikyTitles(raw.titles),
    active: Array.isArray(raw.active) ? raw.active.flatMap(readQuikyProgress) : [],
    tools,
  };
}

export function createDefaultQuikyClient(): QuikyClient {
  return {
    async getStatus(signal) {
      // Every failure mode collapses to the same answer. A plugin that is not
      // installed and a host command that does not exist both throw here, and
      // neither is a reason for the Store to stop painting.
      try {
        if (!isTauriRuntime()) return unavailableQuikyStatus();
        assertActive(signal);
        const status = await invoke<QuikyStatus>("get_quiky_status");
        assertActive(signal);
        return readQuikyStatus(status);
      } catch {
        return unavailableQuikyStatus();
      }
    },
    async search(query, signal) {
      if (!isTauriRuntime()) return [];
      assertActive(signal);
      const results = await invoke<unknown>("search_quiky", { query });
      assertActive(signal);
      return readQuikyTitles(results);
    },
    async installTool(tool, signal) {
      if (!isTauriRuntime()) {
        throw new Error("Tauri runtime is unavailable.");
      }
      if (signal) assertActive(signal);
      const raw = await invoke<QuikyTools>("install_quiky_tool", { tool });
      if (signal) assertActive(signal);
      return readQuikyTools(raw) ?? { wine: null, aria2: false, innoextract: false };
    },
    async getLogs(limit = 200, signal) {
      if (!isTauriRuntime()) return [];
      if (signal) assertActive(signal);
      const raw = await invoke<unknown>("get_quiky_logs", { limit });
      if (signal) assertActive(signal);
      return Array.isArray(raw) ? raw.filter((line): line is string => typeof line === "string") : [];
    },
    subscribeLogs(onLine) {
      if (!isTauriRuntime()) return () => {};
      let unlisten: UnlistenFn | null = null;
      let stopped = false;
      void listen<string>(QUIKY_LOG_EVENT, (event) => {
        if (!stopped && typeof event.payload === "string") onLine(event.payload);
      })
        .then((teardown) => {
          if (stopped) void teardown();
          else unlisten = teardown;
        })
        .catch(() => {
          // No event bus, no live log stream.
        });
      return () => {
        stopped = true;
        if (!unlisten) return;
        void unlisten();
        unlisten = null;
      };
    },
    async startInstall(slug, gameId, signal) {
      if (!isTauriRuntime()) return;
      assertActive(signal);
      // The card id lets the host keep the Store's artwork on the installed
      // game. It is a presentation hint, never a path or a command.
      // Deliberately not caught: a refused install is news the shopper needs.
      await invoke("start_quiky_install", { slug, gameId });
    },
    async cancelInstall(slug, signal) {
      if (!isTauriRuntime()) return;
      assertActive(signal);
      await invoke("cancel_quiky_install", { slug });
    },
    subscribe(onProgress) {
      if (!isTauriRuntime()) return () => {};
      let unlisten: UnlistenFn | null = null;
      let stopped = false;
      void listen<QuikyProgress>(QUIKY_PROGRESS_EVENT, (event) => {
        if (!stopped) onProgress(event.payload);
      })
        .then((teardown) => {
          // `listen` registers a frame later than the caller subscribes, so a
          // subscription torn down in between still has to release the channel.
          if (stopped) void teardown();
          else unlisten = teardown;
        })
        .catch(() => {
          // No event bus, no progress. Buttons stay on their last known phase.
        });
      return () => {
        stopped = true;
        if (!unlisten) return;
        void unlisten();
        unlisten = null;
      };
    },
  };
}

/**
 * "Ōkami HD: Rebirth — Édition Deluxe!" and "okami hd rebirth edition deluxe"
 * are the same game. Store titles and plugin titles come from different feeds
 * and neither punctuates the same way twice.
 */
export function normaliseTitle(value: string): string {
  return value
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, " ")
    .trim();
}

export function matchTitle(titles: QuikyTitle[], storeTitle: string): QuikyTitle | null {
  const needle = normaliseTitle(storeTitle);
  if (!needle) return null;
  for (const title of titles) {
    if (normaliseTitle(title.title) === needle) return title;
    // The contract says these arrive normalised; normalising again costs
    // nothing and means a hand-written catalog entry still matches.
    if (title.matchTitles.some((alternative) => normaliseTitle(alternative) === needle)) {
      return title;
    }
  }
  return null;
}

/** Phases where the control cancels instead of installing. */
export function isQuikyBusy(progress: QuikyProgress | null): boolean {
  return progress !== null && BUSY_PHASES.has(progress.phase);
}

/** The host smooths the percentage; this only keeps it inside the bar. */
export function quikyPercent(progress: QuikyProgress | null): number {
  if (!progress || !Number.isFinite(progress.percent)) return 0;
  return Math.max(0, Math.min(100, Math.round(progress.percent)));
}

export function formatQuikyLabel(progress: QuikyProgress | null, title: QuikyTitle): string {
  const idle = title.installed
    ? t("runners.quiky.installed")
    : title.cached
      ? t("runners.quiky.unpack")
      : t("runners.quiky.install");
  if (!progress) return idle;
  switch (progress.phase) {
    case "queued":
      return t("runners.quiky.queued");
    case "downloading":
      return t("runners.quiky.downloading", { percent: quikyPercent(progress) });
    case "extracting":
      return t("runners.quiky.extracting", { percent: quikyPercent(progress) });
    case "installed":
      return t("runners.quiky.installed");
    case "failed":
      return title.cached ? t("runners.quiky.unpack") : t("runners.quiky.retry");
    case "cancelled":
      // A cancelled install left nothing behind, so the offer is the first one.
      return idle;
  }
}

export function createQuikyController(client: QuikyClient): QuikyController {
  const listeners = new Set<() => void>();
  const progress = new Map<string, QuikyProgress>();
  // Installs outlive the request that started them, so they are bound to the
  // controller rather than to the activation signal `load` was handed.
  const lifetime = new AbortController();
  let status = unavailableQuikyStatus();
  let unsubscribe: (() => void) | null = null;
  let disposed = false;

  const notify = (): void => {
    for (const listener of [...listeners]) listener();
  };

  /**
   * A finished install changes the catalog, not just the bar: the button has to
   * keep reading "Installé" after the progress map is forgotten.
   */
  const markInstalled = (next: QuikyProgress): void => {
    const index = status.titles.findIndex((title) => title.slug === next.slug);
    if (index < 0) return;
    if (next.phase === "installed") {
      const titles = [...status.titles];
      titles[index] = { ...titles[index], installed: true, cached: false, installPath: next.installPath };
      status = { ...status, titles };
    } else if (
      next.phase === "extracting" ||
      (next.phase === "downloading" && quikyPercent(next) >= 100)
    ) {
      if (status.titles[index].cached) return;
      const titles = [...status.titles];
      titles[index] = { ...titles[index], cached: true };
      status = { ...status, titles };
    }
  };

  const record = (next: QuikyProgress): void => {
    const previous = progress.get(next.slug);
    const merged: QuikyProgress = {
      ...next,
      title: next.title ?? previous?.title,
      gameId: next.gameId !== undefined ? next.gameId : previous?.gameId,
    };
    progress.set(merged.slug, merged);
    markInstalled(merged);
    notify();
  };

  const onProgress = (next: QuikyProgress): void => {
    if (disposed || !next || typeof next.slug !== "string") return;
    record(next);
  };

  const failure = (slug: string, error: unknown): QuikyProgress => {
    const previous = progress.get(slug);
    return {
      slug,
      title: previous?.title,
      gameId: previous?.gameId,
      phase: "failed",
      percent: previous?.percent ?? 0,
      message: quikyErrorMessage(error),
      installPath: null,
    };
  };

  return {
    async load(signal) {
      if (disposed) return;
      let next: QuikyStatus;
      try {
        next = await client.getStatus(signal);
      } catch {
        // The default client never throws; an injected one might, and the Store
        // treats a broken client exactly like a missing plugin.
        next = unavailableQuikyStatus();
      }
      if (disposed || signal.aborted) return;
      status = next;
      if (Array.isArray(next.active)) {
        for (const item of next.active) {
          if (!progress.has(item.slug)) progress.set(item.slug, item);
        }
      }
      // Nothing to listen to while the plugin is absent, and no reason to hold
      // an event channel open for a feature that will never paint.
      if (status.available && !unsubscribe) unsubscribe = client.subscribe(onProgress);
      notify();
    },

    status() {
      return status;
    },

    async search(query, signal) {
      if (disposed || !status.available || !status.searchable || !client.search) return [];
      const results = await client.search(query, signal);
      if (disposed || signal.aborted) return [];
      const known = new Map(status.titles.map((entry) => [entry.slug, entry]));
      for (const result of results) {
        if (!known.has(result.slug)) known.set(result.slug, result);
      }
      status = { ...status, titles: [...known.values()] };
      notify();
      return results.map((result) => known.get(result.slug) ?? result);
    },

    progressFor(slug) {
      return progress.get(slug) ?? null;
    },

    titleForGame(gameId) {
      if (!gameId) return null;
      const entries = [...progress.values()].filter(
        (entry) => entry.gameId === gameId || `quiky:${entry.slug}` === gameId,
      );
      const chosen = entries.find((entry) => isQuikyBusy(entry)) ?? entries[entries.length - 1];
      if (!chosen) return null;
      const existing = status.titles.find((entry) => entry.slug === chosen.slug);
      if (existing) return existing;
      return {
        slug: chosen.slug,
        title: chosen.title ?? chosen.slug,
        matchTitles: [],
        downloadBytes: 0,
        installed: chosen.phase === "installed",
        installPath: chosen.installPath,
      };
    },

    async install(slug, gameId = null) {
      if (disposed) return;
      // Optimistic: the shopper clicked now, the host answers in its own time.
      // Queued is where the host would put it anyway, so nothing is invented.
      const known = status.titles.find((entry) => entry.slug === slug);
      record({
        slug,
        title: known?.title,
        gameId,
        phase: "queued",
        percent: 0,
        message: "",
        installPath: null,
      });
      try {
        await client.startInstall(slug, gameId, lifetime.signal);
      } catch (error) {
        if (disposed) return;
        record(failure(slug, error));
      }
    },

    async cancel(slug) {
      if (disposed) return;
      try {
        await client.cancelInstall(slug, lifetime.signal);
      } catch (error) {
        if (disposed) return;
        record(failure(slug, error));
      }
      // The cancelled phase stays the host's to announce: writing it here would
      // race a `downloading` tick already in flight and flip the button twice.
    },

    onChange(callback) {
      listeners.add(callback);
      return () => {
        listeners.delete(callback);
      };
    },

    dispose() {
      disposed = true;
      lifetime.abort();
      unsubscribe?.();
      unsubscribe = null;
      listeners.clear();
      progress.clear();
      status = unavailableQuikyStatus();
    },
  };
}
