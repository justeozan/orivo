import { invoke } from "@tauri-apps/api/core";
import type {
  CompatibilityMethod,
  CompatibilityRating,
  GameCompatibility,
  GameSummary,
  HostMachineProfile,
} from "./contracts";
import { t } from "./i18n";

export interface CompatibilityLookupInput {
  id: string;
  title: string;
  supportedPlatforms: GameSummary["supportedPlatforms"];
  availablePlatforms?: GameSummary["availablePlatforms"];
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const VALID_RATINGS: readonly CompatibilityRating[] = [
  "perfect",
  "playable",
  "runs",
  "unplayable",
];

const VALID_METHODS: readonly CompatibilityMethod[] = [
  "native",
  "rosetta-2",
  "wine",
  "crossover",
  "parallels",
  "ios-app",
  "proton",
  "nxnative",
  "ryujinx",
  "citron",
];

export function normalizeGameCompatibility(raw: unknown): GameCompatibility | null {
  if (!raw || typeof raw !== "object") return null;
  const record = raw as Record<string, unknown>;
  const rating = record.rating;
  const method = record.method;
  if (
    typeof rating !== "string" ||
    !VALID_RATINGS.includes(rating as CompatibilityRating) ||
    typeof method !== "string" ||
    !VALID_METHODS.includes(method as CompatibilityMethod)
  ) {
    return null;
  }
  const source =
    record.source === "apple-gaming-wiki" ||
    record.source === "protondb" ||
    record.source === "switch-emulators" ||
    record.source === "platform"
      ? record.source
      : "apple-gaming-wiki";
  const sourceLabel =
    typeof record.sourceLabel === "string" && record.sourceLabel.trim()
      ? record.sourceLabel.trim()
      : source === "protondb"
        ? "ProtonDB"
        : source === "switch-emulators"
          ? "Switch"
          : source === "platform"
            ? "Platform"
            : "AppleGamingWiki";
  const machineLabel =
    typeof record.machineLabel === "string" ? record.machineLabel.trim() : "";

  const methods = Array.isArray(record.methods)
    ? record.methods
        .filter(
          (entry): entry is { method: CompatibilityMethod; rating: CompatibilityRating } =>
            Boolean(entry) &&
            typeof entry === "object" &&
            typeof (entry as Record<string, unknown>).method === "string" &&
            VALID_METHODS.includes((entry as Record<string, unknown>).method as CompatibilityMethod) &&
            typeof (entry as Record<string, unknown>).rating === "string" &&
            VALID_RATINGS.includes((entry as Record<string, unknown>).rating as CompatibilityRating),
        )
        .map((entry) => ({ method: entry.method, rating: entry.rating }))
    : undefined;

  let matchedReport: GameCompatibility["matchedReport"] = null;
  if (record.matchedReport && typeof record.matchedReport === "object") {
    const rep = record.matchedReport as Record<string, unknown>;
    if (typeof rep.device === "string" && rep.device.trim()) {
      matchedReport = {
        device: rep.device.trim(),
        method: typeof rep.method === "string" && rep.method.trim() ? rep.method.trim() : null,
        framerate:
          typeof rep.framerate === "string" && rep.framerate.trim() ? rep.framerate.trim() : null,
        resolution:
          typeof rep.resolution === "string" && rep.resolution.trim()
            ? rep.resolution.trim()
            : null,
        settings:
          typeof rep.settings === "string" && rep.settings.trim() ? rep.settings.trim() : null,
      };
    }
  }

  const wikiPage =
    typeof record.wikiPage === "string" && record.wikiPage.trim() ? record.wikiPage.trim() : null;

  return {
    rating: rating as CompatibilityRating,
    method: method as CompatibilityMethod,
    source,
    sourceLabel,
    machineLabel,
    methods: methods && methods.length > 0 ? methods : undefined,
    matchedReport,
    wikiPage,
  };
}

export function ratingLabel(rating: CompatibilityRating): string {
  switch (rating) {
    case "perfect":
      return t("compat.rating.perfect");
    case "playable":
      return t("compat.rating.playable");
    case "runs":
      return t("compat.rating.runs");
    case "unplayable":
      return t("compat.rating.unplayable");
  }
}

export function methodLabel(method: CompatibilityMethod): string {
  switch (method) {
    case "native":
      return t("compat.method.native");
    case "rosetta-2":
      return t("compat.method.rosetta2");
    case "wine":
      return t("compat.method.wine");
    case "crossover":
      return t("compat.method.crossover");
    case "parallels":
      return t("compat.method.parallels");
    case "ios-app":
      return t("compat.method.iosApp");
    case "proton":
      return t("compat.method.proton");
    case "nxnative":
      return t("compat.method.nxnative");
    case "ryujinx":
      return t("compat.method.ryujinx");
    case "citron":
      return t("compat.method.citron");
  }
}

/**
 * Formats one `(rating, method)` pair for a compact pill — used both by the
 * primary badge and by per-emulator pills inside Game info.
 */
export function formatCompatibilityMethodBadge(
  rating: CompatibilityRating,
  method: CompatibilityMethod,
): string {
  if (rating === "perfect" && method === "native") {
    return methodLabel("native");
  }
  return t("compat.badge.withMethod", {
    rating: ratingLabel(rating),
    method: methodLabel(method),
  });
}

/**
 * Compact 1–2 word label for a Store card pill or Game info pill.
 * A perfect native build reads as "Native" / "Natif"; any translation layer,
 * Switch emulator, or non-perfect native build pairs the verdict with the
 * method so the player sees both how well and how it runs.
 */
export function formatCompatibilityBadge(compat: GameCompatibility): string {
  if (compat.rating === "perfect" && compat.method === "native") {
    return methodLabel("native");
  }
  if (compat.rating === "unplayable" && compat.source !== "switch-emulators") {
    return ratingLabel("unplayable");
  }
  return formatCompatibilityMethodBadge(compat.rating, compat.method);
}

/**
 * Short secondary fact line beside the pill inside Game info (never a sentence).
 * Surfaces the chip-matched FPS report when available, otherwise the remembered
 * machine label, followed by the source name when it came from a wiki/DB.
 */
export function formatCompatibilityMeta(compat: GameCompatibility): string {
  const parts: string[] = [];
  const report = compat.matchedReport;
  if (report?.framerate) {
    parts.push(`${report.framerate} (${report.device})`);
    if (compat.source === "switch-emulators" && compat.machineLabel) {
      parts.push(compat.machineLabel);
    }
  } else if (compat.machineLabel) {
    parts.push(compat.machineLabel);
  }
  if (
    compat.source !== "platform" &&
    compat.source !== "switch-emulators" &&
    compat.sourceLabel
  ) {
    parts.push(compat.sourceLabel);
  }
  return parts.join(" · ");
}

/**
 * Single-line hover tooltip with the full compatibility picture: verdict,
 * remembered computer, matched benchmark, other tested methods, and source.
 */
export function formatCompatibilityTooltip(compat: GameCompatibility): string {
  const parts: string[] = [
    compat.method === "native" && compat.rating === "perfect"
      ? `${ratingLabel(compat.rating)} (${methodLabel(compat.method)})`
      : t("compat.tooltip.via", {
          rating: ratingLabel(compat.rating),
          method: methodLabel(compat.method),
        }),
  ];
  if (compat.machineLabel) parts.push(compat.machineLabel);
  const report = compat.matchedReport;
  if (report?.framerate) {
    const details = [report.framerate, report.resolution, report.settings]
      .filter(Boolean)
      .join(", ");
    parts.push(`${details} (${report.device})`);
  }
  const otherMethods = (compat.methods ?? []).filter(
    (entry) => entry.method !== compat.method,
  );
  if (otherMethods.length > 0) {
    parts.push(
      otherMethods
        .map((entry) => `${methodLabel(entry.method)}: ${ratingLabel(entry.rating)}`)
        .join(", "),
    );
  }
  if (compat.source !== "platform" && compat.sourceLabel) {
    parts.push(compat.sourceLabel);
  }
  return parts.join(" · ");
}

let cachedMachinePromise: Promise<HostMachineProfile | null> | null = null;

/**
 * Reads the remembered machine profile from the host, memoised for the session.
 * Outside the desktop shell (`pnpm dev`) it returns a minimal browser profile.
 */
export async function getHostMachine(signal?: AbortSignal): Promise<HostMachineProfile | null> {
  if (signal?.aborted) return null;
  if (!isTauriRuntime()) {
    const ua = typeof navigator === "undefined" ? "" : navigator.userAgent;
    const os: HostMachineProfile["os"] = ua.includes("Mac")
      ? "macos"
      : ua.includes("Windows")
        ? "windows"
        : ua.includes("Linux") || ua.includes("X11")
          ? "linux"
          : "other";
    const label = os === "macos" ? "Mac" : os === "windows" ? "Windows PC" : os === "linux" ? "Linux" : "";
    return {
      os,
      arch: "",
      appleSilicon: os === "macos",
      label,
    };
  }
  if (!cachedMachinePromise) {
    cachedMachinePromise = invoke<HostMachineProfile>("get_host_machine").catch(() => {
      cachedMachinePromise = null;
      return null;
    });
  }
  const profile = await cachedMachinePromise;
  return signal?.aborted ? null : profile;
}

/**
 * Fetches compatibility for a batch of games from the host (AppleGamingWiki on
 * macOS, ProtonDB on Linux, platform check on Windows), using the user's
 * remembered computer profile.
 */
export async function fetchGamesCompatibility(
  games: readonly CompatibilityLookupInput[],
  signal?: AbortSignal,
): Promise<Record<string, GameCompatibility>> {
  if (games.length === 0 || signal?.aborted) return {};
  if (!isTauriRuntime()) {
    // Outside the desktop shell there is no Rust host to reach AppleGamingWiki;
    // still surface native platform compatibility from the catalog metadata so
    // `pnpm dev` and visual reviews exercise the exact same pill components.
    const machine = await getHostMachine(signal);
    if (!machine || signal?.aborted) return {};
    const target =
      machine.os === "macos" || machine.os === "windows" || machine.os === "linux"
        ? machine.os
        : null;
    if (!target) return {};
    const result: Record<string, GameCompatibility> = {};
    for (const game of games) {
      if (game.supportedPlatforms.includes(target)) {
        result[game.id] = {
          rating: "perfect",
          method: "native",
          source: "platform",
          sourceLabel: "Platform",
          machineLabel: machine.label,
        };
      }
    }
    return result;
  }

  try {
    const payload = games.map((game) => ({
      id: game.id,
      title: game.title,
      supportedPlatforms: game.supportedPlatforms,
      ...(game.availablePlatforms && game.availablePlatforms.length > 0
        ? { availablePlatforms: game.availablePlatforms }
        : {}),
    }));
    const raw = await invoke<Record<string, unknown>>("fetch_game_compatibility", {
      games: payload,
    });
    if (signal?.aborted || !raw || typeof raw !== "object") return {};
    const normalized: Record<string, GameCompatibility> = {};
    for (const [id, value] of Object.entries(raw)) {
      const parsed = normalizeGameCompatibility(value);
      if (parsed) normalized[id] = parsed;
    }
    return normalized;
  } catch {
    return {};
  }
}
