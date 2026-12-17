import "./game-detail-page.css";
import { ambientPalette } from "./ambient-colour";
import { applyLogoFit, prepareLogo } from "./logo-fit";
import { invoke } from "./host";
import { WALLPAPER_CATEGORIES } from "./contracts";
import type {
  AppRoute,
  EpicInstallStatus,
  GameCompatibility,
  GameDetailView,
  GameId,
  GameMediaKind,
  GameMediaView,
  GameSummary,
  WallpaperCategory,
  WallpaperSearchView,
} from "./contracts";
import {
  fetchGamesCompatibility,
  formatCompatibilityBadge,
  formatCompatibilityMeta,
  formatCompatibilityMethodBadge,
  formatCompatibilityTooltip,
} from "./compatibility";
import { icon } from "./icons";
import { t } from "./i18n";
import { sourceBadge } from "./source-model";
import type { AppPage, PageActivation } from "./page-lifecycle";
import {
  buildStatFacts,
  createFallbackGameDetail,
  createFallbackImportedWallpaper,
  createFallbackWallpaperSearch,
  createInitialGameDetailState,
  featureIcon,
  formatAchievementProgress,
  formatRelativeTime,
  formatReleaseDate,
  heroImageUrl,
  normaliseGameDetail,
  normaliseGameMedia,
  normaliseStoreMedia,
  normaliseWallpaperSearch,
  platformLabels,
  previewedMedia,
  reduceGameDetailState,
  offerRows,
  type PrimaryActionDescriptor,
  resolvePrimaryAction,
  storeMovieSource,
  shouldOfferAboutToggle,
  hasAchievementsContent,
  shouldRenderSection,
  showsLibrarySections,
  toGameDetailRestoreState,
  withSampleSocialData,
  type GameDetailPageAction,
  type GameDetailViewModel,
  type StoreMediaView,
} from "./game-detail-model";
import { hostDeviceLabel } from "./host-device";
import { imageQualityLabel } from "./image-quality";
import { backgroundMedia } from "./media-role";
import {
  enqueueMediaSave,
  isMediaSaving,
  whenMediaSaveSettled,
} from "./media-save-queue";
import { fillStoreChoiceMenu, type StoreChoice, type StoreChoicesClient } from "./store-choices";
import {
  fillEpicPcInstallMenu,
  type EpicPcInstallClient,
  type EpicPcRunnerStatus,
} from "./epic-pc-install";
import {
  fillSteamPcInstallMenu,
  type SteamPcInstallClient,
  type SteamPcRunnerStatus,
} from "./steam-pc-install";
import { takeOpenOrigin, type OpenOrigin } from "./detail-origin";
import { prefersReducedMotion } from "./motion";
import { shopMark } from "./shop-marks";
import {
  createDefaultQuikyClient,
  createQuikyController,
  formatQuikyLabel,
  isQuikyBusy,
  matchTitle,
  quikyPercent,
  type QuikyClient,
  type QuikyController,
  type QuikyTitle,
} from "./quiky-install";
import { renderGameEmulator, type GameEmulatorClient } from "./game-emulator";

export interface GameDetailPageClient {
  getDetail(gameId: string, signal: AbortSignal): Promise<GameDetailView>;
  setWishlist(
    gameId: string,
    wishlisted: boolean,
    signal: AbortSignal,
  ): Promise<void>;
  selectMedia(
    gameId: string,
    mediaId: string,
    signal: AbortSignal,
  ): Promise<GameMediaView[]>;
  importMedia(
    gameId: string,
    kind: GameMediaKind,
    signal: AbortSignal,
  ): Promise<GameMediaView[]>;
  exportMedia(
    gameId: string,
    mediaId: string,
    signal: AbortSignal,
  ): Promise<void>;
  cancelMediaDownload(gameId: string, signal: AbortSignal): Promise<void>;
  /**
   * One request per row, and no source: the backend asks every provider at
   * once and merges them. The category the caller names is the only shape that
   * comes back, which is what keeps a 16:9 screenshot out of the portrait Cover
   * row.
   */
  searchWallpapers(
    category: WallpaperCategory,
    query: string,
    offset: number,
    signal: AbortSignal,
    options?: WallpaperSearchOptions,
  ): Promise<WallpaperSearchView>;
  importWallpaper(
    gameId: string,
    candidateId: string,
    signal: AbortSignal,
  ): Promise<GameMediaView[]>;
  openOffer(offerId: string, signal: AbortSignal): Promise<void>;
  /** Open the page a plugin's Store tab gave for this game, in the browser. */
  openPluginPage(gameId: string, signal: AbortSignal): Promise<void>;
  /** Ask the local Epic Games Launcher to start downloading an owned game. */
  installEpicGame(gameId: string, signal: AbortSignal): Promise<void>;
  /** Read what that launcher reports for the game right now. */
  epicInstallStatus(
    gameId: string,
    signal: AbortSignal,
  ): Promise<EpicInstallStatus>;
  /** Ask the launcher to remove an installed game; it owns the deletion. */
  uninstallEpicGame(gameId: string, signal: AbortSignal): Promise<void>;
  /** Fetch cover/hero art for a game the same way an import does. */
  searchArtwork(gameId: string, signal: AbortSignal): Promise<void>;
  /** Refill the portrait cover, landscape cover and background from a reliable source. */
  resetArtwork(
    gameId: string,
    signal: AbortSignal,
  ): Promise<ArtworkResetResult>;
  /**
   * The trailers and screenshots of the game's store page. Empty, never an
   * error, when the game has none or the store cannot be reached.
   */
  getStoreMedia(gameId: string, signal: AbortSignal): Promise<StoreMediaView>;
  /**
   * Remove a game from the library (does not touch the game's own files).
   * Resolves `true` when a games folder still holds it, so it will come back.
   */
  removeGame(gameId: string, signal: AbortSignal): Promise<boolean | void>;
  setGameHidden(
    gameId: string,
    hidden: boolean,
    signal: AbortSignal,
  ): Promise<void>;
  /** Promote a chosen media to a game card role: background, cover or landscape. */
  setHomeImage(
    gameId: string,
    mediaId: string,
    role: WallpaperRole,
    signal: AbortSignal,
  ): Promise<void>;
  /**
   * Compatibility verdict for this game against the user's remembered
   * computer (AppleGamingWiki on macOS, ProtonDB on Linux).
   */
  getCompatibility?(
    detail: GameDetailViewModel,
    signal: AbortSignal,
  ): Promise<GameCompatibility | null>;
}

/**
 * Optional knobs on a wallpaper search. Only the Background row reads
 * `only4k`: on, the backend takes 3840 wide or more; off (the default), it
 * takes anything from 1920 with 4K first.
 */
export interface WallpaperSearchOptions {
  only4k?: boolean;
}

/** Which library card slot a chosen wallpaper fills. */
export type WallpaperRole = "background" | "cover" | "landscape" | "logo";

/** What a cover reset actually replaced. A role with no art found is absent. */
export interface ArtworkResetResult {
  title: string;
  replaced: WallpaperRole[];
}

/** Role names as they read in a sentence, for the reset's partial result. */
const roleLabels = (): ReadonlyArray<{ role: WallpaperRole; label: string }> => [
  { role: "cover", label: t("detail.reset.cover") },
  { role: "landscape", label: t("detail.reset.landscape") },
  { role: "background", label: t("detail.reset.background") },
];

/**
 * The row a tile was ticked in decides the slot it fills. The two vocabularies
 * line up one-to-one, which is what let the "Apply as" picker go: asking again
 * which slot the user meant, right after they picked from a row named after it,
 * was a question with only one sensible answer.
 */
const WALLPAPER_ROLE_FOR_CATEGORY: Record<WallpaperCategory, WallpaperRole> = {
  cover: "cover",
  landscape: "landscape",
  background: "background",
  logo: "logo",
};

/** How long each background holds before the hero cross-fades to the next. */
const HERO_SLIDE_MS = 7000;
/**
 * How often the Epic download percentage is re-measured. A download is minutes
 * long and the measurement walks a directory, so a slow tick keeps the bar
 * honest without turning progress into disk churn.
 */
const EPIC_PROGRESS_INTERVAL_MS = 2000;
/**
 * How long a watch tolerates "not installed" before concluding no download is
 * running. The launcher writes its manifest only once it has opened and, often,
 * once the user has confirmed an install location, so a cold start plus a human
 * decision routinely outlasts a few polls. Five minutes covers that; any longer
 * and a dismissed dialog would keep a poll alive for nothing.
 */
const EPIC_START_GRACE_MS = 5 * 60_000;

/** Confirmation toasts per role. */
const wallpaperRoleApplied = (role: WallpaperRole): string =>
  ({
    background: t("detail.applied.background"),
    cover: t("detail.applied.cover"),
    landscape: t("detail.applied.landscape"),
    logo: t("detail.applied.logo"),
  })[role];

/** The label and glyph each wallpaper row and its filter chip carry. */
const wallpaperCategoryMeta = (
  category: WallpaperCategory,
): { label: string; icon: Parameters<typeof icon>[0] } =>
  ({
    cover: { label: t("detail.media.cover"), icon: "cover" },
    landscape: { label: t("detail.category.landscape"), icon: "landscape" },
    background: { label: t("detail.category.background"), icon: "background" },
    logo: { label: t("detail.category.logo"), icon: "landscape" },
  } as const)[category];

/** Tiles a row shows before "Voir tout" expands it to everything it holds. */
const WALLPAPER_ROW_TILES = 5;
/**
 * How many achievements the panel shows as chips. The header already states the
 * full count, so these are a sample sized to stay in view — a game with eighty
 * of them must not turn the panel back into a scroll.
 */
const MAX_ACHIEVEMENT_CHIPS = 8;

export interface GameDetailPageOptions {
  /** Routing stays owned by the application shell. */
  navigate(route: AppRoute): void;
  /** History stays owned by the application shell. */
  back(): void;
  /** Launching stays owned by the application shell. */
  play(gameId: string): void;
  /**
   * Whether the first trailer starts on its own when the page opens (a
   * Settings choice, on by default). Absent means yes.
   */
  autoplayTrailers?(): boolean;
  /**
   * Whether a trailer that starts on its own plays its sound (a Settings
   * choice, on by default). Absent means yes. A chosen trailer always does.
   */
  trailerSound?(): boolean;
  /**
   * Notifies the shell that a catalog change (new home art, refetched cover,
   * or a removed game) means the Library needs to reload so its cards and hero
   * reflect the change.
   */
  onLibraryChanged?(): void;
  /**
   * Asks where a game that moved is now (the host's file dialog). Resolves
   * true when the card was pointed at what the player picked.
   */
  locate?(gameId: string): Promise<boolean>;
  /**
   * Says something to the user when the page cannot: a save that finished (or
   * failed) after they left it. Without it the outcome goes to the console.
   */
  notify?(message: string): void;
  /**
   * Debug-only: when this returns true, a loaded game is overlaid with sample
   * achievements, friends and activity for any section it ships empty. Wired to
   * the Settings "Sample social data" toggle.
   */
  sampleSocialEnabled?(): boolean;
  /**
   * Where this device can get a game it cannot install, or null where Install
   * installs (`store-choices.ts`). Asked each time, not once, so the page
   * follows the shell as soon as it has learned what the platform is.
   */
  storeChoices?(): StoreChoicesClient | null;
  /**
   * Whether Playport is installed (`playport.ts`), which is what gives a GOG
   * or Epic game somewhere to go where Install asks. Asked each time too.
   */
  playportInstalled?(): boolean;
  /** Whether the App Store may sell a GOG or Epic game's iOS version (iOS). */
  appStoreVersions?(): boolean;
  /**
   * Direct Windows Epic install menu on macOS (`epic-pc-install.ts`), or null
   * when this build does not allow Epic self-download (e.g. Mac App Store).
   */
  epicPcInstall?(): EpicPcInstallClient | null;
  /**
   * Direct Windows Steam install menu on macOS (`steam-pc-install.ts`), or
   * null when this build does not allow Steam Windows installs via Whisky.
   */
  steamPcInstall?(): SteamPcInstallClient | null;
  /**
   * The installer a repack is offered through (`quiky-install.ts`). Absent means
   * the real host; a test hands it a recorder.
   */
  quiky?: QuikyClient;
  /** A game's emulator and game file (desktop). Absent: the row is never drawn. */
  emulator?: GameEmulatorClient;
  client?: GameDetailPageClient;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function assertActive(signal: AbortSignal): void {
  if (signal.aborted)
    throw new DOMException("The game request was cancelled.", "AbortError");
}

async function invokeWhileActive<T>(
  command: string,
  args: Record<string, unknown> | undefined,
  signal: AbortSignal,
): Promise<T> {
  assertActive(signal);
  const result = await invoke<T>(command, args);
  assertActive(signal);
  return result;
}

export function createDefaultGameDetailPageClient(): GameDetailPageClient {
  return {
    async getDetail(gameId, signal) {
      if (!isTauriRuntime()) return createFallbackGameDetail(gameId);
      return invokeWhileActive<GameDetailView>(
        "get_game_detail",
        { gameId },
        signal,
      );
    },
    async setWishlist(gameId, wishlisted, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive(
        "set_game_wishlist",
        { gameId, wishlisted },
        signal,
      );
    },
    async selectMedia(gameId, mediaId, signal) {
      if (!isTauriRuntime()) return [];
      return invokeWhileActive<GameMediaView[]>(
        "select_game_media",
        { gameId, mediaId },
        signal,
      );
    },
    async importMedia(gameId, kind, signal) {
      if (!isTauriRuntime()) return [];
      return invokeWhileActive<GameMediaView[]>(
        "import_game_media",
        { gameId, kind },
        signal,
      );
    },
    async exportMedia(gameId, mediaId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("export_game_media", { gameId, mediaId }, signal);
    },
    async cancelMediaDownload(gameId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("cancel_game_media_download", { gameId }, signal);
    },
    async searchWallpapers(category, query, offset, signal, options) {
      if (!isTauriRuntime())
        return createFallbackWallpaperSearch(category, query, offset);
      return invokeWhileActive<WallpaperSearchView>(
        "search_wallpapers",
        { category, query, offset, only4k: options?.only4k === true },
        signal,
      );
    },
    async importWallpaper(gameId, candidateId, signal) {
      if (!isTauriRuntime()) return [createFallbackImportedWallpaper()];
      return invokeWhileActive<GameMediaView[]>(
        "import_wallpaper_candidate",
        { gameId, candidateId },
        signal,
      );
    },
    async openOffer(offerId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("open_store_offer", { offerId }, signal);
    },
    async openPluginPage(gameId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("open_plugin_store_page", { gameId }, signal);
    },
    async installEpicGame(gameId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("install_epic_game", { gameId }, signal);
    },
    async uninstallEpicGame(gameId, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("uninstall_epic_game", { gameId }, signal);
    },
    async epicInstallStatus(gameId, signal) {
      if (!isTauriRuntime()) {
        return {
          appName: gameId,
          state: "not-installed",
          percent: 0,
          installedBytes: 0,
          totalBytes: 0,
          installPath: null,
        };
      }
      return invokeWhileActive<EpicInstallStatus>(
        "get_epic_install_status",
        { gameId },
        signal,
      );
    },
    async searchArtwork(gameId, signal) {
      if (!isTauriRuntime()) return;
      // The explicit action re-runs the search even if art already exists.
      await invokeWhileActive(
        "fetch_game_artwork",
        { gameId, force: true },
        signal,
      );
    },
    async resetArtwork(gameId, signal) {
      if (!isTauriRuntime()) return { title: "", replaced: [] };
      return invokeWhileActive<ArtworkResetResult>(
        "reset_game_artwork",
        { gameId },
        signal,
      );
    },
    async getStoreMedia(gameId, signal) {
      if (!isTauriRuntime()) return { screenshots: [], movies: [] };
      return normaliseStoreMedia(
        await invokeWhileActive<unknown>("game_store_media", { gameId }, signal),
      );
    },
    async removeGame(gameId, signal) {
      if (!isTauriRuntime()) return false;
      const result = await invokeWhileActive<unknown>("remove_game", { gameId }, signal);
      return (result as { returnsFromGamesFolder?: unknown } | null)?.returnsFromGamesFolder === true;
    },
    async setGameHidden(gameId, hidden, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("set_game_hidden", { gameId, hidden }, signal);
    },
    async setHomeImage(gameId, mediaId, role, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive(
        "set_home_image",
        { gameId, mediaId, role },
        signal,
      );
    },
    async getCompatibility(detail, signal) {
      const results = await fetchGamesCompatibility(
        [
          {
            id: detail.id,
            title: detail.title,
            supportedPlatforms: detail.supportedPlatforms,
            availablePlatforms: detail.availablePlatforms,
          },
        ],
        signal,
      );
      return results[detail.id] ?? null;
    },
  };
}

type FocusableElement = HTMLElement & { dataset: DOMStringMap };

/** The line an empty card shows in place of its content. */
function emptyNote(text: string): HTMLElement {
  return element("p", "gd-panel__empty", text);
}

/**
 * Whether focus arrived from the keyboard or a pad rather than a pointer.
 * Spatial navigation marks what it reaches with `data-nav-focus`; otherwise
 * the browser's own `:focus-visible` heuristic answers.
 */
function isKeyboardFocus(node: HTMLElement): boolean {
  if (node.hasAttribute("data-nav-focus")) return true;
  try {
    return node.matches(":focus-visible");
  } catch {
    return false;
  }
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function iconElement(
  name: Parameters<typeof icon>[0],
  className = "",
): HTMLElement {
  const wrapper = element("span", `gd-icon ${className}`.trim());
  wrapper.innerHTML = icon(name);
  return wrapper;
}

function isAbort(error: unknown): boolean {
  return error instanceof Error && error.name === "AbortError";
}

/** A native file dialog dismissal is a normal outcome, not a failure. */
function isUserCancellation(error: unknown): boolean {
  if (isAbort(error)) return true;
  const message =
    typeof error === "string"
      ? error
      : error instanceof Error
        ? error.message
        : "";
  return /cancell?ed|dismissed|no file selected/i.test(message);
}

/** Upper-cases the first letter ("this Mac" becomes "This Mac"). */
function sentenceCase(value: string): string {
  return value.charAt(0).toUpperCase() + value.slice(1);
}

function requestErrorMessage(error: unknown, fallback: string): string {
  if (isAbort(error)) return "";
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return fallback;
}

function attachImage(
  frame: HTMLElement,
  image: HTMLImageElement,
  src: string,
  missingClass: string,
): void {
  if (!src) {
    frame.classList.add(missingClass);
    return;
  }
  image.src = src;
  image.alt = "";
  image.addEventListener("error", () => frame.classList.add(missingClass));
}

/**
 * Creates the Game detail page. The shell injects navigation, history and
 * launching, and imports `game-detail-page.css`; the page owns no topbar,
 * no routing and no global styles.
 */
export function createGameDetailPage(options: GameDetailPageOptions): AppPage {
  const client = options.client ?? createDefaultGameDetailPageClient();
  let state = createInitialGameDetailState();
  let container: HTMLElement | null = null;
  let pageRoot: HTMLElement | null = null;
  let activation: PageActivation | null = null;
  let requestSequence = 0;
  let statusTimer: ReturnType<typeof setTimeout> | null = null;
  /** Tears down the open "…" menu's listeners; null when no menu is open. */
  let moreMenuCleanup: (() => void) | null = null;
  /** Slide ids ticked in the wallpaper grid; downloaded/applied together. */
  const wallpaperSelection = new Set<string>();
  /** Which card role a single ticked wallpaper is applied to. */
  /** The hero media rail's current page (three tiles per page). */
  /** Index into the hero's auto-cycling screenshots, and its timer. */
  let heroSlide = 0;
  let heroTimer: number | null = null;
  /**
   * The store page's trailers and screenshots. They live beside the page state
   * rather than in it: they are decoration fetched after the first paint, with
   * no part in saving, restoring or the wallpaper flow.
   */
  let storeMedia: StoreMediaView = { screenshots: [], movies: [] };
  /** The game `storeMedia` was requested for, so a reload does not re-ask. */
  let storeMediaGameId: string | null = null;
  /** Compatibility fetched asynchronously after first paint, when not yet cached. */
  let resolvedCompatibility: GameCompatibility | null = null;
  let compatibilityGameId: string | null = null;
  /** The rail tile shown in the hero; null lets the slideshow run. */
  let storeSelection: {
    kind: "movie" | "screenshot";
    index: number;
    /** Started by the page rather than by a click: plays muted. */
    auto?: boolean;
  } | null = null;
  /**
   * The trailer player, kept across repaints. `render()` rebuilds the page,
   * and a fresh <video> each time restarted the trailer — or, detached but
   * not paused, left its sound playing under the next one.
   */
  let heroPlayer: { src: string; player: HTMLVideoElement; play: HTMLElement } | null = null;
  const stopHeroPlayer = (): void => {
    heroPlayer?.player.pause();
    heroPlayer = null;
  };
  /** Ticks the Epic download percentage while one is running; null otherwise. */
  let epicProgressTimer: ReturnType<typeof setTimeout> | null = null;
  /** The percentage the poll last measured, so the hero chip moves with it. */
  let epicProgressPercent: number | null = null;
  /** The installer for a repack offered beside the purchase; one per activation. */
  let quiky: QuikyController | null = null;
  let quikyOff: (() => void) | null = null;
  /** Repack picked from the search menu for the game currently on screen. */
  let selectedQuickySlug: string | null = null;
  /** Prevents repeating the same async failure toast on unrelated ticks. */
  let lastQuickyFailureKey: string | null = null;
  /** Where the store card stood when this game was opened, until its first paint takes it. */
  let pendingOpen: OpenOrigin | null = null;

  const isActive = (context = activation): context is PageActivation =>
    Boolean(context && context.isCurrent() && !context.signal.aborted);

  /** A response is only painted when it still belongs to the visible game. */
  const isFresh = (context: PageActivation | null, gameId: string): boolean =>
    isActive(context) && state.gameId === gameId;

  const dispatch = (
    action: GameDetailPageAction,
    shouldRender = true,
  ): void => {
    state = reduceGameDetailState(state, action);
    if (shouldRender) render();
  };

  const showTransientStatus = (message: string, durationMs = 4_500): void => {
    if (statusTimer) clearTimeout(statusTimer);
    statusTimer = setTimeout(() => {
      statusTimer = null;
      dispatch({ type: "status-changed", message: "" });
    }, durationMs);
    dispatch({ type: "status-changed", message });
  };

  /** Drop a pending progress message the moment its result is on screen. */
  const clearTransientStatus = (): void => {
    if (statusTimer) clearTimeout(statusTimer);
    statusTimer = null;
    dispatch({ type: "status-changed", message: "" });
  };

  const stopEpicProgress = (): void => {
    if (epicProgressTimer) clearTimeout(epicProgressTimer);
    epicProgressTimer = null;
    epicProgressPercent = null;
  };

  /**
   * Update the primary download button and status text in place when the button
   * is already in progress mode, avoiding a full-page DOM teardown every 2s.
   * Returns false when the button has not yet transitioned to progress mode.
   */
  const patchEpicInstallProgress = (percent: number, message: string): boolean => {
    const button = pageRoot?.querySelector<HTMLButtonElement>(
      "[data-focus-key='primary-action']",
    );
    if (!button || button.getAttribute("role") !== "progressbar") return false;
    const fill = button.querySelector<HTMLElement>(".play-button__fill");
    const label = button.querySelector<HTMLElement>(".play-button__label");
    if (!fill || !label) return false;
    const clamped = Math.min(100, Math.max(0, percent));
    const nextLabel = t("detail.action.downloadingPercent", { percent: clamped });
    fill.style.width = `${clamped}%`;
    button.dataset.progress = String(clamped);
    button.setAttribute("aria-valuenow", String(clamped));
    label.textContent = nextLabel;
    button.setAttribute("aria-label", `${nextLabel}: ${button.title}`);
    const statusCopy = pageRoot?.querySelector<HTMLElement>(".gd-status__copy");
    if (statusCopy) statusCopy.textContent = message;
    return true;
  };

  /**
   * Poll the launcher while a download runs. Epic never calls back, so the only
   * honest progress is a re-read; once it finishes, the detail is reloaded so
   * the button becomes Play instead of Install. "Not installed" is not a verdict
   * on its own: the launcher reports it until its manifest exists, so it only
   * ends the watch after `EPIC_START_GRACE_MS` without a download in sight.
   */
  const trackEpicInstall = (context: PageActivation, gameId: string): void => {
    stopEpicProgress();
    /** When a download was last seen running, or when the watch began. */
    let lastActiveAt = Date.now();
    const tick = async (): Promise<void> => {
      if (!isFresh(context, gameId)) return stopEpicProgress();
      let status: EpicInstallStatus;
      try {
        status = await client.epicInstallStatus(gameId, context.signal);
      } catch {
        // A launcher that will not answer is not a failed install. Stop
        // reporting rather than replacing a running download with an error.
        return stopEpicProgress();
      }
      if (!isFresh(context, gameId)) return stopEpicProgress();
      const settled =
        status.state === "installed" ||
        (status.state === "not-installed" &&
          Date.now() - lastActiveAt > EPIC_START_GRACE_MS);
      if (settled) {
        stopEpicProgress();
        void loadDetail(context, gameId).then(() => {
          if (isFresh(context, gameId)) clearTransientStatus();
        });
        return;
      }
      if (status.state === "installing") {
        lastActiveAt = Date.now();
        if (statusTimer) {
          clearTimeout(statusTimer);
          statusTimer = null;
        }
        const percent = Math.min(100, Math.max(0, status.percent));
        const previousPercent = epicProgressPercent;
        epicProgressPercent = percent;
        const message = t("detail.downloadingProgress", { percent });
        if (patchEpicInstallProgress(percent, message)) {
          if (previousPercent !== percent || state.statusMessage !== message) {
            state = reduceGameDetailState(state, {
              type: "status-changed",
              message,
            });
          }
        } else {
          dispatch({ type: "status-changed", message });
        }
      }
      epicProgressTimer = setTimeout(
        () => void tick(),
        EPIC_PROGRESS_INTERVAL_MS,
      );
    };
    epicProgressTimer = setTimeout(
      () => void tick(),
      EPIC_PROGRESS_INTERVAL_MS,
    );
  };

  const loadDetail = async (
    context: PageActivation,
    gameId: string,
  ): Promise<void> => {
    const requestId = ++requestSequence;
    dispatch({ type: "request-started", requestId });
    try {
      const payload = await client.getDetail(gameId, context.signal);
      if (!isFresh(context, gameId)) return;
      let detail = normaliseGameDetail(payload);
      // Debug overlay only: fills empty social sections when the Settings toggle
      // is on, leaving anything the backend actually shipped untouched.
      if (detail && options.sampleSocialEnabled?.())
        detail = withSampleSocialData(detail);
      dispatch({ type: "detail-loaded", requestId, detail });
      // After the first paint and not awaited: the page never waits on Steam.
      if (detail) {
        void loadStoreMedia(context, gameId);
        void loadCompatibility(context, detail);
        if (detail.source === "steam" && detail.installState === "installing") {
          const steamClient = steamPcInstallClient();
          if (steamClient) trackSteamInstall(steamClient, context, gameId);
        }
      }
    } catch (error) {
      if (!isFresh(context, gameId)) return;
      const message = requestErrorMessage(
        error,
        t("detail.error.loadFailed"),
      );
      if (!message) return;
      dispatch({
        type: "request-failed",
        requestId,
        message,
        offline: typeof navigator !== "undefined" && !navigator.onLine,
      });
    }
  };

  const loadStoreMedia = async (
    context: PageActivation,
    gameId: string,
  ): Promise<void> => {
    if (storeMediaGameId === gameId) return;
    storeMediaGameId = gameId;
    storeSelection = null;
    try {
      const media = await client.getStoreMedia(gameId, context.signal);
      if (!isFresh(context, gameId)) return;
      storeMedia = media;
      // Like a store page: the first trailer plays on its own, muted, unless
      // the player turned that off in Settings. (`previewMediaId` is not a
      // reason to hold back: it already names the saved wallpaper on open.)
      if (
        media.movies.length > 0 &&
        storeSelection === null &&
        (options.autoplayTrailers?.() ?? true)
      ) {
        storeSelection = { kind: "movie", index: 0, auto: true };
      }
      render();
    } catch {
      // The rail is optional. Forget the attempt so the next load tries again.
      if (storeMediaGameId === gameId) storeMediaGameId = null;
    }
  };

  const loadCompatibility = async (
    context: PageActivation,
    detail: GameDetailViewModel,
  ): Promise<void> => {
    if (!client.getCompatibility) return;
    if (compatibilityGameId === detail.id) return;
    if (detail.compatibility && detail.compatibility.source !== "platform") {
      compatibilityGameId = detail.id;
      resolvedCompatibility = detail.compatibility;
      return;
    }
    compatibilityGameId = detail.id;
    try {
      const compat = await client.getCompatibility(detail, context.signal);
      if (!isFresh(context, detail.id)) return;
      if (compat) {
        resolvedCompatibility = compat;
        render();
      }
    } catch {
      // Compatibility lookup is optional; allow retry on the next activation.
      if (compatibilityGameId === detail.id) compatibilityGameId = null;
    }
  };

  const storeChoicesClient = (): StoreChoicesClient | null => options.storeChoices?.() ?? null;
  const epicPcInstallClient = (): EpicPcInstallClient | null => options.epicPcInstall?.() ?? null;
  const steamPcInstallClient = (): SteamPcInstallClient | null =>
    options.steamPcInstall?.() ?? null;
  /** What the device lets Install do, read afresh for every resolution. */
  const actionOptions = () => ({
    storeChoices: storeChoicesClient() !== null,
    playport: options.playportInstalled?.() ?? false,
    appStoreVersions: options.appStoreVersions?.() ?? false,
    epicSelfDownload: epicPcInstallClient() !== null,
    steamWindowsMacos: steamPcInstallClient() !== null,
  });

  const trackSteamInstall = (
    pcClient: SteamPcInstallClient,
    context: PageActivation,
    gameId: string,
  ): void => {
    stopEpicProgress();
    let lastActiveAt = Date.now();
    const tick = async (): Promise<void> => {
      if (!isFresh(context, gameId)) return stopEpicProgress();
      let status;
      try {
        status = await pcClient.installStatus(gameId);
      } catch {
        return stopEpicProgress();
      }
      if (!isFresh(context, gameId)) return stopEpicProgress();
      const settled =
        status.state === "installed" ||
        (status.state === "not-installed" &&
          Date.now() - lastActiveAt > EPIC_START_GRACE_MS);
      if (settled) {
        stopEpicProgress();
        void loadDetail(context, gameId).then(() => {
          if (isFresh(context, gameId)) clearTransientStatus();
        });
        return;
      }
      if (status.state === "installing") {
        lastActiveAt = Date.now();
        if (statusTimer) {
          clearTimeout(statusTimer);
          statusTimer = null;
        }
        const percent = Math.min(100, Math.max(0, status.percent));
        const previousPercent = epicProgressPercent;
        epicProgressPercent = percent;
        const message = t("detail.downloadingProgress", { percent });
        if (patchEpicInstallProgress(percent, message)) {
          if (previousPercent !== percent || state.statusMessage !== message) {
            state = reduceGameDetailState(state, {
              type: "status-changed",
              message,
            });
          }
        } else {
          dispatch({ type: "status-changed", message });
        }
      }
      epicProgressTimer = setTimeout(() => void tick(), EPIC_PROGRESS_INTERVAL_MS);
    };
    epicProgressTimer = setTimeout(() => void tick(), EPIC_PROGRESS_INTERVAL_MS);
  };

  const offerSteamPcInstall = async (
    pcClient: SteamPcInstallClient,
    context: PageActivation,
    gameId: GameId,
    button: HTMLElement,
    menu: HTMLElement,
  ): Promise<void> => {
    let status: SteamPcRunnerStatus;
    try {
      status = await pcClient.status();
    } catch (error) {
      if (isFresh(context, gameId)) {
        showTransientStatus(requestErrorMessage(error, t("app.epicPc.statusFailed")));
      }
      return;
    }
    if (!isFresh(context, gameId)) return;
    fillSteamPcInstallMenu(menu, status, () => {
      closeMoreMenu(button, menu);
      void pcClient
        .install(gameId)
        .then(() => {
          if (!isFresh(context, gameId)) return;
          showTransientStatus(t("detail.steam.starting"));
          trackSteamInstall(pcClient, context, gameId);
        })
        .catch((error) => {
          if (!isFresh(context, gameId) || isUserCancellation(error)) return;
          showTransientStatus(requestErrorMessage(error, t("detail.steam.startFailed")));
        });
    });
    openMoreMenu(button, menu);
  };

  const offerEpicPcInstall = async (
    pcClient: EpicPcInstallClient,
    context: PageActivation,
    gameId: GameId,
    button: HTMLElement,
    menu: HTMLElement,
  ): Promise<void> => {
    let status: EpicPcRunnerStatus;
    try {
      status = await pcClient.status();
    } catch (error) {
      if (isFresh(context, gameId)) {
        showTransientStatus(requestErrorMessage(error, t("app.epicPc.statusFailed")));
      }
      return;
    }
    if (!isFresh(context, gameId)) return;
    fillEpicPcInstallMenu(menu, status, (chooseFolder) => {
      closeMoreMenu(button, menu);
      void pcClient
        .install(gameId, chooseFolder)
        .then(() => {
          if (!isFresh(context, gameId)) return;
          showTransientStatus(t("detail.epic.starting"));
          trackEpicInstall(context, gameId);
        })
        .catch((error) => {
          if (!isFresh(context, gameId) || isUserCancellation(error)) return;
          showTransientStatus(requestErrorMessage(error, t("detail.epic.startFailed")));
        });
    });
    openMoreMenu(button, menu);
  };

  /**
   * Install on a device that installs nothing: open the one place the host
   * found for the game, or offer them all beside the button.
   */
  const offerStoreChoices = async (
    choicesClient: StoreChoicesClient,
    context: PageActivation | null,
    gameId: GameId,
    button: HTMLElement,
    menu: HTMLElement,
  ): Promise<void> => {
    let choices: StoreChoice[];
    try {
      choices = await choicesClient.list(gameId);
    } catch (error) {
      if (isFresh(context, gameId)) {
        showTransientStatus(requestErrorMessage(error, t("detail.error.lookup")));
      }
      return;
    }
    if (!isFresh(context, gameId)) return;
    const open = (choice: StoreChoice): void => {
      closeMoreMenu(button, menu);
      void choicesClient.open(gameId, choice.id).catch((error) => {
        if (isFresh(context, gameId)) {
          showTransientStatus(requestErrorMessage(error, t("detail.error.pageOpen")));
        }
      });
    };
    if (choices.length === 0) {
      showTransientStatus(t("detail.store.nowhere"));
      return;
    }
    if (choices.length === 1) {
      open(choices[0]);
      return;
    }
    fillStoreChoiceMenu(menu, choices, open);
    openMoreMenu(button, menu);
  };

  // ---------------------------------------------------------------------------
  // Install with Quicky
  // ---------------------------------------------------------------------------

  /**
   * The repack a page offers beside its purchase, for a game the machine does
   * not play yet. Quicky either names the title already, and its install paints
   * on the button, or it can search its sources for a game it does not name yet,
   * and the shopper starts that search from the button.
   */
  type QuickyOffer = { kind: "title"; title: QuikyTitle } | { kind: "search" };

  const quickyOfferFor = (detail: GameDetailViewModel): QuickyOffer | null => {
    if (detail.primaryAction === "play") return null;
    const status = quiky?.status();
    if (!status?.available) return null;
    // A repack the user already picked (or that is actively downloading for
    // this game) stays bound to the button even when its repack title carries
    // edition suffixes that differ from the Store's short title.
    if (selectedQuickySlug) {
      const picked = status.titles.find((entry) => entry.slug === selectedQuickySlug) ?? null;
      if (picked) {
        const progress = quiky?.progressFor(picked.slug) ?? null;
        if (!picked.installed || isQuikyBusy(progress)) return { kind: "title", title: picked };
      }
    }
    const bound = quiky?.titleForGame(detail.id) ?? null;
    if (bound) {
      const progress = quiky?.progressFor(bound.slug) ?? null;
      if (!bound.installed || isQuikyBusy(progress)) return { kind: "title", title: bound };
    }
    const title = matchTitle(status.titles, detail.title);
    if (title) return title.installed ? null : { kind: "title", title };
    return status.searchable && !detail.owned ? { kind: "search" } : null;
  };

  const teardownQuicky = (): void => {
    quikyOff?.();
    quikyOff = null;
    quiky?.dispose();
    quiky = null;
    selectedQuickySlug = null;
    lastQuickyFailureKey = null;
  };

  const handleQuickyInstall = async (slug: string): Promise<void> => {
    const controller = quiky;
    const context = activation;
    const gameId = state.gameId;
    if (!controller || !isActive(context) || !gameId) return;
    selectedQuickySlug = slug;
    // One control, two jobs: while the host works on it, it is the way out.
    if (isQuikyBusy(controller.progressFor(slug))) {
      await controller.cancel(slug);
      return;
    }
    await controller.install(slug, gameId);
    const progress = controller.progressFor(slug);
    if (progress?.phase === "failed" && progress.message) {
      lastQuickyFailureKey = `${slug}:${progress.message}`;
      showTransientStatus(progress.message);
    }
  };

  /**
   * The search a button starts for a game Quicky does not name. A title that
   * matches exactly installs at once; a looser hit is listed beside the button,
   * so the shopper picks the repack and Orivo never guesses one.
   */
  const handleQuickySearch = async (
    query: string,
    button: HTMLButtonElement,
    menu: HTMLElement,
  ): Promise<void> => {
    const controller = quiky;
    const context = activation;
    const gameId = state.gameId;
    if (!controller || !isActive(context) || !gameId) return;
    if (!menu.hidden) {
      closeMoreMenu(button, menu);
      return;
    }
    setQuickySearching(button, true);
    let hits: QuikyTitle[];
    try {
      hits = await controller.search(query, context.signal);
    } catch (error) {
      if (isFresh(context, gameId) && !isUserCancellation(error)) {
        showTransientStatus(requestErrorMessage(error, t("store.quiky.failed")));
      }
      return;
    } finally {
      setQuickySearching(button, false);
    }
    if (!isFresh(context, gameId)) return;
    const exact = matchTitle(hits, query);
    if (exact) {
      if (!exact.installed) {
        await handleQuickyInstall(exact.slug);
        return;
      }
      showTransientStatus(t("store.quiky.installed"));
      return;
    }
    const choices = hits
      .filter((hit) => !hit.installed)
      .map((hit) => ({
        id: hit.slug,
        label: hit.title,
        detail: hit.cached
          ? t("store.quiky.cached")
          : hit.source === "fitgirl"
            ? t("store.quiky.fitgirl")
            : t("store.quiky.windowsInstaller"),
      }));
    if (choices.length === 0) {
      showTransientStatus(
        hits.length > 0 ? t("store.quiky.installed") : t("store.quiky.empty"),
      );
      return;
    }
    fillStoreChoiceMenu(menu, choices, (choice) => {
      closeMoreMenu(button, menu);
      void handleQuickyInstall(choice.id);
    });
    openMoreMenu(button, menu);
  };

  /** The search's own state on the button: busy, and not clickable while it runs. */
  const setQuickySearching = (button: HTMLButtonElement, busy: boolean): void => {
    button.disabled = busy;
    const label = button.querySelector(".gd-button__label");
    if (label) label.textContent = busy ? t("store.quiky.searching") : t("runners.quiky.install");
  };

  /**
   * Every installer tick. Whether this game is offered a repack changes the hero
   * and rebuilds it; a tick on the same offer repaints its one button, so a
   * download never restarts the trailer playing behind it.
   */
  const onQuickyChange = (): void => {
    if (!state.detail) return;
    const offer = quickyOfferFor(state.detail);
    if (offer?.kind === "title") {
      const progress = quiky?.progressFor(offer.title.slug) ?? null;
      if (progress?.phase === "failed" && progress.message) {
        const key = `${offer.title.slug}:${progress.message}`;
        if (key !== lastQuickyFailureKey) {
          lastQuickyFailureKey = key;
          showTransientStatus(progress.message, 9_000);
        }
      }
    }
    const button = pageRoot?.querySelector<HTMLElement>(".gd-quicky-install") ?? null;
    if (offer?.kind === "title" && button?.dataset.slug === offer.title.slug) {
      paintQuickyInstall(button, offer.title);
      return;
    }
    // A search that found only looser hits leaves the same offer on screen, and
    // its results open beside the button: a repaint would close them.
    if (offer?.kind === "search" && button?.dataset.quickyMode === "search") return;
    if (offer || button) render();
  };

  /** Every shop page opens in the browser and says the same thing about it. */
  const openShopPage = async (
    context: PageActivation,
    gameId: GameId,
    open: () => Promise<void>,
  ): Promise<void> => {
    try {
      await open();
      if (isFresh(context, gameId)) showTransientStatus(t("detail.offer.opened"));
    } catch (error) {
      if (!isFresh(context, gameId) || isUserCancellation(error)) return;
      showTransientStatus(requestErrorMessage(error, t("detail.offer.openFailed")));
    }
  };

  const handlePrimaryAction = async (button?: HTMLElement, menu?: HTMLElement): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    if (!isActive(context) || !gameId) return;
    const action = resolvePrimaryAction(state.detail, gameId, epicProgressPercent, actionOptions());
    if (action.disabled) return;
    if (action.intent === "store-choices") {
      const choicesClient = storeChoicesClient();
      if (choicesClient && button && menu) {
        await offerStoreChoices(choicesClient, context, gameId, button, menu);
      }
      return;
    }
    if (action.intent === "install-epic-pc-menu") {
      const pcClient = epicPcInstallClient();
      if (pcClient && button && menu) {
        await offerEpicPcInstall(pcClient, context, gameId, button, menu);
      }
      return;
    }
    if (action.intent === "install-steam-pc-menu") {
      const pcClient = steamPcInstallClient();
      if (pcClient && button && menu) {
        await offerSteamPcInstall(pcClient, context, gameId, button, menu);
      }
      return;
    }
    if (action.intent === "play") {
      options.play(gameId);
      return;
    }
    if (action.intent === "navigate" && action.route) {
      options.navigate(action.route);
      return;
    }
    if (action.intent === "locate") {
      if (options.locate && (await options.locate(gameId)) && isFresh(context, gameId)) {
        await loadDetail(context, gameId);
      }
      return;
    }
    if (action.intent === "install-epic") {
      try {
        await client.installEpicGame(gameId, context.signal);
        if (!isFresh(context, gameId)) return;
        showTransientStatus(t("detail.epic.starting"));
        trackEpicInstall(context, gameId);
      } catch (error) {
        if (!isFresh(context, gameId) || isUserCancellation(error)) return;
        showTransientStatus(
          requestErrorMessage(
            error,
            t("detail.epic.startFailed"),
          ),
        );
      }
      return;
    }
    if (action.intent === "open-plugin-page") {
      await openShopPage(context, gameId, () => client.openPluginPage(gameId, context.signal));
      return;
    }
    const offerId = action.offerId;
    if (action.intent !== "open-offer" || !offerId) return;
    await openShopPage(context, gameId, () => client.openOffer(offerId, context.signal));
  };

  /**
   * A save that outlived its page has no screen to report on. Success is a
   * short note and failure says why; the caller refreshes the library either
   * way, and the console keeps a trace when the shell gave no way to speak.
   */
  const reportSavedAfterLeaving = (message: string): void => {
    options.notify?.(message);
  };
  const reportFailedAfterLeaving = (message: string): void => {
    if (!message) return;
    if (options.notify) options.notify(message);
    else console.warn(`[game-detail] ${message}`);
  };

  /**
   * A page opened while its game is still being saved cannot see the job (it
   * belongs to the page that started it), so it shows the save as in progress
   * and reads the catalog again once the queue drains.
   */
  const resumePendingSave = async (
    context: PageActivation,
    gameId: string,
  ): Promise<void> => {
    if (!isMediaSaving(gameId)) return;
    dispatch({ type: "media-busy-changed", busy: true });
    await whenMediaSaveSettled(gameId);
    if (!isFresh(context, gameId)) return;
    await loadDetail(context, gameId);
    if (!isFresh(context, gameId)) return;
    // The dialog that started the save may still be open on this page.
    wallpaperSelection.clear();
    dispatch({ type: "media-busy-changed", busy: false });
    dispatch({ type: "wallpaper-search-closed" });
  };

  /**
   * Refill all three artwork roles — portrait cover, landscape cover and
   * background — from a reliable high-resolution source, then repaint.
   *
   * This replaces the old single-image search, which downloaded one picture and
   * used it for every role. That is why a game synced from Xbox or the
   * Microsoft Store ended up with a small square thumbnail everywhere.
   */
  const handleResetArtwork = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    if (!isActive(context) || !gameId) return;
    showTransientStatus(t("detail.reset.fetching"));
    try {
      const result = await enqueueMediaSave(gameId, (signal) =>
        client.resetArtwork(gameId, signal),
      );
      options.onLibraryChanged?.();
      if (!isFresh(context, gameId)) {
        reportSavedAfterLeaving(t("detail.reset.saved"));
        return;
      }
      await loadDetail(context, gameId);
      if (!isFresh(context, gameId)) return;
      // A partial result is stated rather than hidden: a game whose publisher
      // never uploaded a wide capsule keeps the landscape image it had.
      const missing = roleLabels().filter(
        ({ role }) => !result.replaced.includes(role),
      );
      if (missing.length === 0) {
        clearTransientStatus();
      } else {
        showTransientStatus(
          t("detail.reset.partial", {
            roles: missing.map(({ label }) => label).join(t("detail.reset.or")),
          }),
        );
      }
    } catch (error) {
      const message = requestErrorMessage(
        error,
        t("detail.reset.none"),
      );
      if (!isFresh(context, gameId)) return reportFailedAfterLeaving(message);
      if (isUserCancellation(error)) return;
      showTransientStatus(message);
    }
  };

  /** Remove the game from the library (its own files are left untouched). */
  const handleRemoveGame = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    const title = state.detail?.title ?? t("detail.thisGame");
    if (!isActive(context) || !gameId) return;
    try {
      const returns = await client.removeGame(gameId, context.signal);
      if (!isActive(context)) return;
      options.onLibraryChanged?.();
      showTransientStatus(t(returns === true ? "detail.remove.returns" : "detail.remove.done", { title }));
      options.back();
    } catch (error) {
      if (!isActive(context) || isUserCancellation(error)) return;
      showTransientStatus(
        requestErrorMessage(error, t("detail.remove.failed")),
      );
    }
  };

  const handleUninstall = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    const title = state.detail?.title ?? t("detail.thisGame");
    if (!isActive(context) || !gameId) return;
    try {
      if (state.detail?.source === "steam") {
        const pcClient = steamPcInstallClient();
        if (!pcClient) return;
        await pcClient.uninstall(gameId);
      } else {
        await client.uninstallEpicGame(gameId, context.signal);
      }
      if (!isFresh(context, gameId)) return;
      showTransientStatus(t("detail.uninstall.done", { title }));
      // The files are gone by the time this returns, so the page can repaint
      // straight away rather than waiting on a launcher that was never asked.
      options.onLibraryChanged?.();
      void loadDetail(context, gameId);
    } catch (error) {
      if (!isFresh(context, gameId) || isUserCancellation(error)) return;
      showTransientStatus(
        requestErrorMessage(error, t("detail.uninstall.failed")),
      );
    }
  };

  const handleHideGame = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    const title = state.detail?.title ?? t("detail.thisGame");
    if (!isActive(context) || !gameId) return;
    try {
      await client.setGameHidden(gameId, true, context.signal);
      if (!isActive(context)) return;
      options.onLibraryChanged?.();
      showTransientStatus(t("detail.hide.done", { title }));
      options.back();
    } catch (error) {
      if (!isActive(context) || isUserCancellation(error)) return;
      showTransientStatus(
        requestErrorMessage(error, t("detail.hide.failed")),
      );
    }
  };

  const openWallpaperSearch = (): void => {
    wallpaperSelection.clear();
    dispatch({ type: "wallpaper-search-opened" });
    // Every row is filled straight away, and each from its own scoped request:
    // the three searches are fired together rather than chained, so a slow
    // Cover fetch never holds up the Background row.
    for (const category of WALLPAPER_CATEGORIES) {
      const row = state.wallpaperSearch.categories[category];
      if (!row.busy && row.candidates.length === 0)
        void handleWallpaperSearch(category);
    }
    pageRoot
      ?.querySelector<HTMLElement>("[data-focus-key='wallpaper-modal-close']")
      ?.focus();
  };

  const closeWallpaperSearch = (): void => {
    wallpaperSelection.clear();
    dispatch({ type: "wallpaper-search-closed" });
    // The dialog is opened from the "…" menu now, so focus returns there.
    pageRoot
      ?.querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.focus();
  };

  /**
   * Fills one row. The category travels all the way to the backend, so the
   * response is already scoped to that shape; nothing is filtered client-side.
   */
  const handleWallpaperSearch = async (
    category: WallpaperCategory,
    more = false,
  ): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    if (
      !isActive(context) ||
      !gameId ||
      state.wallpaperSearch.categories[category].busy
    )
      return;
    const query = state.wallpaperSearch.query.trim();
    if (!query) return;
    dispatch({ type: "wallpaper-search-started", category, more });
    const offset = state.wallpaperSearch.categories[category].offset;
    try {
      const results = await client.searchWallpapers(
        category,
        query,
        offset,
        context.signal,
        {
          only4k:
            category === "background" && state.wallpaperSearch.backgroundOnly4k,
        },
      );
      if (!isFresh(context, gameId)) return;
      dispatch({
        type: "wallpaper-search-results",
        category,
        results: normaliseWallpaperSearch(results, category),
      });
    } catch (error) {
      if (!isFresh(context, gameId)) return;
      dispatch({
        type: "wallpaper-search-failed",
        category,
        message: requestErrorMessage(
          error,
          t("detail.search.failed"),
        ),
      });
    }
  };

  /**
   * Submitting the form refills every visible row: all three normally, or just
   * the narrowed one while a chip (or "Voir tout") holds the focus.
   */
  /**
   * Refills every row, focus or not. A new source or a new query invalidates
   * all three, and `focus` only decides what is *shown* — a narrowed row is a
   * view, not a fetch scope. Refilling just the focused one would leave the
   * other two holding results for the previous query, or, after a source
   * change wiped them, holding nothing at all with no request in flight.
   */
  const runWallpaperSearches = (): void => {
    for (const category of WALLPAPER_CATEGORIES) {
      void handleWallpaperSearch(category);
    }
  };

  /**
   * Flips the Background row's "4K only" filter and refills that row alone: the
   * other three rows do not depend on it. Ignored while the row is still
   * answering, because its in-flight request was made under the old setting.
   */
  const toggleBackgroundOnly4k = (): void => {
    if (state.wallpaperSearch.categories.background.busy) return;
    dispatch({
      type: "wallpaper-background-4k-changed",
      only4k: !state.wallpaperSearch.backgroundOnly4k,
    });
    void handleWallpaperSearch("background");
  };

  /** Chips and "Voir tout" share one state: narrowing to a row, or clearing it. */
  const setWallpaperFocus = (focus: WallpaperCategory | null): void => {
    dispatch({ type: "wallpaper-search-focus-changed", focus });
    if (!focus) return;
    // A row can be narrowed to before it ever ran (its own request failed to
    // start, or the query only changed afterwards).
    const row = state.wallpaperSearch.categories[focus];
    if (!row.busy && row.phase === "idle" && row.candidates.length === 0) {
      void handleWallpaperSearch(focus);
    }
  };

  /**
   * Applies the ticked tiles. Each one fills the card slot its row stands for,
   * so ticking one tile per row sets cover, landscape and background in a
   * single pass — which is why the dialog has no "Apply as" picker.
   */
  const handleApplySelection = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    if (!isActive(context) || !gameId || state.mediaBusy) return;
    const chosen = allWallpaperSlides().filter((slide) =>
      wallpaperSelection.has(slide.id),
    );
    if (chosen.length === 0) return;
    dispatch({ type: "media-busy-changed", busy: true });
    try {
      await enqueueMediaSave(gameId, async (signal) => {
        // Download every chosen search result so several are saved in one go,
        // keeping each saved id paired with the slot its row asked for.
        const saved: Array<{ mediaId: string; role: WallpaperRole }> = [];
        for (const slide of chosen) {
          const role = WALLPAPER_ROLE_FOR_CATEGORY[slide.category];
          if (slide.candidate) {
            const media = await client.importWallpaper(gameId, slide.id, signal);
            const normalised = normaliseGameMedia(media);
            if (normalised.length > 0 && isFresh(context, gameId))
              dispatch({ type: "media-imported", media: normalised });
            const stored =
              normalised.find((item) => item.selected) ??
              normalised[normalised.length - 1];
            if (stored) saved.push({ mediaId: stored.id, role });
          } else {
            saved.push({ mediaId: slide.id, role });
          }
        }
        // Only a background pick becomes the selected wallpaper. A logo or a
        // cover chosen on its own used to be committed as one, which is how
        // wordmarks ended up offered back as backgrounds.
        const home = saved.find((entry) => entry.role === "background");
        if (home) {
          const media = await client.selectMedia(gameId, home.mediaId, signal);
          const committed = normaliseGameMedia(media);
          if (committed.length > 0 && isFresh(context, gameId))
            dispatch({ type: "media-committed", media: committed });
        }
        for (const entry of saved) {
          await client.setHomeImage(gameId, entry.mediaId, entry.role, signal);
        }
      });
      options.onLibraryChanged?.();
      const done =
        chosen.length > 1
          ? t("detail.applied.many", { count: chosen.length })
          : wallpaperRoleApplied(
              WALLPAPER_ROLE_FOR_CATEGORY[chosen[0].category],
            );
      if (!isFresh(context, gameId)) return reportSavedAfterLeaving(done);
      wallpaperSelection.clear();
      dispatch({ type: "media-busy-changed", busy: false });
      dispatch({ type: "wallpaper-search-closed" });
      showTransientStatus(done);
    } catch (error) {
      const message = requestErrorMessage(
        error,
        t("detail.apply.failed"),
      );
      // Steps that finished before the failure are already in the catalog.
      options.onLibraryChanged?.();
      if (!isFresh(context, gameId)) return reportFailedAfterLeaving(message);
      dispatch({ type: "media-failed", message });
    }
  };

  /* ---------------------------------------------------------------------- */
  /* Rendering                                                               */
  /* ---------------------------------------------------------------------- */

  const renderBackButton = (): HTMLElement => {
    const back = element("button", "gd-back");
    back.type = "button";
    back.dataset.focusKey = "back";
    back.append(
      element("span", "gd-back__glyph"),
      element(
        "span",
        "gd-back__label",
        state.from === "store"
          ? t("detail.back.store")
          : t("detail.back.library"),
      ),
    );
    (back.firstElementChild as HTMLElement).innerHTML = icon("chevron-left");
    back.addEventListener("click", () => options.back());
    return back;
  };

  const renderBackBar = (): HTMLElement => {
    const bar = element("div", "gd-topline");
    bar.append(renderBackButton());
    return bar;
  };

  const renderStatus = (): HTMLElement | null => {
    const message = state.statusMessage || state.errorMessage;
    if (!message && state.phase !== "loading") return null;
    const status = element("div", `gd-status gd-status--${state.phase}`);
    status.setAttribute("role", state.phase === "error" ? "alert" : "status");
    status.setAttribute("aria-live", "polite");
    status.append(
      iconElement(
        state.phase === "loading"
          ? "refresh"
          : state.errorMessage
            ? "alert"
            : "navigate",
      ),
      element("span", "gd-status__copy", message || t("detail.status.loading")),
    );
    return status;
  };

  const renderNotice = (
    title: string,
    copy: string,
    retry: boolean,
  ): HTMLElement => {
    const notice = element("section", "gd-notice");
    notice.setAttribute("role", "status");
    notice.append(iconElement("alert", "gd-notice__icon"));
    notice.append(
      element("h1", "gd-notice__title", title),
      element("p", "gd-notice__copy", copy),
    );
    const actions = element("div", "gd-notice__actions");
    const back = element("button", "gd-button gd-button--ghost", t("detail.notice.back"));
    back.type = "button";
    back.dataset.focusKey = "notice-back";
    back.addEventListener("click", () => options.back());
    actions.append(back);
    if (retry) {
      const again = element(
        "button",
        "gd-button gd-button--primary",
        t("detail.notice.retry"),
      );
      again.type = "button";
      again.dataset.focusKey = "notice-retry";
      again.addEventListener("click", () => {
        if (activation && state.gameId)
          void loadDetail(activation, state.gameId);
      });
      actions.append(again);
    }
    notice.append(actions);
    return notice;
  };

  const renderSkeleton = (): HTMLElement => {
    const skeleton = element("section", "gd-skeleton");
    skeleton.setAttribute("aria-hidden", "true");
    skeleton.append(
      element("span", "gd-skeleton__hero"),
      element("span", "gd-skeleton__line gd-skeleton__line--title"),
      element("span", "gd-skeleton__line"),
      element("span", "gd-skeleton__line gd-skeleton__line--short"),
    );
    return skeleton;
  };

  const renderFactList = (
    className: string,
    facts: ReturnType<typeof buildStatFacts>,
    separator: boolean,
  ): HTMLElement => {
    const list = element("ul", className);
    for (const fact of facts) {
      const item = element("li", `${className}__item`);
      item.dataset.factId = fact.id;
      if (fact.tone === "accent") item.dataset.tone = "accent";
      // The reference's meta row carries icons too (clock, star, thumbs-up),
      // so every fact with a glyph renders it — not just the stats row.
      if (fact.icon) item.append(iconElement(fact.icon));
      item.append(element("span", `${className}__text`, fact.text));
      if (separator) item.dataset.separator = "dot";
      list.append(item);
    }
    return list;
  };

  /** The repack's install, beside the purchase. Its label and bar are painted in place. */
  const renderQuickyInstall = (detail: GameDetailViewModel): HTMLElement | null => {
    const offer = quickyOfferFor(detail);
    if (!offer) return null;
    return offer.kind === "search"
      ? renderQuickySearch(detail.title)
      : renderQuickyTitle(offer.title);
  };

  const renderQuickyTitle = (title: QuikyTitle): HTMLElement => {
    const button = element("button", "gd-button gd-button--ghost gd-quicky-install");
    button.type = "button";
    button.dataset.focusKey = "quicky-install";
    button.dataset.slug = title.slug;
    const fill = element("span", "gd-quicky-install__fill");
    fill.setAttribute("aria-hidden", "true");
    button.append(fill, iconElement("bolt"), element("span", "gd-button__label"));
    button.addEventListener("click", () => void handleQuickyInstall(title.slug));
    paintQuickyInstall(button, title);
    return button;
  };

  /**
   * A game Quicky does not name yet: the button searches for it, and whatever
   * the search finds opens beside the button. Its label is the install's own.
   */
  const renderQuickySearch = (query: string): HTMLElement => {
    const control = element("span", "play-control gd-quicky");
    const menu = element("div", "play-launch-menu");
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", t("store.quiky.resultsLabel"));
    menu.hidden = true;
    const button = element("button", "gd-button gd-button--ghost gd-quicky-install");
    button.type = "button";
    button.dataset.focusKey = "quicky-install";
    button.dataset.quickyMode = "search";
    button.title = t("detail.quicky.searchHint", { title: query });
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-expanded", "false");
    button.append(
      iconElement("bolt"),
      element("span", "gd-button__label", t("runners.quiky.install")),
    );
    button.addEventListener("click", () => void handleQuickySearch(query, button, menu));
    control.append(button, menu);
    return control;
  };

  /** The installer's ticks land here: the label and the bar, on the node that exists. */
  const paintQuickyInstall = (button: HTMLElement, title: QuikyTitle): void => {
    const progress = quiky?.progressFor(title.slug) ?? null;
    const busy = isQuikyBusy(progress);
    const label = formatQuikyLabel(progress, title);
    const text = button.querySelector(".gd-button__label");
    if (text) text.textContent = label;
    const fill = button.querySelector<HTMLElement>(".gd-quicky-install__fill");
    if (fill) fill.style.width = busy ? `${quikyPercent(progress)}%` : "0%";
    button.dataset.phase = progress?.phase ?? "idle";
    button.title = progress?.message ?? "";
    button.setAttribute(
      "aria-label",
      busy
        ? t("store.install.cancelAria", { title: title.title, phase: label })
        : t("store.install.aria", { title: title.title }),
    );
  };

  /**
   * What the primary action will do, named as the Library's Play button names
   * it (`styles.css`, `.play-button[data-kind]`): the same keys, so the two
   * pages dress the same answer the same way, and the scene's colour is allowed
   * in only where something can be started.
   */
  type PrimaryActionKind = "play" | "stream" | "install" | "locate" | "downloading" | "unavailable";

  const primaryActionKind = (descriptor: PrimaryActionDescriptor): PrimaryActionKind => {
    // The button is the bar while a download runs, whatever it is disabled by.
    if (typeof descriptor.progress === "number") return "downloading";
    // Nothing to start keeps the grey, whichever reason stands behind it: an
    // unavailable game, a host it cannot run on, a shop with nothing to open.
    if (descriptor.disabled) return "unavailable";
    if (descriptor.kind === "play") return "play";
    if (descriptor.kind === "stream") return "stream";
    if (descriptor.kind === "locate") return "locate";
    return "install";
  };

  /**
   * The lights take their colour from the picture behind them, exactly as the
   * Library's Play does (`ambient-colour.ts`): this band's own artwork, read
   * once per source and shared with the scene above it. A game with no picture,
   * or one whose pixels cannot be read, keeps the palette `data-kind` picked;
   * a page that has moved on to another game never paints a late answer onto
   * its button.
   */
  const applyPrimaryAmbient = (button: HTMLButtonElement): void => {
    // The chosen wallpaper or the hero art — never the slideshow, which rotates
    // screenshots and would re-tint the button every few seconds.
    const source = heroImageUrl(state);
    if (!source) return;
    const gameId = state.gameId;
    void ambientPalette(source).then((palette) => {
      if (!palette || !button.isConnected || state.gameId !== gameId) return;
      button.style.setProperty("--ambient-a", palette.a);
      button.style.setProperty("--ambient-b", palette.b);
      button.style.setProperty("--ambient-c", palette.c);
      button.style.setProperty("--ambient-spark", palette.spark);
      button.style.setProperty("--ambient-rim", palette.rim);
      button.dataset.ambient = source;
    });
  };

  /**
   * The band's one call to action: the Library's Play button — the same glass
   * pill, the same three drifting lights and turning rim (styles.css) — in this
   * page's row, at this row's size (game-detail-page.css). What it will do
   * picks the palette, the artwork behind it tints it, and only the size and
   * the quiet states are this page's to say.
   */
  const renderPrimaryAction = (detail: GameDetailViewModel): HTMLElement => {
    const descriptor = resolvePrimaryAction(
      detail,
      state.gameId,
      epicProgressPercent,
      actionOptions(),
    );
    const button = element("button", "play-button gd-primary-action");
    button.type = "button";
    button.dataset.focusKey = "primary-action";
    // What the keys land on when the page opens: the thing it is for.
    button.dataset.navAnchor = "";
    button.dataset.action = descriptor.kind;
    button.dataset.kind = primaryActionKind(descriptor);
    button.disabled = descriptor.disabled;
    button.title = descriptor.hint;
    button.setAttribute(
      "aria-label",
      `${descriptor.label}: ${descriptor.hint}`,
    );
    const aura = element("span", "play-button__aura");
    aura.setAttribute("aria-hidden", "true");
    aura.append(element("i", ""), element("i", ""), element("i", ""));
    button.append(aura);
    // The fill sits under the label rather than replacing it, so the button
    // stays a button — same size, same position — while it doubles as the bar.
    if (typeof descriptor.progress === "number") {
      const fill = element("span", "play-button__fill");
      fill.style.width = `${Math.min(100, Math.max(0, descriptor.progress))}%`;
      button.append(fill);
      button.dataset.progress = String(descriptor.progress);
      button.setAttribute("role", "progressbar");
      button.setAttribute("aria-valuenow", String(descriptor.progress));
      button.setAttribute("aria-valuemin", "0");
      button.setAttribute("aria-valuemax", "100");
    }
    const glyph = element("span", "play-button__icon");
    glyph.setAttribute("aria-hidden", "true");
    // The icon the descriptor names, not the kind's: this page says "Configure
    // Wine" with a gear where the Library would only ever say "Install".
    glyph.innerHTML = icon(descriptor.icon);
    button.append(glyph, element("span", "play-button__label", descriptor.label));
    if (descriptor.price) button.append(element("span", "gd-button__price", descriptor.price));
    applyPrimaryAmbient(button);
    if (
      descriptor.intent !== "store-choices" &&
      descriptor.intent !== "install-epic-pc-menu" &&
      descriptor.intent !== "install-steam-pc-menu"
    ) {
      button.addEventListener("click", () => void handlePrimaryAction());
      return button;
    }
    // The answer opens beside the button, in the menu Play uses in the Library.
    const control = element("span", "play-control gd-store-choices");
    const menu = element("div", "play-launch-menu");
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", t("detail.menu.whereToGet"));
    menu.hidden = true;
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-expanded", "false");
    button.addEventListener("click", () => {
      if (!menu.hidden) {
        closeMoreMenu(button, menu);
        return;
      }
      void handlePrimaryAction(button, menu);
    });
    control.append(button, menu);
    return control;
  };

  /** The primary action is a single pill — the old split "Play ▾" chevron is gone. */
  const renderPrimaryActionGroup = (detail: GameDetailViewModel): HTMLElement =>
    renderPrimaryAction(detail);

  /**
   * A store game is bought from whichever shop the shopper picks, so every shop
   * that sells it gets its own button, coloured by that shop, with its price.
   * Returned flat so every pill shares the actions row's left-aligned wrap flow
   * alongside Quicky, Favourite and More.
   */
  const renderOfferButtons = (detail: GameDetailViewModel): HTMLElement[] => {
    const buttons: HTMLElement[] = [];
    for (const row of offerRows(detail)) {
      const button = element("button", "gd-button gd-offer");
      button.type = "button";
      button.dataset.focusKey = `offer-${row.offerId}`;
      button.dataset.offerId = row.offerId;
      button.dataset.provider = row.provider;
      if (row.stale) button.dataset.stale = "";
      // What the keys land on when the page opens: the best way in.
      if (row.best) button.dataset.navAnchor = "";
      button.disabled = row.disabled;
      button.title = row.hint;
      button.setAttribute(
        "aria-label",
        `${t("store.detail.buy", { provider: row.label })}, ${row.price}. ${row.hint}`,
      );
      // The shop's symbol, not its name; the name stays in the aria-label and
      // the tooltip. A shop with no symbol keeps its name, never a blank button.
      const mark = shopMark(row.provider);
      if (mark) {
        const symbol = element("span", "gd-offer__symbol");
        // A constant SVG from `shop-marks.ts`, never store text.
        symbol.innerHTML = mark;
        button.append(symbol, element("span", "gd-offer__price", row.price));
      } else {
        button.append(
          element("span", "gd-offer__label", row.label),
          element("span", "gd-offer__price", row.price),
        );
      }
      button.addEventListener("click", () => void openOfferRow(row.offerId));
      buttons.push(button);
    }
    return buttons;
  };

  /** One shop's page, the shopper's own pick: never the best offer by default. */
  const openOfferRow = async (offerId: string): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    if (!isActive(context) || !gameId) return;
    await openShopPage(context, gameId, () => client.openOffer(offerId, context.signal));
  };

  /** Optimistic favourite toggle; a failed save flips the button back. */
  const handleWishlist = async (): Promise<void> => {
    const context = activation;
    const gameId = state.gameId;
    const detail = state.detail;
    if (!isActive(context) || !gameId || !detail) return;
    const next = !detail.wishlisted;
    dispatch({ type: "wishlist-changed", wishlisted: next });
    try {
      await client.setWishlist(gameId, next, context.signal);
    } catch (error) {
      if (!isFresh(context, gameId) || isUserCancellation(error)) return;
      dispatch({ type: "wishlist-changed", wishlisted: !next });
      showTransientStatus(
        requestErrorMessage(error, t("detail.wishlist.failed")),
      );
    }
  };

  /**
   * Favourites, not a wishlist. The library is what you already own, so
   * "wishlist" never described what this button did. The stored flag keeps its
   * original name for now — renaming a persisted field is a migration, not a
   * label change — but nothing user-facing says "wishlist" any more.
   */
  const renderFavouriteButton = (detail: GameDetailViewModel): HTMLElement => {
    const button = element("button", "gd-button gd-wishlist");
    button.type = "button";
    button.dataset.focusKey = "wishlist";
    button.classList.toggle("gd-wishlist--active", detail.wishlisted);
    button.setAttribute("aria-pressed", String(detail.wishlisted));
    button.setAttribute(
      "aria-label",
      detail.wishlisted
        ? t("detail.wishlist.remove", { title: detail.title })
        : t("detail.wishlist.add", { title: detail.title }),
    );
    // Icon only: the label lives in aria-label and the title.
    button.append(iconElement(detail.wishlisted ? "heart-filled" : "heart"));
    button.addEventListener("click", () => void handleWishlist());
    return button;
  };

  const closeMoreMenu = (button: HTMLElement, menu: HTMLElement): void => {
    menu.hidden = true;
    button.setAttribute("aria-expanded", "false");
    moreMenuCleanup?.();
    moreMenuCleanup = null;
  };

  const openMoreMenu = (button: HTMLElement, menu: HTMLElement): void => {
    moreMenuCleanup?.();
    menu.hidden = false;
    button.setAttribute("aria-expanded", "true");
    const onDocClick = (event: MouseEvent): void => {
      if (!menu.contains(event.target as Node) && event.target !== button) {
        closeMoreMenu(button, menu);
      }
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        // Closing the menu is what the key was for, not leaving the page too.
        event.preventDefault();
        closeMoreMenu(button, menu);
        button.focus();
      }
    };
    // Deferred so the opening click itself does not immediately close it.
    const timer = setTimeout(
      () => document.addEventListener("click", onDocClick),
      0,
    );
    document.addEventListener("keydown", onKey);
    moreMenuCleanup = () => {
      clearTimeout(timer);
      document.removeEventListener("click", onDocClick);
      document.removeEventListener("keydown", onKey);
    };
    menu.querySelector<HTMLElement>("[role='menuitem']")?.focus();
  };

  /**
   * The "…" control opens a small actions menu — refetch cover/hero art (the
   * same search an import runs) and remove the game from the library. The menu
   * is toggled directly on the DOM so opening it never repaints the page.
   */
  const renderMoreButton = (detail: GameDetailViewModel): HTMLElement => {
    const wrap = element("div", "gd-more-wrap");
    const button = element("button", "gd-button gd-button--ghost gd-more");
    button.type = "button";
    button.dataset.focusKey = "more-actions";
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-expanded", "false");
    button.setAttribute("aria-label", t("detail.more.label", { title: detail.title }));
    button.append(iconElement("more"));

    const menu = element("div", "gd-menu");
    menu.setAttribute("role", "menu");
    menu.hidden = true;

    const item = (
      focusKey: string,
      iconName: Parameters<typeof icon>[0],
      label: string,
      run: () => void,
      danger = false,
    ): HTMLElement => {
      const entry = element(
        "button",
        `gd-menu__item${danger ? " gd-menu__item--danger" : ""}`,
      );
      entry.type = "button";
      entry.dataset.focusKey = focusKey;
      entry.setAttribute("role", "menuitem");
      entry.append(
        iconElement(iconName),
        element("span", "gd-menu__label", label),
      );
      entry.addEventListener("click", () => {
        closeMoreMenu(button, menu);
        run();
      });
      return entry;
    };

    const remove = element("button", "gd-menu__item gd-menu__item--danger");
    remove.type = "button";
    remove.dataset.focusKey = "menu-remove";
    remove.setAttribute("role", "menuitem");
    const removeLabel = element(
      "span",
      "gd-menu__label",
      t("detail.menu.remove"),
    );
    remove.append(iconElement("close"), removeLabel);
    let removeArmed = false;
    let uninstallArmed = false;
    let resetUninstall = (): void => {};
    remove.addEventListener("click", () => {
      if (!removeArmed) {
        removeArmed = true;
        remove.classList.add("gd-menu__item--armed");
        removeLabel.textContent = t("detail.menu.confirmRemove");
        return;
      }
      closeMoreMenu(button, menu);
      void handleRemoveGame();
    });

    menu.append(
      item(
        "menu-wallpaper",
        "background",
        t("detail.menu.changeWallpaper"),
        openWallpaperSearch,
      ),
      // "Search cover & images" is deliberately gone: it downloaded one picture
      // and used it as cover, landscape and background at once, which is how
      // games ended up wearing each other's art. "Reset the covers" refills the
      // three roles from their own sources instead.
      item(
        "menu-artwork",
        "refresh",
        t("detail.menu.resetCovers"),
        () => void handleResetArtwork(),
      ),
      // Hidden, not removed: the game stays in the catalog with its artwork and
      // play time, it simply stops appearing in the library.
      item("menu-hide", "close", t("detail.menu.hide"), () => void handleHideGame()),
      remove,
    );
    // Only a store that can actually be asked to remove the files gets the
    // entry, and only when there is something installed to remove.
    const canUninstallSteamPc =
      detail.source === "steam" &&
      detail.installState === "installed" &&
      steamPcInstallClient() !== null;
    if ((detail.source === "epic" && detail.installState === "installed") || canUninstallSteamPc) {
      // This really does delete the game's files, so it arms first — the same
      // two-step the library removal uses, for the same reason.
      const uninstall = element("button", "gd-menu__item gd-menu__item--danger");
      uninstall.type = "button";
      uninstall.dataset.focusKey = "menu-uninstall";
      uninstall.setAttribute("role", "menuitem");
      const uninstallLabel = element("span", "gd-menu__label", t("detail.menu.uninstall"));
      uninstall.append(iconElement("close"), uninstallLabel);
      uninstall.addEventListener("click", () => {
        if (!uninstallArmed) {
          uninstallArmed = true;
          uninstall.classList.add("gd-menu__item--armed");
          uninstallLabel.textContent = t("detail.menu.deleteFiles");
          return;
        }
        closeMoreMenu(button, menu);
        void handleUninstall();
      });
      menu.insertBefore(uninstall, remove);
      resetUninstall = () => {
        uninstallArmed = false;
        uninstall.classList.remove("gd-menu__item--armed");
        uninstallLabel.textContent = t("detail.menu.uninstall");
      };
    }

    // Re-opening the menu starts the removal over: an armed danger action must
    // not survive out of sight.
    button.addEventListener("click", () => {
      removeArmed = false;
      remove.classList.remove("gd-menu__item--armed");
      removeLabel.textContent = t("detail.menu.remove");
      resetUninstall();
    });

    button.addEventListener("click", (event) => {
      event.stopPropagation();
      if (menu.hidden) openMoreMenu(button, menu);
      else closeMoreMenu(button, menu);
    });

    wrap.append(button, menu);
    return wrap;
  };

  /**
   * One trailer in the hero frame. Never autoplays: the user starts it, with
   * the browser's own controls to pause, seek and unmute.
   */
  const renderHeroVideo = (
    frame: HTMLElement,
    video: {
      src: string;
      poster?: string;
      title: string;
      label: string;
      onError?: () => void;
    },
  ): HTMLElement => {
    // The same trailer survives a repaint: its element is moved, not rebuilt.
    if (heroPlayer?.src === video.src) {
      frame.append(heroPlayer.player, heroPlayer.play);
      return frame;
    }
    stopHeroPlayer();
    const player = document.createElement("video");
    player.className = "gd-hero__video";
    player.controls = true;
    player.preload = "auto";
    player.playsInline = true;
    // Chosen by a click, it plays with sound; started by the page, it follows
    // the Settings choice. If the WebView refuses to start it with sound, it
    // starts muted rather than not at all (below).
    player.muted = storeSelection?.auto === true && !(options.trailerSound?.() ?? true);
    player.autoplay = true;
    player.src = video.src;
    if (video.poster) player.poster = video.poster;
    player.setAttribute("aria-label", video.label);
    if (video.onError) player.addEventListener("error", video.onError);
    const play = element("button", "gd-hero__play");
    play.type = "button";
    play.dataset.focusKey = "hero-play";
    play.setAttribute("aria-label", t("detail.hero.play", { title: video.title }));
    play.append(iconElement("play"));
    // The big button is only there while nothing plays.
    play.hidden = true;
    play.addEventListener("click", () => {
      void player.play().catch(() => {
        play.hidden = false;
      });
    });
    player.addEventListener("playing", () => {
      play.hidden = true;
    });
    player.addEventListener("pause", () => {
      play.hidden = false;
    });
    player.addEventListener("ended", () => {
      play.hidden = false;
    });
    void player.play()?.catch(() => {
      if (player.muted) {
        play.hidden = false;
        return;
      }
      player.muted = true;
      void player.play()?.catch(() => {
        play.hidden = false;
      });
    });
    heroPlayer = { src: video.src, player, play };
    frame.append(player, play);
    return frame;
  };

  const renderHeroMedia = (detail: GameDetailViewModel): HTMLElement => {
    const frame = element("div", "gd-hero__media");
    const movie =
      storeSelection?.kind === "movie"
        ? storeMedia.movies[storeSelection.index]
        : undefined;
    const movieSource = movie ? storeMovieSource(movie) : null;
    if (movie && movieSource) {
      return renderHeroVideo(frame, {
        src: movieSource,
        poster: movie.thumbUrl,
        title: movie.title,
        label: t("detail.hero.videoFor", { video: movie.title, title: detail.title }),
        // A file the WebView cannot decode (HLS outside WebKit) must not leave
        // a dead player on the hero.
        onError: () => {
          storeSelection = null;
          showTransientStatus(t("detail.trailer.failed"));
        },
      });
    }
    const preview = previewedMedia(state);
    if (!storeSelection && preview && preview.kind === "video") {
      return renderHeroVideo(frame, {
        src: preview.previewUrl,
        poster: preview.posterUrl,
        title: preview.title,
        label: t("detail.hero.trailerFor", {
          video: preview.title,
          title: detail.title,
        }),
      });
    }
    // The shared ground, under the picture: what stands when it has none yet,
    // the same one the Library's scene shows.
    const ground = element("div", "gd-hero__ground art-ground");
    frame.append(ground);
    const image = element("img", "gd-hero__image");
    image.decoding = "async";
    image.setAttribute("aria-hidden", "true");
    // A screenshot picked from the rail wins; then a background the user is
    // previewing or has applied; with none chosen, the hero cycles the game's
    // store screenshots on its own.
    const picked =
      storeSelection?.kind === "screenshot"
        ? storeMedia.screenshots[storeSelection.index]
        : undefined;
    attachImage(
      frame,
      image,
      picked?.fullUrl ?? heroSlideshowUrl() ?? heroImageUrl(state),
      "gd-hero__media--missing",
    );
    frame.append(image);
    return frame;
  };

  /**
   * The auto-cycling hero picture: the game's store screenshots. It only runs
   * when the user has not singled something out — a rail tile, or previewing or
   * applying a wallpaper, is an explicit choice, and rotating away from it a
   * second later would undo their intent.
   */
  const heroSlideshowUrl = (): string | null => {
    if (storeSelection || state.previewMediaId || state.appliedMediaId)
      return null;
    const shots = storeMedia.screenshots;
    if (shots.length < 2) return null;
    return shots[heroSlide % shots.length]?.fullUrl ?? null;
  };

  const startHeroSlideshow = (): void => {
    stopHeroSlideshow();
    heroTimer = window.setInterval(() => {
      // Re-render only while the slideshow is actually what paints the hero,
      // so a chosen wallpaper never gets repainted underneath the user.
      if (heroSlideshowUrl() === null) return;
      heroSlide += 1;
      render();
    }, HERO_SLIDE_MS);
  };

  const stopHeroSlideshow = (): void => {
    if (heroTimer !== null) {
      window.clearInterval(heroTimer);
      heroTimer = null;
    }
  };

  /**
   * The vertical rail overlapping the hero's top-right: what the game's store
   * page shows, trailers first and then screenshots, scrolled rather than
   * paged. It is not the wallpaper picker — chosen backgrounds are managed from
   * the "…" menu — so a game the store knows nothing about has no rail.
   */
  const renderGalleryRail = (): HTMLElement | null => {
    const { movies, screenshots } = storeMedia;
    if (movies.length + screenshots.length === 0) return null;

    const rail = element("aside", "gd-gallery");
    rail.dataset.scrollKey = "gallery";
    rail.setAttribute("aria-label", t("detail.gallery.label"));
    const track = element("div", "gd-gallery__track");
    track.dataset.scrollKey = "gallery-track";
    track.setAttribute("role", "group");
    track.setAttribute("aria-label", t("detail.gallery.media"));
    movies.forEach((movie, index) =>
      track.append(
        renderGalleryTile({
          kind: "movie",
          index,
          label: t("detail.gallery.trailer", { title: movie.title }),
          imageUrl: movie.thumbUrl,
        }),
      ),
    );
    screenshots.forEach((shot, index) =>
      track.append(
        renderGalleryTile({
          kind: "screenshot",
          index,
          label: t("detail.gallery.screenshot", { index: index + 1 }),
          imageUrl: shot.thumbUrl,
        }),
      ),
    );
    rail.append(track);
    return rail;
  };

  /** One tile in the hero rail: shows its trailer or screenshot in the hero. */
  const renderGalleryTile = (item: {
    kind: "movie" | "screenshot";
    index: number;
    label: string;
    imageUrl: string;
  }): HTMLElement => {
    const selected =
      storeSelection?.kind === item.kind && storeSelection.index === item.index;
    const tile = element("button", "gd-gallery__tile");
    tile.type = "button";
    tile.dataset.focusKey = `store-${item.kind}-${item.index}`;
    tile.dataset.mediaKind = item.kind === "movie" ? "video" : "screenshot";
    tile.classList.toggle("gd-gallery__tile--selected", selected);
    tile.setAttribute("aria-label", item.label);
    tile.setAttribute("aria-pressed", String(selected));
    const image = element("img", "gd-gallery__tile-image");
    image.loading = "lazy";
    image.decoding = "async";
    attachImage(tile, image, item.imageUrl, "gd-gallery__tile--missing");
    tile.append(image);
    if (item.kind === "movie") {
      const play = element("span", "gd-gallery__play");
      play.setAttribute("aria-hidden", "true");
      play.append(iconElement("play"));
      tile.append(play);
    }
    // Choosing the tile that is already showing lets the slideshow resume.
    tile.addEventListener("click", () => {
      storeSelection = selected ? null : { kind: item.kind, index: item.index };
      if (!storeSelection || storeSelection.kind !== "movie") stopHeroPlayer();
      else if (heroPlayer) stopHeroPlayer();
      render();
    });
    // Walking the rail with the arrows or a pad shows each tile as it is
    // reached, like a store's media strip: no confirm press. A mouse focus is
    // left to the click above, and reaching the tile already shown does
    // nothing — the repaint puts focus back on it, which must not loop.
    tile.addEventListener("focus", () => {
      // Spatial navigation marks the tile right after focusing it, so the
      // question is asked once the move that focused it has finished.
      queueMicrotask(() => {
        if (!tile.isConnected || document.activeElement !== tile) return;
        if (!isKeyboardFocus(tile)) return;
        if (storeSelection?.kind === item.kind && storeSelection.index === item.index) return;
        stopHeroPlayer();
        storeSelection = { kind: item.kind, index: item.index };
        render();
      });
    });
    return tile;
  };

  interface WallpaperSlide {
    id: string;
    title: string;
    url: string;
    candidate: boolean;
    /** The row it was ticked in, which is also the card slot it fills. */
    category: WallpaperCategory;
    /** Pixel size, when known, for the quality badge. */
    width?: number;
    height?: number;
  }

  /** The candidates one row shows, in the order they were fetched. */
  const categorySlides = (category: WallpaperCategory): WallpaperSlide[] => {
    const slides: WallpaperSlide[] = state.wallpaperSearch.categories[
      category
    ].candidates.map((candidate) => ({
      id: candidate.id,
      title: candidate.title,
      url: candidate.thumbnailUrl,
      candidate: true,
      category,
      width: candidate.width,
      height: candidate.height,
    }));
    // Saved wallpapers join the Background row and no other — but only the ones
    // that were picked as a background. Every picked image is stored with the
    // `wallpaper` kind, so a logo or a cover chosen earlier would otherwise be
    // offered here as if it were a background.
    if (category === "background") {
      for (const item of backgroundMedia(state.media)) {
        slides.push({
          id: item.id,
          title: item.title,
          url: item.posterUrl ?? item.previewUrl,
          candidate: false,
          category: "background",
          width: item.width,
          height: item.height,
        });
      }
    }
    return slides;
  };

  /** Every tile the dialog can show, used to resolve a ticked id back to it. */
  const allWallpaperSlides = (): WallpaperSlide[] =>
    WALLPAPER_CATEGORIES.flatMap((category) => categorySlides(category));

  /** One tick-selectable wallpaper tile; its shape comes from its row. */
  const renderWallpaperTile = (slide: WallpaperSlide): HTMLElement => {
    const tile = element("button", "gd-wallgrid__tile");
    tile.type = "button";
    tile.dataset.focusKey = `wall-${slide.id}`;
    const picked = wallpaperSelection.has(slide.id);
    tile.classList.toggle("gd-wallgrid__tile--selected", picked);
    tile.classList.toggle(
      "gd-wallgrid__tile--current",
      slide.id === state.appliedMediaId,
    );
    tile.setAttribute("aria-pressed", String(picked));
    tile.setAttribute("aria-label", slide.title);
    const image = element("img", "gd-wallgrid__image");
    image.loading = "lazy";
    image.decoding = "async";
    // A candidate that will not load is not a candidate. Several of the Steam
    // rows lead with assets a publisher may never have uploaded
    // (`capsule_616x353`, `page_bg_raw`), so the first tiles of the landscape
    // and background rows were often dead links offered as choices.
    image.addEventListener("error", () => tile.remove());
    attachImage(tile, image, slide.url, "gd-wallgrid__tile--missing");
    const check = element("span", "gd-wallgrid__check");
    check.setAttribute("aria-hidden", "true");
    check.append(iconElement("check"));
    tile.append(image, check);
    // The size the source reported, so a 4K picture can be told from a 720p one
    // without opening it. No badge when nothing measured it.
    const quality = imageQualityLabel(slide.width, slide.height, slide.category);
    if (quality) {
      const badge = element("span", "gd-wallgrid__quality", quality);
      badge.setAttribute("aria-hidden", "true");
      tile.append(badge);
      tile.title = `${slide.title} · ${quality}`;
    }
    tile.addEventListener("click", () => {
      // One pick per row, because a row *is* a slot. Ticking a second image in
      // the same row queued both and the page applied them in turn, so the card
      // ended up wearing whichever download finished last. Picking across rows
      // is still how the three slots are filled in one pass.
      const wasPicked = wallpaperSelection.has(slide.id);
      for (const sibling of categorySlides(slide.category)) {
        wallpaperSelection.delete(sibling.id);
      }
      if (!wasPicked) wallpaperSelection.add(slide.id);
      render();
    });
    return tile;
  };

  /**
   * A row's own busy / empty / error line. It lives inside the row so one
   * failing category never blanks the ones beside it — which matters more now
   * that a row is fed by six sources at once and any of them may be down.
   */
  const renderWallpaperRowStatus = (
    category: WallpaperCategory,
    tiles: number,
  ): HTMLElement | null => {
    const row = state.wallpaperSearch.categories[category];
    if (row.busy) {
      const busy = element(
        "p",
        "gd-wallrow__status gd-search__status",
        t("detail.search.searching"),
      );
      busy.setAttribute("role", "status");
      return busy;
    }
    if (row.phase === "error") {
      const error = element(
        "p",
        "gd-wallrow__status gd-search__notice gd-search__notice--error",
        row.message || t("detail.search.failed"),
      );
      error.setAttribute("role", "alert");
      return error;
    }
    if (row.phase === "ready" && tiles === 0) {
      // The backend's own message is the useful one when a row comes back
      // empty: for a 4K-only row it is usually "add a SteamGridDB key", which
      // "try another query" would talk straight over.
      return element(
        "p",
        "gd-wallrow__status gd-search__notice",
        row.message ||
          t("detail.search.nothing", {
            category: wallpaperCategoryMeta(category).label.toLowerCase(),
          }),
      );
    }
    return null;
  };

  /** The shape filters. The lit one narrows the dialog to its row alone. */
  const renderWallpaperChips = (
    focus: WallpaperCategory | null,
  ): HTMLElement => {
    const chips = element("div", "gd-chips");
    chips.setAttribute("role", "group");
    chips.setAttribute("aria-label", t("detail.wall.filterLabel"));
    for (const category of WALLPAPER_CATEGORIES) {
      const meta = wallpaperCategoryMeta(category);
      const active = focus === category;
      const chip = element("button", "gd-chip");
      chip.type = "button";
      chip.dataset.focusKey = `wallpaper-chip-${category}`;
      chip.dataset.category = category;
      chip.classList.toggle("gd-chip--active", active);
      chip.setAttribute("aria-pressed", String(active));
      const check = element("span", "gd-chip__check");
      check.setAttribute("aria-hidden", "true");
      check.append(iconElement("check"));
      chip.append(
        iconElement(meta.icon, "gd-chip__icon"),
        element("span", "gd-chip__label", meta.label),
        check,
      );
      // Clicking the lit chip clears the filter and brings every row back.
      chip.addEventListener("click", () =>
        setWallpaperFocus(active ? null : category),
      );
      chips.append(chip);
    }
    return chips;
  };

  /**
   * One category section: a titled header, then every tile that row holds in a
   * scroller shaped for it.
   *
   * The card shapes scroll sideways and the background scrolls down, which is
   * what puts them in different columns: a 2:3 cover and a 3:1 hero cannot
   * share a rail without one of them being tiny, and a full-bleed background is
   * worth showing large enough to actually judge. There is no "see all" and no
   * five-tile cap any more — a scroller already holds everything, so a control
   * that only revealed the sixth tile had nothing left to do.
   */
  const renderWallpaperRow = (
    category: WallpaperCategory,
    focus: WallpaperCategory | null,
  ): HTMLElement => {
    const meta = wallpaperCategoryMeta(category);
    const row = state.wallpaperSearch.categories[category];
    const slides = categorySlides(category);

    const section = element("section", "gd-wallrow");
    section.dataset.category = category;
    section.classList.toggle("gd-wallrow--expanded", focus === category);

    const header = element("div", "gd-wallrow__header");
    const title = element("h3", "gd-wallrow__title", meta.label);
    title.id = `gd-wallrow-${category}`;
    header.append(iconElement(meta.icon, "gd-wallrow__icon"), title);
    if (category === "background") {
      const only4k = state.wallpaperSearch.backgroundOnly4k;
      const toggle = element("button", "gd-wallrow__toggle", t("detail.wall.fourK"));
      toggle.type = "button";
      toggle.dataset.focusKey = "wallpaper-background-4k";
      toggle.classList.toggle("gd-wallrow__toggle--on", only4k);
      toggle.setAttribute("aria-pressed", String(only4k));
      toggle.disabled = row.busy;
      toggle.addEventListener("click", toggleBackgroundOnly4k);
      header.append(toggle);
    }
    // Paging is the one control a scroller cannot replace: the tiles it would
    // reveal have not been fetched yet.
    if (row.phase === "ready" && row.hasMore && !row.busy) {
      const more = element("button", "gd-wallrow__more", t("detail.wall.searchMore"));
      more.type = "button";
      more.dataset.focusKey = `wallpaper-more-${category}`;
      more.addEventListener(
        "click",
        () => void handleWallpaperSearch(category, true),
      );
      header.append(more);
    }
    section.append(header);

    const grid = element("div", "gd-wallgrid");
    grid.dataset.category = category;
    grid.dataset.scrollKey = `wallgrid-${category}`;
    grid.setAttribute("role", "group");
    grid.setAttribute("aria-labelledby", title.id);
    for (const slide of slides) grid.append(renderWallpaperTile(slide));
    // Placeholders only while a row is still waiting on its first answer, so
    // the column holds its size instead of snapping open as requests land.
    if (row.busy && slides.length === 0) {
      for (let slot = 0; slot < WALLPAPER_ROW_TILES; slot += 1) {
        const ghost = element("div", "gd-wallgrid__ghost");
        ghost.setAttribute("aria-hidden", "true");
        grid.append(ghost);
      }
    }
    section.append(grid);

    const status = renderWallpaperRowStatus(category, slides.length);
    if (status) section.append(status);
    return section;
  };

  /**
   * Which column a row lives in. The two card shapes and the wordmark are drawn
   * small and read as a strip; the background is the one image that fills a
   * screen, so it gets a column of its own where a tile can be big enough to
   * choose between.
   */
  const WALLPAPER_COLUMN: Record<WallpaperCategory, "cards" | "feed"> = {
    cover: "cards",
    landscape: "cards",
    logo: "cards",
    background: "feed",
  };

  const renderWallpaperModal = (): HTMLElement | null => {
    const search = state.wallpaperSearch;
    if (!search.open) return null;
    const modal = element("section", "gd-modal");
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    modal.setAttribute("aria-label", t("detail.wall.dialog"));

    const backdrop = element("div", "gd-modal__backdrop");
    backdrop.addEventListener("click", closeWallpaperSearch);

    const dialog = element(
      "div",
      "gd-modal__dialog gd-modal__dialog--wallpapers",
    );
    dialog.dataset.scrollKey = "wallpaper-dialog";

    // The header is the whole set of controls: which shape to look at, and what
    // to look for. There is no source picker — every provider is asked at once,
    // so choosing one was a question with no good answer.
    const header = element("header", "gd-wallhead");
    header.append(renderWallpaperChips(search.focus));

    const form = element("form", "gd-wallhead__search");
    form.setAttribute("role", "search");
    const input = element("input", "gd-search__input") as HTMLInputElement;
    input.type = "text";
    input.placeholder = t("detail.wall.placeholder");
    input.dataset.focusKey = "wallpaper-search-input";
    input.value = search.query;
    input.setAttribute("aria-label", t("detail.wall.queryLabel"));
    input.addEventListener("input", () =>
      dispatch(
        { type: "wallpaper-search-query-changed", query: input.value },
        false,
      ),
    );
    const anyRowBusy = WALLPAPER_CATEGORIES.some(
      (category) => search.categories[category].busy,
    );
    const submit = element("button", "gd-wallhead__submit");
    submit.type = "submit";
    submit.dataset.focusKey = "wallpaper-search-button";
    submit.setAttribute("aria-label", t("detail.wall.searchButton"));
    submit.disabled = anyRowBusy || !search.query.trim();
    submit.append(iconElement("search"));
    form.append(input, submit);
    form.addEventListener("submit", (event) => {
      event.preventDefault();
      runWallpaperSearches();
    });
    header.append(form);

    const close = element("button", "gd-modal__close");
    close.type = "button";
    close.dataset.focusKey = "wallpaper-modal-close";
    close.setAttribute("aria-label", t("detail.wall.closeLabel"));
    close.append(iconElement("close"));
    close.addEventListener("click", closeWallpaperSearch);
    header.append(close);
    dialog.append(header);

    // Two columns: the card shapes stack on the left as sideways rails, the
    // background runs down the right. A chip collapses this to the one row it
    // names, which then takes the full width.
    const panes = element("div", "gd-wallpanes");
    panes.classList.toggle("gd-wallpanes--single", search.focus !== null);
    const cards = element("div", "gd-wallpanes__cards");
    cards.dataset.scrollKey = "wallpanes-cards";
    const feed = element("div", "gd-wallpanes__feed");
    for (const category of WALLPAPER_CATEGORIES) {
      if (search.focus && search.focus !== category) continue;
      const row = renderWallpaperRow(category, search.focus);
      (WALLPAPER_COLUMN[category] === "feed" ? feed : cards).append(row);
    }
    if (cards.childElementCount) panes.append(cards);
    if (feed.childElementCount) panes.append(feed);
    dialog.append(panes);

    if (state.mediaBusy) {
      const busy = element("p", "gd-search__status", t("detail.wall.saving"));
      busy.setAttribute("role", "status");
      dialog.append(busy);
    }

    if (state.mediaError) {
      const error = element("p", "gd-modal__error", state.mediaError);
      error.setAttribute("role", "alert");
      dialog.append(error);
    }

    const picks = wallpaperSelection.size;

    // No "Apply as" picker: the row a tile was ticked in already says which
    // slot it fills, so one pick per row applies all of them in a single go.
    const actions = element("div", "gd-modal__actions");
    const apply = element(
      "button",
      "gd-button gd-button--primary gd-modal__use",
      picks > 1
        ? t("detail.wall.applyMany", { count: picks })
        : t("detail.wall.applyOne"),
    );
    apply.type = "button";
    apply.dataset.focusKey = "wallpaper-apply";
    apply.disabled = picks === 0 || state.mediaBusy;
    apply.addEventListener("click", () => void handleApplySelection());
    actions.append(apply);
    dialog.append(actions);

    // Escape closes the dialog; Tab stays inside it.
    dialog.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        closeWallpaperSearch();
        return;
      }
      if (event.key === "Tab") {
        const focusable = dialog.querySelectorAll<HTMLElement>(
          "button, select, input, [href], [tabindex]:not([tabindex='-1'])",
        );
        if (focusable.length === 0) return;
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault();
          last.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault();
          first.focus();
        }
      }
    });

    modal.append(backdrop, dialog);
    return modal;
  };

  const renderHero = (detail: GameDetailViewModel): HTMLElement => {
    const hero = element("section", "gd-hero");
    // The back control and media rail float over the art, matching the
    // reference; the copy column is inset to the shared left margin.
    hero.append(renderBackButton());
    const rail = renderGalleryRail();
    if (rail) hero.append(rail);
    const copy = element("div", "gd-hero__copy");
    const title = element("h1", "gd-hero__title", detail.title);
    title.id = "gd-hero-title";
    copy.append(title);
    // The wordmark replaces the text only once it has decoded: the h1 keeps
    // the accessible name and stands whenever there is no logo or it fails.
    if (detail.logoUrl) {
      const source = detail.logoUrl;
      void prepareLogo(source).then((logo) => {
        if (!logo || !title.isConnected) return;
        const image = document.createElement("img");
        image.className = "gd-hero__logo";
        image.alt = "";
        image.decoding = "async";
        image.src = logo.src;
        applyLogoFit(image, logo);
        title.replaceChildren(image);
        title.classList.add("has-logo");
        title.setAttribute("aria-label", detail.title);
      });
    }
    // No summary here: "About this game" carries it a few hundred pixels below,
    // and printing it twice cost the hero the height its actions needed.
    const actions = element("div", "gd-hero__actions");
    const quickyInstall = renderQuickyInstall(detail);
    // A store game's band is shops first; every pill (Play / shops, Quicky,
    // Favourite, More) shares one left-aligned flex row that wraps cleanly.
    const shops = detail.primaryAction === "view-offer";
    actions.append(
      ...(shops
        ? renderOfferButtons(detail)
        : [renderPrimaryActionGroup(detail)]),
      ...(quickyInstall ? [quickyInstall] : []),
      renderFavouriteButton(detail),
      renderMoreButton(detail),
    );
    copy.append(actions);
    const stats = buildStatFacts(detail);
    if (stats.length > 0) copy.append(renderFactList("gd-stats", stats, false));
    hero.append(copy);
    return hero;
  };

  const renderAbout = (detail: GameDetailViewModel): HTMLElement => {
    // No heading of its own: it reads as the start of Game info.
    const section = element("div", "gd-about");
    const body = element("div", "gd-about__body");
    body.classList.toggle("gd-about__body--clamped", !state.aboutExpanded);
    for (const paragraph of detail.about
      .split(/\n+/)
      .filter((line) => line.trim())) {
      body.append(element("p", "gd-about__paragraph", paragraph));
    }
    section.append(body);
    if (shouldOfferAboutToggle(detail.about)) {
      const toggle = element(
        "button",
        "gd-about__toggle",
        state.aboutExpanded ? t("detail.about.less") : t("detail.about.more"),
      );
      toggle.type = "button";
      toggle.dataset.focusKey = "about-toggle";
      toggle.setAttribute("aria-expanded", String(state.aboutExpanded));
      toggle.append(iconElement("chevron-down"));
      toggle.addEventListener("click", () =>
        dispatch({ type: "about-toggled" }),
      );
      section.append(toggle);
    }
    return section;
  };

  /** Maps a supported platform to its brand glyph for the Game info row. */
  const platformIcon = (
    platform: GameSummary["supportedPlatforms"][number],
  ): Parameters<typeof icon>[0] =>
    platform === "windows"
      ? "windows"
      : platform === "macos" || platform === "ios"
        ? "monitor"
        : "monitor";

  const renderGameInfo = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-info");
    section.append(element("h2", "gd-panel__title", t("detail.info.title")));
    if (shouldRenderSection(detail, "about")) section.append(renderAbout(detail));
    const list = element("dl", "gd-info__list");
    // Store comes first and is always known: a game Orivo can show came from
    // somewhere. Without it this panel vanished entirely for any title whose
    // provider publishes no developer, publisher, date, genre or platform —
    // which is most of a Microsoft Store or local library.
    const rows: Array<[string, string | null]> = [
      [
        t("detail.fallback.store"),
        sourceBadge(detail.source)?.label ?? sentenceCase(hostDeviceLabel()),
      ],
      [t("detail.info.developer"), detail.developer],
      [t("detail.info.publisher"), detail.publisher],
      [
        t("detail.info.releaseDate"),
        detail.releaseDate ? formatReleaseDate(detail.releaseDate) : null,
      ],
      [t("detail.info.genre"), detail.genres.length > 0 ? detail.genres.join(", ") : null],
    ];
    // A missing fact is not drawn: no label and no dash. Only what is known.
    for (const [label, value] of rows) {
      if (!value) continue;
      list.append(
        element("dt", "gd-info__term", label),
        element("dd", "gd-info__value", value),
      );
    }
    // Platform renders as brand glyphs, matching the reference's Windows mark.
    if (detail.supportedPlatforms.length > 0) {
      list.append(element("dt", "gd-info__term", t("detail.info.platform")));
      const value = element("dd", "gd-info__value gd-info__value--icons");
      for (const platform of detail.supportedPlatforms) {
        const glyph = iconElement(platformIcon(platform), "gd-info__platform");
        glyph.setAttribute("title", platformLabels(detail).join(", "));
        value.append(glyph);
      }
      list.append(value);
    }
    const compat =
      (compatibilityGameId === detail.id ? resolvedCompatibility : null) ??
      detail.compatibility ??
      null;
    if (compat) {
      list.append(element("dt", "gd-info__term", t("detail.info.compatibility")));
      const value = element("dd", "gd-info__value gd-info__value--compat");
      const tooltip = formatCompatibilityTooltip(compat);
      const entries =
        compat.source === "switch-emulators" && compat.methods && compat.methods.length > 0
          ? compat.methods
          : [{ method: compat.method, rating: compat.rating }];
      const pillsWrap = element("span", "gd-compat-pills");
      for (const entry of entries) {
        const pill = element(
          "span",
          `gd-compat-pill gd-compat-pill--${entry.rating}`,
        );
        pill.dataset.compatRating = entry.rating;
        pill.dataset.compatMethod = entry.method;
        const label =
          compat.source === "switch-emulators"
            ? formatCompatibilityMethodBadge(entry.rating, entry.method)
            : formatCompatibilityBadge(compat);
        pill.title = tooltip;
        pill.setAttribute(
          "aria-label",
          t("compat.aria", { summary: entries.length > 1 ? label : tooltip }),
        );
        const dot = element("span", "gd-compat-pill__dot");
        dot.setAttribute("aria-hidden", "true");
        pill.append(dot, element("span", "gd-compat-pill__label", label));
        pillsWrap.append(pill);
      }
      value.append(pillsWrap);
      const meta = formatCompatibilityMeta(compat);
      if (meta) {
        const metaNode = element("span", "gd-compat-meta", meta);
        metaNode.title = tooltip;
        value.append(metaNode);
      }
      list.append(value);
    }
    section.append(list);
    return section;
  };

  const renderFeatures = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-features");
    section.append(element("h2", "gd-panel__title", t("detail.features.title")));
    const list = element("ul", "gd-features__list");
    for (const feature of detail.features) {
      const item = element("li", "gd-features__item");
      item.append(
        iconElement(featureIcon(feature)),
        element("span", "gd-features__label", feature),
      );
      list.append(item);
    }
    section.append(list);
    return section;
  };

  const renderAchievements = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-achievements");

    // Header row: the title on the left, the meter in the top-right corner.
    // The panel used to stack title, count, bar and list down a column, which
    // needed more height than a third of the screen has — so most of it was
    // behind a scroll. Everything it says now says itself at once.
    const header = element("div", "gd-achievements__header");
    header.append(element("h2", "gd-panel__title", t("detail.achievements.title")));
    const progress = formatAchievementProgress(detail.achievements);
    if (progress) {
      const gauge = element("div", "gd-achievements__gauge");
      const meter = element("div", "gd-achievements__meter");
      meter.setAttribute("role", "progressbar");
      meter.setAttribute("aria-valuemin", "0");
      meter.setAttribute("aria-valuemax", "100");
      meter.setAttribute("aria-valuenow", String(progress.percent));
      meter.setAttribute(
        "aria-label",
        `${progress.label} (${progress.percent}%)`,
      );
      const fill = element("span", "gd-achievements__fill");
      fill.style.width = `${progress.percent}%`;
      meter.append(fill);
      gauge.append(
        element("span", "gd-achievements__count", progress.label),
        meter,
        element("span", "gd-achievements__percent", `${progress.percent}%`),
      );
      header.append(gauge);
    }
    section.append(header);

    const items = detail.achievements?.items ?? [];
    if (items.length > 0) {
      // Across, not down: a horizontal row of named chips fits the panel's
      // shape, and the panel is wider than it is tall.
      // Capped at what the panel can hold in view. The header already states
      // the full count, so the chips are a sample and never a scroll.
      const list = element("ul", "gd-achievements__list");
      for (const item of items.slice(0, MAX_ACHIEVEMENT_CHIPS)) {
        const chip = element("li", "gd-achievements__chip");
        const glyph = element("span", "gd-icon gd-achievements__glyph");
        glyph.setAttribute("aria-hidden", "true");
        glyph.innerHTML = icon("trophy");
        chip.append(
          glyph,
          element("span", "gd-achievements__name", item.title),
        );
        chip.title = item.title;
        list.append(chip);
      }
      section.append(list);
    } else if (!progress) {
      section.append(emptyNote(t("detail.achievements.empty")));
    }
    return section;
  };

  const renderFriends = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-friends");
    section.append(element("h2", "gd-panel__title", t("detail.friends.title")));
    const list = element("ul", "gd-friends__list");
    const friends = detail.friends ?? [];
    for (const friend of friends.slice(0, 4)) {
      const item = element("li", "gd-friends__item");
      item.title = friend.status
        ? `${friend.name} — ${friend.status}`
        : friend.name;
      const image = element("img", "gd-friends__avatar");
      image.loading = "lazy";
      image.alt = friend.name;
      if (friend.avatarUrl) {
        image.src = friend.avatarUrl;
        image.addEventListener("error", () =>
          item.classList.add("gd-friends__item--missing"),
        );
      } else {
        item.classList.add("gd-friends__item--missing");
      }
      item.append(image);
      list.append(item);
    }
    if (friends.length > 4) {
      const more = element("li", "gd-friends__count", `+${friends.length - 4}`);
      more.setAttribute("aria-label", friends.length - 4 === 1
          ? t("detail.friends.more.one", { count: 1 })
          : t("detail.friends.more.other", { count: friends.length - 4 }));
      list.append(more);
    }
    section.append(friends.length > 0 ? list : emptyNote(t("detail.friends.empty")));
    return section;
  };

  const renderActivity = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-activity");
    section.append(element("h2", "gd-panel__title", t("detail.activity.title")));
    const list = element("ul", "gd-activity__list");
    for (const entry of (detail.activity ?? []).slice(0, 6)) {
      const item = element("li", "gd-activity__item");
      const head = element("div", "gd-activity__head");
      const image = element("img", "gd-activity__avatar");
      image.loading = "lazy";
      image.alt = "";
      if (entry.avatarUrl) {
        image.src = entry.avatarUrl;
        image.addEventListener("error", () =>
          head.classList.add("gd-activity__head--missing"),
        );
      } else {
        head.classList.add("gd-activity__head--missing");
      }
      const copy = element("div", "gd-activity__copy");
      copy.append(element("p", "gd-activity__actor", entry.actorName));
      copy.append(element("p", "gd-activity__summary", entry.summary));
      if (entry.detail)
        copy.append(element("p", "gd-activity__detail", entry.detail));
      head.append(image, copy);
      item.append(head);
      const relative = formatRelativeTime(entry.occurredAt);
      if (relative) item.append(element("p", "gd-activity__time", relative));
      list.append(item);
    }
    section.append(
      list.childElementCount > 0 ? list : emptyNote(t("detail.activity.empty")),
    );
    return section;
  };

  const renderRelatedCard = (game: GameSummary): HTMLElement => {
    const card = element("li", "gd-related__cell");
    const button = element("button", "gd-related__card");
    button.type = "button";
    button.dataset.focusKey = `related-${game.id}`;
    button.dataset.navOpen = game.id;
    button.setAttribute("aria-label", t("detail.related.open", { title: game.title }));
    const frame = element("span", "gd-related__media");
    const image = element("img", "gd-related__cover");
    image.loading = "lazy";
    // The reference's related tiles are landscape art with the title baked in,
    // so the card is the framed image alone — the name lives in the aria-label.
    attachImage(
      frame,
      image,
      game.landscapeUrl || game.coverUrl,
      "gd-related__media--missing",
    );
    frame.append(image);
    button.append(frame);
    button.addEventListener("click", () =>
      options.navigate({ page: "game", gameId: game.id, from: state.from }),
    );
    card.append(button);
    return card;
  };

  const renderRelated = (detail: GameDetailViewModel): HTMLElement => {
    const section = element("section", "gd-panel gd-related");
    section.append(element("h2", "gd-panel__title", t("detail.related.title")));
    const list = element("ul", "gd-related__list");
    for (const game of detail.relatedGames.slice(0, 8))
      list.append(renderRelatedCard(game));
    section.append(
      list.childElementCount > 0 ? list : emptyNote(t("detail.related.empty")),
    );
    return section;
  };

  /**
   * The emulator rows, asked of the host after the page is drawn: hidden until
   * it answers, and left hidden for a game that takes no emulator.
   */
  const renderEmulatorSlot = (detail: GameDetailViewModel): HTMLElement | null => {
    const client = options.emulator;
    if (!client || !showsLibrarySections(detail)) return null;
    const slot = element("section", "gd-panel gd-info gd-emulator");
    slot.hidden = true;
    const gameId = detail.id;
    void client
      .get(gameId)
      .then((view) => {
        if (view && slot.isConnected) {
          renderGameEmulator(slot, gameId, view, client, (message) => options.notify?.(message));
        }
      })
      .catch(() => undefined);
    return slot;
  };

  const renderDetail = (detail: GameDetailViewModel): DocumentFragment => {
    const fragment = document.createDocumentFragment();
    // The art is a page layer, not the hero's: it fills the whole screen behind
    // the band and the panels, so the hero only adds its veil and copy.
    // The veil is a page layer too, so its bottom fade reaches the screen's foot.
    fragment.append(
      renderHeroMedia(detail),
      element("div", "gd-hero__veil"),
      renderHero(detail),
    );

    // One grid, not two stacked rows. The page is a fixed frame now: the hero
    // takes the top band and every panel shares what is left, so a game's
    // information is seen rather than scrolled to. A panel with more than fits
    // scrolls inside its own card.
    const body = element("div", "gd-body");
    // The design's raised zone is two glass cards: Game info + Features share
    // one (split by a hairline), Achievements stands in its own. The summary
    // lives inside Game info, so that card also stands when only it has text.
    const facts = element("div", "gd-infocard gd-infocard--facts");
    if (
      shouldRenderSection(detail, "info") ||
      shouldRenderSection(detail, "about")
    )
      facts.append(renderGameInfo(detail));
    if (shouldRenderSection(detail, "features"))
      facts.append(renderFeatures(detail));
    const emulator = renderEmulatorSlot(detail);
    if (emulator) facts.append(emulator);
    if (facts.childElementCount > 0) body.append(facts);
    // Achievements and the activity feed are the account's record of an owned
    // game. A store game has none, so it gets neither card. For an owned game
    // the cards always stand, empty or not: the page has the same shape for
    // every game, and an empty card says "nothing yet" where a missing one read
    // as a layout that failed to load.
    // An empty section is not drawn at all: no card, no "nothing yet" line.
    if (hasAchievementsContent(detail)) {
      const trophies = element("div", "gd-infocard gd-infocard--achievements");
      trophies.append(renderAchievements(detail));
      body.append(trophies);
    }
    if ((detail.friends ?? []).length > 0) body.append(renderFriends(detail));
    if (showsLibrarySections(detail) && (detail.activity ?? []).length > 0)
      body.append(renderActivity(detail));
    if (detail.relatedGames.length > 0) body.append(renderRelated(detail));
    // Each panel scrolls on its own (`.gd-body > *`). Their classes tell them
    // apart, which stays true when a neighbouring panel appears or goes.
    for (const panel of body.children) {
      if (panel instanceof HTMLElement) {
        panel.dataset.scrollKey = `panel-${panel.className.split(" ").join("-")}`;
      }
    }
    if (body.childElementCount > 0) fragment.append(body);

    const modal = renderWallpaperModal();
    if (modal) fragment.append(modal);
    return fragment;
  };

  const currentFocusKey = (): string | null => {
    const active = document.activeElement;
    return active instanceof HTMLElement && pageRoot?.contains(active)
      ? (active.dataset.focusKey ?? null)
      : null;
  };

  const focusByKey = (focusKey: string | null): void => {
    if (!pageRoot || !focusKey) return;
    const target = [
      ...pageRoot.querySelectorAll<FocusableElement>("[data-focus-key]"),
    ].find((candidate) => candidate.dataset.focusKey === focusKey);
    target?.focus();
  };

  /**
   * The shell host (`.app-page--scroll`) is the scroll container, so scroll
   * position lives there — the page root itself never scrolls. Both nodes are
   * read and written so the page keeps working when it is mounted into a host
   * that does not scroll.
   */
  const readScrollTop = (): number =>
    Math.max(pageRoot?.scrollTop ?? 0, container?.scrollTop ?? 0);

  const writeScrollTop = (value: number): void => {
    if (pageRoot) pageRoot.scrollTop = value;
    if (container) container.scrollTop = value;
  };

  /**
   * The inner scrollers (`data-scroll-key`) are rebuilt with the page, so their
   * offsets are lifted out of the old tree and put back by key on the new one.
   */
  const readInnerScrolls = (): Map<string, { top: number; left: number }> => {
    const offsets = new Map<string, { top: number; left: number }>();
    const nodes = pageRoot?.querySelectorAll<HTMLElement>("[data-scroll-key]");
    for (const node of nodes ?? []) {
      if (node.scrollTop || node.scrollLeft) {
        offsets.set(node.dataset.scrollKey ?? "", {
          top: node.scrollTop,
          left: node.scrollLeft,
        });
      }
    }
    return offsets;
  };

  const writeInnerScrolls = (
    offsets: Map<string, { top: number; left: number }>,
  ): void => {
    if (offsets.size === 0) return;
    const nodes = pageRoot?.querySelectorAll<HTMLElement>("[data-scroll-key]");
    for (const node of nodes ?? []) {
      const offset = offsets.get(node.dataset.scrollKey ?? "");
      if (!offset) continue;
      node.scrollTop = offset.top;
      node.scrollLeft = offset.left;
    }
  };

  /**
   * The page grows out of the store card it was opened from: its frame starts on
   * the card's rectangle and settles where it stands. The frame is the hero when
   * the game loaded, and the notice when it could not, so a failed open still
   * moves. Under reduced motion it simply appears.
   */
  const animateOpenFrom = (origin: OpenOrigin): void => {
    const frame = pageRoot?.querySelector<HTMLElement>(".gd-hero, .gd-notice");
    if (!frame || prefersReducedMotion() || typeof frame.animate !== "function") return;
    const to = frame.getBoundingClientRect();
    if (origin.width <= 0 || to.width <= 0) return;
    const dx = origin.left + origin.width / 2 - (to.left + to.width / 2);
    const dy = origin.top + origin.height / 2 - (to.top + to.height / 2);
    const scale = origin.width / to.width;
    frame.animate(
      [
        { transform: `translate(${dx}px, ${dy}px) scale(${scale})`, opacity: 0.4 },
        { transform: "none", opacity: 1 },
      ],
      { duration: 480, easing: "cubic-bezier(0.2, 0.8, 0.2, 1)" },
    );
  };

  const render = (): void => {
    if (!pageRoot) return;
    // A repaint discards the menu DOM, so drop its document listeners first.
    moreMenuCleanup?.();
    moreMenuCleanup = null;
    const restoreFocusKey = currentFocusKey();
    const scrollTop = readScrollTop();
    const innerScrolls = readInnerScrolls();
    const fragment = document.createDocumentFragment();
    // With a loaded game the back control floats inside the hero; the standalone
    // top bar is only for the loading, error and empty states below.
    if (!state.detail) fragment.append(renderBackBar());
    const status = renderStatus();
    if (status) fragment.append(status);
    if (state.phase === "not-found") {
      fragment.append(
        renderNotice(
          t("detail.notice.notFound.title"),
          t("detail.notice.notFound.copy"),
          false,
        ),
      );
    } else if (!state.detail && state.phase === "error") {
      fragment.append(
        renderNotice(
          t("detail.notice.error.title"),
          state.errorMessage || t("detail.notice.error.fallback"),
          true,
        ),
      );
    } else if (!state.detail && state.phase === "offline") {
      fragment.append(
        renderNotice(
          t("detail.notice.offline.title"),
          t("detail.notice.offline.copy"),
          true,
        ),
      );
    } else if (!state.detail) {
      fragment.append(renderSkeleton());
    } else {
      fragment.append(renderDetail(state.detail));
    }
    // Only a loaded game gets the fixed frame. Loading, error and not-found are
    // short, centred states that would look stranded stretched over a viewport.
    pageRoot.classList.toggle("gd-page--fit", Boolean(state.detail));
    pageRoot.replaceChildren(fragment);
    // The skeleton is no frame to grow from: the origin waits for the hero or the
    // notice that replaces it, so a slow load still moves when it lands.
    const framed =
      Boolean(state.detail) ||
      state.phase === "not-found" ||
      state.phase === "error" ||
      state.phase === "offline";
    if (pendingOpen && framed && state.gameId === pendingOpen.gameId) {
      const origin = pendingOpen;
      pendingOpen = null;
      animateOpenFrom(origin);
    }
    writeScrollTop(scrollTop);
    writeInnerScrolls(innerScrolls);
    // The activity feed alone fades at its foot, and only once it is longer
    // than its card (game-detail-page.css `.gd-panel--overflowing`).
    for (const panel of pageRoot.querySelectorAll<HTMLElement>(".gd-body > .gd-activity")) {
      panel.classList.toggle("gd-panel--overflowing", panel.scrollHeight > panel.clientHeight + 1);
    }
    focusByKey(restoreFocusKey);
  };

  const restorePageState = (): void => {
    if (!pageRoot || !activation?.restoreState) return;
    writeScrollTop(Math.max(0, activation.restoreState.scrollTop));
    focusByKey(activation.restoreState.focusKey);
  };

  const onOnline = (): void => {
    dispatch({ type: "connectivity-changed", online: true });
    if (activation && state.gameId && !state.detail)
      void loadDetail(activation, state.gameId);
  };
  const onOffline = (): void =>
    dispatch({ type: "connectivity-changed", online: false });

  return {
    mount(host) {
      container = host;
      // Exactly one `main` per screen. The shell wrapper is a plain `div`
      // (see the shell comment in app.ts: "each page owns the only <main> on
      // screen"), so this page root is that landmark — never a nested one.
      pageRoot = element("main", "gd-page");
      pageRoot.tabIndex = -1;
      pageRoot.setAttribute("aria-label", t("detail.page.label"));
      container.replaceChildren(pageRoot);
      window.addEventListener("online", onOnline);
      window.addEventListener("offline", onOffline);
      render();
    },
    activate(context) {
      activation = context;
      if (context.route.page !== "game") return;
      heroSlide = 0;
      startHeroSlideshow();
      const gameId = context.route.gameId;
      pendingOpen = takeOpenOrigin(gameId);
      teardownQuicky();
      const controller = createQuikyController(options.quiky ?? createDefaultQuikyClient());
      quiky = controller;
      quikyOff = controller.onChange(onQuickyChange);
      void controller.load(context.signal);
      // Coming back to the same game keeps what the store already gave; a
      // different game must not flash the last one's trailers.
      if (storeMediaGameId !== gameId) {
        storeMedia = { screenshots: [], movies: [] };
        storeMediaGameId = null;
        storeSelection = null;
      }
      if (compatibilityGameId !== gameId) {
        resolvedCompatibility = null;
        compatibilityGameId = null;
      }
      dispatch({
        type: "activate",
        gameId,
        from: context.route.from,
        online: typeof navigator === "undefined" || navigator.onLine,
        restore: context.restoreState,
      });
      requestAnimationFrame(() => {
        if (isActive(context)) restorePageState();
      });
      void resumePendingSave(context, gameId);
      void loadDetail(context, gameId).then(() => {
        if (isActive(context)) restorePageState();
        // Reopening the page mid-download: the catalog snapshot is already
        // stale, so pick the live measurement back up.
        if (
          isFresh(context, gameId) &&
          state.detail?.source === "epic" &&
          state.detail.installState === "installing"
        ) {
          trackEpicInstall(context, gameId);
        }
      });
    },
    deactivate() {
      stopHeroPlayer();
      if (statusTimer) clearTimeout(statusTimer);
      statusTimer = null;
      stopEpicProgress();
      stopHeroSlideshow();
      pendingOpen = null;
      teardownQuicky();
      moreMenuCleanup?.();
      moreMenuCleanup = null;
      const restoreState = toGameDetailRestoreState(
        state,
        readScrollTop(),
        currentFocusKey(),
      );
      activation = null;
      return restoreState;
    },
  };
}
