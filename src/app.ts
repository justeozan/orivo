import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "./host";
import { listen } from "@tauri-apps/api/event";
import type {
  AppRoute,
  PageRestoreState,
  ProviderStatus,
  SettingsSection,
  WallpaperCredentials,
  WallpaperCredentialsUpdate,
} from "./contracts";
import {
  HOST_NAMES,
  blockedRunsOnLabel,
  isBlockedForHost,
  isEpicMacPcInstallable,
  isSteamMacPcInstallable,
} from "./game-detail-model";
import { ambientPalette } from "./ambient-colour";
import { displayTitle } from "./game-title";
import { hostDeviceLabel, stepAsideCopy } from "./host-device";
import { applyLogoFit, prepareLogo, type PreparedLogo } from "./logo-fit";
import { avatarFromFile, avatarSource, cleanName, loadProfile, saveProfile } from "./profile";
import { brandIcon, icon, type IconName } from "./icons";
import { renderQrSvg } from "./qr-svg";
import { catalogCategories, categoryFilterChips, updateBadge, matchesCatalog, pluginCard, pluginCategory, pluginIcon, pluginMoreMenu, pluginPill, type MoreMenuEntry, type PluginCategory } from "./plugin-cards";
import { defaultPluginView, dlss5CardStatus, managedPluginStatus, nxnativeCardStatus, pluginMetaLine, profileCount, wineCardStatus } from "./plugins-model";
import { streamingCardStatus } from "./gamestream-setup-model";
import {
  ALL_GAMES_SEGMENT,
  type BrowseSegment,
  type LibrarySort,
  browseGames,
  browseSegments,
  knownGenre,
  librarySort,
  nextLibrarySort,
  resolveSegment,
} from "./library-browse";
import { sourceMark } from "./source-marks";
import {
  INITIAL_ONBOARDING_VIEW,
  ONBOARDING_SOURCES,
  ONBOARDING_STEPS,
  isOnboardingSource,
  isSameOnboardingView,
  onboardingBack,
  onboardingBackLabel,
  onboardingSignInLine,
  onboardingSourceDescriptor,
  type OnboardingSource,
  type OnboardingView,
} from "./library-onboarding";
import { isTauriRuntime, primeMediaDirectory, resolveMediaUrl, resolveMediaUrlSync } from "./media";
import { prefersReducedMotion, rememberedMotionPreference, rememberMotionPreference } from "./motion";
import { createPhoneDeck } from "./phone-deck";
import { createPhonePageSwipe } from "./phone-page-swipe";
import {
  LANGUAGE_NAMES,
  LANGUAGES,
  rememberLanguagePreference,
  t,
  type LanguagePreference,
  type MessageKey,
} from "./i18n";
import { segmentChoice, segmentedControl, syncSegmented } from "./settings-segmented";
import type { BootSplash } from "./boot-splash";
import {
  createLaunchSplash,
  readLaunchHandoff,
  type LaunchSplashGame,
  type StreamStage,
} from "./launch-splash";
import {
  gameFolderScanMessage,
  readGameFolderScan,
  readGameFolders,
  renderGameFoldersPanel,
  type GameFolderView,
} from "./game-folders";
import {
  isWinlatorHost,
  normaliseWinlatorExportFolder,
  normaliseWinlatorImportResult,
  winlatorReviewList,
  winlatorReviewPrompt,
  winlatorShortcutsToOffer,
  winlatorWaitingToast,
  type WinlatorShortcut,
} from "./winlator-source";
import {
  CONSOLE_EMULATORS,
  consoleReviewList,
  consoleReviewPrompt,
  consoleEmulatorNote,
  consoleRomsToOffer,
  isConsoleEmulatorHost,
  normaliseConsoleImportResult,
  normaliseConsoleRomFolder,
  type ConsoleRom,
} from "./console-source";
import type { SourceReviewEntry } from "./source-review";

import { fallbackLibrary, type LaunchOption, type LibraryGame } from "./mock-library";
import {
  NOTIFICATIONS,
  defaultNotificationStorage,
  dismissNotification,
  dueNotifications,
  loadNotificationRecord,
  markAllRead,
  markDelivered,
  markLibrarySourcesVisited,
  notificationsSettled,
  saveNotificationRecord,
  unreadNotificationCount,
  bellShown,
  visibleNotifications,
  type NotificationContext,
  type NotificationId,
  type NotificationRecord,
} from "./notifications";
import type {
  ConnectedSource,
  SourceAccountStatus,
  SourceSyncResult,
  StoreProvider,
} from "./contracts";
import {
  CONNECTED_SOURCES,
  connectedSourceDescriptor,
  defaultSourceAccounts,
  gameCountLabel,
  isConnectedSource,
  normaliseSourceAccounts,
  normaliseSourceSyncResult,
  sourceGameCount,
  sourceSyncSummary,
} from "./source-model";
import { type AppPage, type AppPageSource, PageLifecycleHost } from "./page-lifecycle";
import { HashRouter } from "./router";
import { barGlyph, navGlyph } from "./topbar-nav";
import {
  DEFAULT_PREFERENCES,
  EMPTY_WALLPAPER_CREDENTIALS,
  SETTINGS_SECTIONS,
  type DataUsage,
  type QuikyCacheUsage,
  type DeckSide,
  type GameStartAction,
  type MotionPreference,
  type Preferences,
  type PreferencesUpdate,
  type StartPage,
  type StoreRegion,
  type StreamAnimation,
  defaultProviderStatuses,
  formatDataSize,
  hasWallpaperKey,
  normaliseDataUsage,
  normaliseQuikyCacheUsage,
  normalisePreferences,
  normaliseProviderStatuses,
  normaliseWallpaperCredentials,
  providerHealthLabel,
} from "./settings-model";
import {
  INITIAL_UPDATE_STATE,
  type UpdateState,
  applyCheckResult,
  applyError,
  applyProgress,
  describeUpdateState,
  markReady,
  startCheck,
  startDownload,
  updateProgressPercent,
} from "./updater-model";
import { aboutHighlights } from "./about-model";
import { RELEASE_HIGHLIGHTS } from "./release-highlights";
import {
  createDefaultPluginManagerClient,
  createPluginManagerController,
  formatInstallLabel,
  formatPluginSize,
  formatPluginStatus,
  isPluginInstallBusy,
  pluginErrorMessage,
  pluginPercent,
  pendingUpdateCount,
  watchPluginUpdates,
  type AvailablePluginView,
  type InstalledPluginView,
} from "./plugin-manager";
import { watchPluginStoreTabs } from "./plugin-store-tabs";
import {
  createDefaultPluginHealthClient,
  phraseJournalEntry,
  pluginHealthErrorMessage,
  pluginHealthSummary,
  type PluginHealthView,
  type PluginJournalEntryView,
} from "./plugin-health";
import { createDefaultRunnerManagerClient, createRunnerManagerController } from "./runner-manager";
import { mountRunnerPanel } from "./runner-view";
import { createGameStreamClient } from "./gamestream-settings";
import {
  GAMESTREAM_PLUGIN_ID,
  createGameStreamSetup,
  mountGameStreamSetup,
} from "./gamestream-setup";
import { mountNxnativePanel, type NxnativeStatus } from "./nxnative-panel";
import { mountDlss5Panel, type Dlss5Status } from "./dlss5-panel";
import { customCardLine, dolphinCardStatus, mountEmulatorPanels, switchCardLine, switchCardStatus, type EmulatorsView } from "./emulators-panel";
import {
  MAX_QUIKY_LOG_LINES,
  QUIKY_PROGRESS_EVENT,
  createDefaultQuikyClient,
  formatQuikyLogLine,
  quikyErrorMessage,
  quikyMissingTools,
  unavailableQuikyStatus,
  type QuikyInstallableTool,
  type QuikyProgress,
  type QuikyStatus,
} from "./quiky-install";
import { grantStoreFolder, loadStoreFolderAccess, renderStoreFolders } from "./store-folders";
import { DESKTOP_FEATURES, loadPlatformFeatures, type PlatformFeatures } from "./platform-features";
import { createStoreChoicesClient, fillStoreChoiceMenu, type StoreChoice } from "./store-choices";
import {
  createEpicPcInstallClient,
  fillEpicPcInstallMenu,
  type EpicPcRunnerStatus,
} from "./epic-pc-install";
import {
  createSteamPcInstallClient,
  fillSteamPcInstallMenu,
  type SteamPcRunnerStatus,
} from "./steam-pc-install";
import { loadPlayportInstalled, playportTakes } from "./playport";
import {
  NAV_STEP_EVENT,
  composedTarget,
  createSpatialNav,
  isTypingEvent,
  type NavStepDetail,
} from "./spatial-nav";
import { createGamepadBridge } from "./gamepad";
import { attachFeedbackTo, initErrorReporting, reportFailure } from "./sentry";
import "./library-onboarding.css";

type BackendRecord = Record<string, unknown>;

// The updater plugin is only ever loaded from inside the click handler, so the
// browser preview and the test runner never execute it. `typeof import(...)` is
// a type position: it is erased at build time and pulls nothing into the
// bundle, which is what lets these handles stay exactly typed anyway.
type UpdaterModule = typeof import("@tauri-apps/plugin-updater");
type UpdateHandle = NonNullable<Awaited<ReturnType<UpdaterModule["check"]>>>;

type SteamNoticeTone = "success" | "error" | "info";
type SteamAccountPhase =
  | "idle"
  | "loading"
  | "disconnected"
  | "qr"
  | "connecting"
  | "api-key"
  | "saving-api-key"
  | "connected"
  | "syncing"
  | "error";

interface SteamAccountStatus {
  connected: boolean;
  steamId: string;
  method: "qr" | "web" | "api_key" | "";
  /** The profile's display name; empty when Steam showed none, so the id stands in. */
  personaName: string;
}

interface SteamAccountSyncResult {
  totalGames: number;
  importedGames: number;
  updatedGames: number;
  installedGames: number;
}

type WineRunnerState = "checking" | "ready" | "unavailable" | "invalid" | "error";
type LaunchFeedbackPhase = "launching" | "started" | "failed";

interface WineRunnerStatus {
  state: WineRunnerState;
  available: boolean;
  version: string;
  message: string;
}

interface WineDirectory {
  id: string;
  label: string;
}

interface WineProfile {
  id: string;
  displayName: string;
  enabled: boolean;
  wineLabel: string;
  directories: WineDirectory[];
  lastImport: string;
  lastImportSummary: string;
  graphicsBackend: "wine_d3d" | "dxvk_macos";
  graphicsSummary: string;
}

interface WineSettingsState {
  loading: boolean;
  runner: WineRunnerStatus | null;
  profiles: WineProfile[];
  notice: string;
  noticeTone: SteamNoticeTone;
  pendingDeleteProfileId: string;
}

/** The built-in plugins Orivo ships with; the chevron opens their detail view. */
type PluginId = "wine" | "wallpaper-searcher" | "game-streaming" | "nxnative" | "dlss5" | "switch-emulator" | "dolphin" | "custom-emulator";
/**
 * `list` is the browser with nothing open beside it; a PluginId opens a
 * built-in's detail, and `plugin:<id>` the detail of one the registry
 * installed (its version, health, update and removal).
 */
type PluginView = "list" | PluginId | `plugin:${string}`;
const MANAGED_PLUGIN_VIEW = "plugin:";

interface LaunchFeedback {
  gameId: string;
  phase: LaunchFeedbackPhase;
  message: string;
}

interface SteamAccountConnectedEvent {
  steamId: string;
  method?: string;
  persistedInKeychain?: boolean;
}

interface SteamQrChallengeEvent {
  challengeUrl: string;
}

interface WineLaunchStatusEvent {
  gameId: string;
  phase: "preparing" | "started" | "failed" | "ended";
  message: string;
}

interface LibraryMediaTokens {
  heroUrl: string;
  coverUrl: string;
  landscapeUrl: string;
  logoUrl: string;
}

interface LibraryLoad {
  games: LibraryGame[];
  mediaTokens: Map<string, LibraryMediaTokens>;
}

interface NormalisedLibraryGame {
  game: LibraryGame;
  mediaTokens: LibraryMediaTokens;
}

interface SteamAccountState {
  open: boolean;
  phase: SteamAccountPhase;
  status: SteamAccountStatus | null;
  notice: string;
  noticeTone: SteamNoticeTone;
  lastSync: SteamAccountSyncResult | null;
  apiKeySteamId: string;
  qrChallengeUrl: string;
}

/**
 * Per-store UI state for the connected libraries. `busy` is what the store's
 * own row awaits, so signing into Epic never greys out the GOG row next to it.
 */
interface SourceAccountsState {
  loading: boolean;
  statuses: SourceAccountStatus[];
  busy: Set<ConnectedSource>;
  lastSync: Map<ConnectedSource, SourceSyncResult>;
  notice: string;
  noticeTone: SteamNoticeTone;
  noticeProvider: ConnectedSource | null;
  pendingDisconnect: ConnectedSource | null;
}

interface BrowseState {
  /** The source last chosen in the row; All Games when it is gone. */
  source: string | undefined;
  /** The order the rail is in. */
  sort: LibrarySort;
  /** Rage: the same library, wearing the spiral. */
  rage: boolean;
}

/**
 * The first-run screen's own state — which is only its navigation.
 *
 * Whether a store is connected, busy or complaining is already tracked once,
 * by `SteamAccountState` and `SourceAccountsState`, because the welcome screen
 * calls exactly the same connectors Settings does. Copying any of it here is
 * how the two surfaces would start disagreeing about the same sign-in.
 */
interface OnboardingState {
  view: OnboardingView;
  /**
   * The view the panel last painted. A status arriving from a sign-in window
   * repaints the current view, and a repaint must not replay the slide.
   */
  rendered: OnboardingView | null;
  /**
   * Everything that panel was drawn from. A repaint that would produce exactly
   * the same panel is skipped: a sign-in in flight repaints this several times
   * a second, and rebuilding identical DOM cancels the animation inside it.
   */
  signature: string;
}

interface NotificationsState {
  open: boolean;
  record: NotificationRecord;
  /**
   * What was unread when the panel was opened. Opening marks everything read,
   * so without this snapshot the one new notice would lose its highlight in
   * the same frame the user opened the panel to find it.
   */
  highlighted: NotificationId[];
}

interface State {
  games: LibraryGame[];
  libraryMediaTokens: Map<string, LibraryMediaTokens>;
  selectedId: string;
  query: string;
  browse: BrowseState;
  onboarding: OnboardingState;
  notifications: NotificationsState;
  libraryMenuOpen: boolean;
  // What Winlator's export folder holds that the library does not, waiting for
  // the user to say yes: a shortcut is a command, so it is never assumed.
  winlatorReview: {
    token: number;
    folderLabel: string | null;
    shortcuts: WinlatorShortcut[];
  } | null;
  // The same question for a console emulator's ROM folder, held separately
  // because it names the emulator that would open them.
  consoleReview: {
    token: number;
    emulator: string;
    emulatorLabel: string;
    emulatorInstalled: boolean;
    emulatorInstaller: string | null;
    folderLabel: string | null;
    roms: ConsoleRom[];
  } | null;
  steamAccount: SteamAccountState;
  sourceAccounts: SourceAccountsState;
  wineSettings: WineSettingsState;
  launchFeedback: LaunchFeedback | null;
  preferences: Preferences;
  dataUsage: DataUsage;
  quikyCacheUsage: QuikyCacheUsage;
  providerStatuses: ProviderStatus[];
  settingsSearch: string;
  pluginView: PluginView;
  pluginCatalogSearch: string;
  pluginCategoryFilter: PluginCategory | "";
  wallpaperCredentials: WallpaperCredentials;
  wallpaperCredentialsSaving: boolean;
  update: UpdateState;
}

/** One step of a stream, as `stream_session.rs` sends it. */
interface StreamSessionEvent {
  gameId: string;
  stage: StreamStage;
  message?: string;
  resumed: boolean;
  seconds?: number;
  byPlayer: boolean;
}

export interface MountAppOptions {
  storePage?: AppPage;
  mePage?: AppPage;
  gameDetailPage?: AppPage;
  /**
   * The startup animation standing in front of the shell (`main.ts`). It is
   * told when the first library load has answered; a mount without one — every
   * test — simply has nothing to release.
   */
  bootSplash?: BootSplash;
}

const lastUsedFallback = fallbackLibrary[0];
const MAX_RENDERED_LIBRARY_CARDS = 48;
/**
 * How close to the rendered window's edge the selection may come before the
 * window moves. Twelve cards is more than a screenful at every size, so the
 * cards being swapped in and out are always off screen.
 */
const RAIL_WINDOW_MARGIN = 12;
// Hydration covers everything the library actually renders. Capping it below
// the rendered window left later cards showing a placeholder indefinitely,
// because nothing re-runs hydration for a card that is already on screen.
const MAX_LIBRARY_MEDIA_HYDRATION = 64;
/**
 * How often the library re-reads the Epic launcher's manifests while a download
 * runs. A download is minutes long and measuring it walks a directory, so a
 * slow tick keeps the percentage honest without turning progress into churn.
 */
const INSTALL_WATCH_MS = 2500;
/**
 * How long a watch started by an explicit Install click keeps looking before
 * giving up: the Epic launcher shows a folder-choice dialog first, so the user
 * may take a while to actually start the transfer.
 */
const INSTALL_WATCH_GRACE_TICKS = 48;
/**
 * How long the on-demand pages wait before being fetched anyway. Idle is the
 * right moment, but a shell that never goes idle would otherwise leave the
 * first visit to the Store paying for the download.
 */
const WARM_UP_DEADLINE_MS = 450;
/** How long the automatic update check waits for the shell to go quiet. */
const AUTOMATIC_UPDATE_CHECK_DELAY_MS = 4_000;
/**
 * How often the shell re-asks whether a notice has come due. Slow on purpose:
 * every notice is minutes away and conditional on state that barely moves, so
 * a coarse tick costs nothing and a fine one would only burn wakeups.
 */
const NOTIFICATION_TICK_MS = 30_000;
/**
 * Settings › General › Experimental: debug fixtures and unfinished surfaces,
 * folded behind one row. The row counts them, so the list lives here once.
 */
const EXPERIMENTAL_TOGGLES = [
  ["preference-show-showcase", "app.appearance.demo", "app.appearance.demoHint"],
  ["preference-beta", "app.appearance.me", "app.appearance.meHint"],
  ["preference-editorial-games", "app.appearance.editorial", "app.appearance.editorialHint"],
  ["preference-debug-social", "app.appearance.social", "app.appearance.socialHint"],
] as const satisfies ReadonlyArray<readonly [string, MessageKey, MessageKey]>;
/**
 * The artwork the welcome screen stands on. Bundled with the app, and shown as
 * app chrome rather than as a claim about anyone's library — the only screen
 * in Orivo whose backdrop is not a game the user owns.
 */
const WELCOME_WALLPAPER = "/media/igdb/heroes/elden-ring-wallpaper.jpg";
const STEAM_ACCOUNT_CONNECTED_EVENT = "steam-account-authenticated";
const STEAM_ACCOUNT_LOGIN_CANCELLED_EVENT = "steam-account-login-cancelled";
const STEAM_ACCOUNT_LOGIN_FAILED_EVENT = "steam-account-login-failed";
const STEAM_ACCOUNT_LOGIN_PENDING_EVENT = "steam-account-login-pending";
const STEAM_QR_CHALLENGE_EVENT = "steam-qr-challenge";
const SOURCE_ACCOUNT_CONNECTED_EVENT = "source-account-authenticated";
const SOURCE_ACCOUNT_LOGIN_CANCELLED_EVENT = "source-account-login-cancelled";
const SOURCE_ACCOUNT_LOGIN_FAILED_EVENT = "source-account-login-failed";
const SOURCE_LIBRARY_SYNCED_EVENT = "source-library-synced";
const GAME_FOLDER_SCANNED_EVENT = "game-folder-scanned";
// A launch, or the end of a session Orivo timed, changed a game's last-played
// date or play time, which is what the Activity shelves are built from.
const GAME_PLAY_RECORDED_EVENT = "game-play-recorded";

/** How wide the fade is where cards leave the shelf on the left. */
const SHELF_FADE_PX = 72;

/** How far a library card leans toward the pointer at its edges, each way. */
const CARD_TILT_DEGREES = 14;

const DECK_SIDE_STORAGE_KEY = "orivo:deck-side";

function rememberedDeckSide(): DeckSide | null {
  try {
    const raw = typeof localStorage !== "undefined" ? localStorage.getItem(DECK_SIDE_STORAGE_KEY) : null;
    return raw === "left" || raw === "right" ? raw : null;
  } catch {
    return null;
  }
}

function rememberDeckSide(side: DeckSide): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(DECK_SIDE_STORAGE_KEY, side);
    }
  } catch {
    // Private mode or restricted storage: preference still lives on disk via Rust.
  }
}

/** What the hero's main button will do, and so how it is dressed. */
type PlayButtonKind =
  | "play"
  | "stream"
  | "emulate"
  | "install"
  | "downloading"
  | "locate"
  | "unavailable"
  | "blocked";
const PLAY_BUTTON_LABELS: Record<PlayButtonKind, string> = {
  play: t("app.playButton.play"),
  stream: t("app.playButton.stream"),
  emulate: t("app.playButton.emulate"),
  install: t("app.playButton.install"),
  downloading: t("app.playButton.downloading"),
  locate: t("app.playButton.locate"),
  unavailable: t("app.playButton.unavailable"),
  blocked: "",
};
const PLAY_BUTTON_ICONS: Record<PlayButtonKind, IconName | null> = {
  play: "play",
  stream: "cloud",
  emulate: "gamepad",
  install: "download",
  downloading: "download",
  locate: "folder",
  unavailable: null,
  blocked: null,
};
/** A local game whose files moved where no search found them: Play asks where it is now. */
const isLocatableGame = (game: LibraryGame): boolean => game.missing === true && game.source === "local";

/** Runners that start a console game through an emulator. */
const EMULATOR_RUNNERS = new Set(["com.orivo.ryujinx", "com.orivo.retroarch", "com.orivo.ppsspp"]);

/**
 * A launchable game is played here, streamed from another machine, or run in
 * an emulator. Streaming wins only when nothing local can start it: a game
 * installed here and also streamable is simply played.
 */
function playKindFor(game: LibraryGame): "play" | "stream" | "emulate" {
  if (game.runner && EMULATOR_RUNNERS.has(game.runner)) return "emulate";
  if (game.runner === "com.orivo.gamestream") return "stream";
  const options = (game.launchOptions ?? []).filter((option) => option.launchable);
  if (options.length > 0 && options.every((option) => option.remote)) return "stream";
  return "play";
}
const GAME_ARTWORK_PROGRESS_EVENT = "game-artwork-progress";
const GAME_SESSION_EVENT = "game-session";
const WINLATOR_SHORTCUTS_WAITING_EVENT = "winlator-shortcuts-waiting";
const WINE_LAUNCH_STATUS_EVENT = "wine-launch-status";

type GameSessionState = "starting" | "running" | "ended";

interface GameSessionEvent {
  gameId: string;
  state: GameSessionState;
  seconds?: number;
}
/** The launch option a phone offers to download an Epic game rather than stream it (`moonlight_android.rs`). */
const INSTALL_ON_PHONE_OPTION = "install-on-phone";
/** The launch option of a game's own iPhone version, once it has opened (`ios_app.rs`). */
const IOS_APP_OPTION = "ios-app";
/** At most one look at the phone's own games per this many milliseconds. */
const PHONE_GAMES_INTERVAL_MS = 20_000;
/** How a download Orivo runs itself ends — an Epic game on a phone (`epic_android.rs`). */
const EPIC_INSTALL_STATUS_EVENT = "epic-install-status";
const STEAM_INSTALL_STATUS_EVENT = "steam-install-status";
/**
 * The stores whose logo ships as its own file, under their own brand, for the
 * rows that have no account to show: buying games and reading store data are
 * different businesses, but a logo is a logo either way, and every row in this
 * list presents it in the same place.
 */
const STORE_LOGO_FILES: Readonly<Record<string, string>> = {
  humble: "humble.svg",
  fanatical: "fanatical.png",
  "green-man-gaming": "green-man-gaming.svg",
  playstation: "playstation.svg",
  nintendo: "nintendo.svg",
  apple: "apple.svg",
  "google-play": "google-play.svg",
};

/**
 * Mount the application shell into `root`. The returned function detaches it:
 * it stops the shell answering the router and releases the listeners it put on
 * `window` and `document`. The app itself mounts once and never calls it; a
 * test that mounts per case has to, or every shell it ever mounted keeps
 * re-rendering on every navigation.
 */
export function mountApp(root: HTMLElement, options: MountAppOptions = {}): () => void {
  const notificationStorage = defaultNotificationStorage();
  /**
   * Whether the first library load has answered.
   *
   * Until it has, the Library page shows its backdrop and nothing else. The
   * two alternatives are both a lie told for one frame: showing the hero
   * before there is a game to put in it, or showing the welcome screen to
   * someone whose library is about to arrive.
   */
  let libraryLoaded = false;
  /**
   * What this build can do here (`platform-features.ts`). It starts as the
   * desktop answer, which a browser and an older host keep, and is corrected
   * the moment the host has said — on iOS, long before Settings or Install.
   */
  let platformFeatures: PlatformFeatures = { ...DESKTOP_FEATURES };
  const supportsQuikyCache = (features: PlatformFeatures): boolean =>
    features.downloadablePlugins && features.localRunners && features.showsDataFolder;
  // The games folders the host watches, by name and opaque id only.
  let gameFolders: GameFolderView[] = [];
  const storeChoices = createStoreChoicesClient();
  const epicPcInstall = createEpicPcInstallClient();
  const steamPcInstall = createSteamPcInstallClient();
  /**
   * Whether Playport is installed (`playport.ts`). Only iOS asks, and it asks
   * again each time Orivo comes back to the front.
   */
  let playportInstalled = false;
  const state: State = {
    // Deliberately empty until the first load answers. Seeding the showcase
    // games here meant a real library flashed ten games it does not own, and
    // an empty one flashed them before admitting it has none.
    games: [],
    libraryMediaTokens: new Map(),
    selectedId: "",
    query: "",
    browse: { source: undefined, sort: "recent", rage: false },
    onboarding: { view: INITIAL_ONBOARDING_VIEW, rendered: null, signature: "" },
    notifications: {
      open: false,
      record: loadNotificationRecord(notificationStorage),
      highlighted: [],
    },
    libraryMenuOpen: false,
    winlatorReview: null,
    consoleReview: null,
    steamAccount: {
      open: false,
      phase: "idle",
      status: null,
      notice: "",
      noticeTone: "info",
      lastSync: null,
      apiKeySteamId: "",
      qrChallengeUrl: "",
    },
    sourceAccounts: {
      loading: false,
      statuses: defaultSourceAccounts(),
      busy: new Set(),
      lastSync: new Map(),
      notice: "",
      noticeTone: "info",
      noticeProvider: null,
      pendingDisconnect: null,
    },
    wineSettings: {
      loading: false,
      runner: null,
      profiles: [],
      notice: "",
      noticeTone: "info",
      pendingDeleteProfileId: "",
    },
    launchFeedback: null,
    // Until the host answers, the motion and deck side last applied stand.
    preferences: {
      ...DEFAULT_PREFERENCES,
      motion: rememberedMotionPreference() ?? DEFAULT_PREFERENCES.motion,
      deckSide: rememberedDeckSide() ?? DEFAULT_PREFERENCES.deckSide,
    },
    dataUsage: { derivedCacheBytes: 0, derivedCacheEntries: 0, refreshedAt: null },
    quikyCacheUsage: { bytes: 0, entries: 0, activeEntries: 0 },
    providerStatuses: defaultProviderStatuses(),
    settingsSearch: "",
    pluginView: "list",
    pluginCatalogSearch: "",
    pluginCategoryFilter: "",
    wallpaperCredentials: { ...EMPTY_WALLPAPER_CREDENTIALS },
    wallpaperCredentialsSaving: false,
    update: { ...INITIAL_UPDATE_STATE },
  };

  // The `Update` handle returned by the last successful check. It owns the
  // download, so it has to survive between the two button presses.
  let pendingUpdate: UpdateHandle | null = null;

  // Apply the remembered phone deck side before the first paint so a right-side
  // layout never flashes on the left while waiting for Rust preferences.
  document.documentElement.dataset.deckSide = state.preferences.deckSide;

  root.innerHTML = shell();

  const get = <T extends Element>(selector: string): T => {
    const element = root.querySelector<T>(selector);
    if (!element) {
      throw new Error(`Missing selector element: ${selector}`);
    }
    return element;
  };

  const refs = {
    topbar: get<HTMLElement>(".topbar"),
    selector: get<HTMLElement>(".selector"),
    launchSplash: get<HTMLElement>("#launch-splash"),
    feedbackButton: get<HTMLButtonElement>("#feedback-button"),
    heroLayers: [get<HTMLImageElement>("#hero-a"), get<HTMLImageElement>("#hero-b")],
    heroGround: get<HTMLElement>("#hero-ground"),
    heroMedia: get<HTMLElement>(".hero-media"),
    artworkProgress: get<HTMLElement>("#artwork-progress"),
    genre: get<HTMLElement>("#hero-genre"),
    missing: get<HTMLElement>("#hero-missing"),
    title: get<HTMLElement>("#hero-title"),
    logo: get<HTMLImageElement>("#hero-logo"),
    cards: get<HTMLElement>("#game-cards"),
    railTitle: get<HTMLElement>("#recently-played-title"),
    browseSegments: get<HTMLElement>("#browse-segments"),
    browseMode: get<HTMLButtonElement>("#browse-mode"),
    browseModeLabel: get<HTMLElement>("#browse-mode-label"),
    browseModeIcon: get<HTMLElement>("#browse-mode-icon"),
    rageToggle: get<HTMLButtonElement>("#rage-toggle"),
    rageLabel: get<HTMLElement>("#rage-label"),
    brandMarkRing: get<HTMLElement>("#brand-mark-ring"),
    brandMarkSpiral: get<HTMLElement>("#brand-mark-spiral"),
    search: get<HTMLInputElement>("#topbar-search"),
    libraryMenu: get<HTMLElement>("#library-source-menu"),
    libraryMenuButton: get<HTMLButtonElement>("#library-menu-button"),
    librarySourceList: get<HTMLElement>("#library-source-list"),
    gameFoldersPanel: get<HTMLElement>("#game-folders-panel"),
    primaryNav: get<HTMLElement>(".primary-nav"),
    navIndicator: get<HTMLElement>(".nav-indicator"),
    toast: get<HTMLElement>("#toast"),
    steamAccountPanel: get<HTMLElement>("#steam-account-panel"),
    steamAccountBody: get<HTMLElement>("#steam-account-body"),
    steamSourceRow: get<HTMLElement>("#steam-source-row"),
    sourceAccountsPanel: get<HTMLElement>("#source-accounts-panel"),
    sourceAccountsBody: get<HTMLElement>("#source-accounts-body"),
    playButton: get<HTMLButtonElement>("#play-button"),
    playLaunchMenu: get<HTMLElement>("#play-launch-menu"),
    launchFeedback: get<HTMLElement>("#launch-feedback"),
    wineSettingsPanel: get<HTMLElement>("#wine-settings-panel"),
    wineSettingsBody: get<HTMLElement>("#wine-settings-body"),
    nxnativePanel: get<HTMLElement>("#nxnative-panel"),
    nxnativeBody: get<HTMLElement>("#nxnative-body"),
    dlss5Panel: get<HTMLElement>("#dlss5-panel"),
    dlss5Body: get<HTMLElement>("#dlss5-body"),
    switchEmulatorPanel: get<HTMLElement>("#switch-emulator-panel"),
    switchEmulatorBody: get<HTMLElement>("#switch-emulator-body"),
    dolphinPanel: get<HTMLElement>("#dolphin-panel"),
    dolphinBody: get<HTMLElement>("#dolphin-body"),
    customEmulatorPanel: get<HTMLElement>("#custom-emulator-panel"),
    customEmulatorBody: get<HTMLElement>("#custom-emulator-body"),
    runnersPanel: get<HTMLElement>("#runners-panel"),
    runnersPanelBody: get<HTMLElement>("#runners-panel-body"),
    gamestreamSetupPanel: get<HTMLElement>("#gamestream-setup-panel"),
    gamestreamSetupBody: get<HTMLElement>("#gamestream-setup-body"),
    pluginsCatalogPanel: get<HTMLElement>("#plugins-catalog-panel"),
    pluginsInstalledList: get<HTMLElement>("#plugins-installed-list"),
    pluginsCatalogList: get<HTMLElement>("#plugins-catalog-list"),
    pluginsCatalogSearch: get<HTMLInputElement>("#plugins-catalog-search"),
    pluginsCatalogFilters: get<HTMLElement>("#plugins-catalog-filters"),
    pluginsCatalogEmpty: get<HTMLElement>("#plugins-catalog-empty"),
    pluginsCatalogGroup: get<HTMLElement>("#plugins-catalog-group"),
    pluginsDetail: get<HTMLElement>("#plugins-detail"),
    pluginManagedPanel: get<HTMLElement>("#plugin-managed-panel"),
    wallpaperPluginPanel: get<HTMLElement>("#wallpaper-plugin-panel"),
    wallpaperCredentialsSave: get<HTMLButtonElement>("#wallpaper-credentials-save"),
    wallpaperIgdbClientId: get<HTMLInputElement>("#wallpaper-igdb-client-id"),
    wallpaperIgdbClientSecret: get<HTMLInputElement>("#wallpaper-igdb-client-secret"),
    wallpaperGoogleApiKey: get<HTMLInputElement>("#wallpaper-google-api-key"),
    wallpaperGoogleCseId: get<HTMLInputElement>("#wallpaper-google-cse-id"),
    wallpaperSteamGridDbApiKey: get<HTMLInputElement>("#wallpaper-steamgriddb-api-key"),
    wallpaperSearchTermCover: get<HTMLInputElement>("#wallpaper-search-term-cover"),
    wallpaperSearchTermLandscape: get<HTMLInputElement>("#wallpaper-search-term-landscape"),
    wallpaperSearchTermBackground: get<HTMLInputElement>("#wallpaper-search-term-background"),
    wallpaperSearchTermLogo: get<HTMLInputElement>("#wallpaper-search-term-logo"),
    notificationsControl: get<HTMLElement>(".notifications-control"),
    profileAvatar: get<HTMLImageElement>("#profile-avatar"),
    profilePanelAvatar: get<HTMLImageElement>("#profile-panel-avatar"),
    profileAvatarInput: get<HTMLInputElement>("#profile-avatar-input"),
    profileAvatarReset: get<HTMLButtonElement>("#profile-avatar-reset"),
    profileName: get<HTMLInputElement>("#profile-name"),
    notificationsButton: get<HTMLButtonElement>("#notifications-button"),
    notificationsDot: get<HTMLElement>("#notifications-dot"),
    notificationsPanel: get<HTMLElement>("#notifications-panel"),
    notificationsList: get<HTMLElement>("#notifications-list"),
    onboarding: get<HTMLElement>("#library-onboarding"),
    onboardingPanel: get<HTMLElement>("#onboarding-panel"),
    libraryPage: get<HTMLElement>("#app-page-library"),
    storePage: get<HTMLElement>("#app-page-store"),
    mePage: get<HTMLElement>("#app-page-me"),
    gamePage: get<HTMLElement>("#app-page-game"),
    settingsPage: get<HTMLElement>("#app-page-settings"),
    notFoundPage: get<HTMLElement>("#app-page-not-found"),
    notFoundDetail: get<HTMLElement>("#not-found-detail"),
    settingsTitle: get<HTMLElement>("#settings-page-title"),
    settingsLayout: get<HTMLElement>(".settings-layout"),
    settingsSidebar: get<HTMLElement>(".settings-sidebar"),
    settingsPanels: Array.from(root.querySelectorAll<HTMLElement>("[data-settings-panel]")),
    settingsSectionButtons: Array.from(
      root.querySelectorAll<HTMLButtonElement>("[data-settings-section]"),
    ),
    navLinks: Array.from(root.querySelectorAll<HTMLButtonElement>(".primary-nav [data-nav-page]")),
  };

  /**
   * Starting a game (`launch-splash.ts`). Play covers the shell with the game's
   * own art until the game is on screen, and then Orivo gets out of its way:
   * whether it can is the platform's to say, whether it should is the player's
   * (Settings › General).
   */
  const launchSplash = createLaunchSplash({
    host: refs.launchSplash,
    covers: [refs.topbar, refs.selector],
    shouldStepAside: () =>
      platformFeatures.stepsAside && state.preferences.onGameStart === "step-aside",
    streamAnimation: () => state.preferences.streamAnimation,
    stepAside: () => invoke("step_aside_for_game").then(() => undefined),
    streamControl: (gameId, action) => {
      void invoke("stream_session_control", { gameId, action }).catch(() => undefined);
    },
  });

  let activeHero = 0;
  let heroRequest = 0;
  /** When the settings entrance cascade has finished and may be disarmed. */
  let settingsEntranceTimer = 0;
  /** The sidebar's own cascade: it belongs to the page, not to the section. */
  let settingsSidebarEntranceTimer = 0;
  /** Whether Settings is the page on screen — set by its activate/deactivate. */
  let settingsPageActive = false;
  // One decoded wordmark is remembered per URL, so walking back along the rail
  // costs a set lookup rather than another load.
  let heroLogoSource = "";
  /**
   * Games whose artwork the host is looking for right now, from its
   * `game-artwork-progress` events. Their cards say so, which is what tells
   * "still looking" apart from "nothing exists" (#59).
   */
  const artworkPending = new Set<string>();
  let artworkRefreshTimer = 0;
  /** How many games the running artwork search started with. */
  let artworkBatchSize = 0;
  let artworkProgressHide = 0;
  const renderArtworkProgress = (): void => {
    const bar = refs.artworkProgress;
    const total = artworkBatchSize;
    const done = Math.max(0, total - artworkPending.size);
    const percent = total > 0 ? Math.round((done / total) * 100) : 100;
    bar.style.setProperty("--artwork-progress", `${percent}%`);
    bar.setAttribute("aria-valuenow", String(percent));
    window.clearTimeout(artworkProgressHide);
    if (artworkPending.size > 0) {
      bar.hidden = false;
      bar.classList.remove("is-done");
      return;
    }
    // Finish the line, then let it fade, rather than vanishing mid-stroke.
    bar.classList.add("is-done");
    artworkProgressHide = window.setTimeout(() => {
      bar.hidden = true;
      bar.classList.remove("is-done");
      artworkBatchSize = 0;
    }, 900);
  };
  /** Wordmarks already decoded and measured, by their catalog source. */
  const heroLogosReady = new Map<string, PreparedLogo>();
  let toastTimer: number | undefined;
  let libraryRequest = 0;
  /** Ticks the library while an Epic download runs; null when nothing is. */
  let installWatchTimer: number | null = null;
  const pendingLibraryMediaIds = new Map<string, number>();
  let settingsRequest = 0;
  /**
   * A plugin detail asked for by a deep link from outside Settings. The route
   * grammar names a section, not a plugin inside it, so the request is handed
   * to the page rather than written into the hash — where it would also have
   * to survive a reload that no longer means anything.
   */
  let pendingPluginView: PluginId | null = null;
  /** When this run of the app started, which is what a notice's delay counts. */
  const notificationsStartedAt = Date.now();
  let notificationTimer: number | null = null;
  let currentRoute: AppRoute = { page: "library" };

  // A single router owns every route change. Pages never write the hash
  // directly: they call `navigate`, the router emits, and the shell decides
  // which page host activates.
  const router = new HashRouter();
  const navigate = (route: AppRoute, options: { replace?: boolean } = {}): void => {
    router.navigate(route, options);
  };
  const openGameDetail = (gameId: string): void => {
    navigate({ page: "game", gameId, from: "library" });
  };

  /** The sources the browse bar can offer for the library as it stands now. */
  const currentSegments = (): BrowseSegment[] => browseSegments(state.games);

  /** The segment on screen: the remembered one while it still exists. */
  const currentSegmentId = (): string => resolveSegment(currentSegments(), state.browse.source);

  /**
   * Whether the catalogue holds nothing at all — which is a different question
   * from whether the current search or segment shows nothing. This one decides
   * between the Library and its welcome screen; the rail's own empty line
   * answers the other.
   */
  const libraryIsEmpty = (): boolean => state.games.length === 0;

  const visibleGames = (): LibraryGame[] => {
    const term = state.query.trim().toLocaleLowerCase();
    const searched = term
      ? state.games.filter((game) =>
          [game.title, game.genre, game.description, game.metadata]
            .join(" ")
            .toLocaleLowerCase()
            .includes(term),
        )
      : state.games;

    // Searching is the stronger intent: a query looks through the whole
    // library rather than through the source that happens to be selected. It
    // keeps the order the player picked.
    return browseGames(searched, term ? ALL_GAMES_SEGMENT.id : currentSegmentId(), state.browse.sort);
  };

  /**
   * Which slice of a long library the rail actually renders.
   *
   * The window used to be centred on the selection, so every single step moved
   * it by one and handed all 48 cards the next game along. The selection then
   * sat at the same card, at the same place, on a rail that never scrolled,
   * while the artwork under it changed: walking a big library looked like being
   * stuck against an edge with the shelf churning past.
   *
   * It holds still instead, and only moves when the selection comes within
   * `RAIL_WINDOW_MARGIN` of an edge — further than a screenful at every size,
   * so the games on screen are never the ones being swapped. `renderCards`
   * then keeps the shelf visually still across the move.
   */
  /** Where the rendered window starts in the visible library. */
  let railWindowStart = 0;
  /**
   * Whether the window follows the selected game. Hand scrolling (trackpad,
   * wheel, touch) frees it so background repaints — hydrated covers arriving,
   * a refresh tick — do not yank the shelf back to a selection that scrolled
   * off screen; picking a game or changing the shelf re-attaches it.
   */
  let railFollowsSelection = true;
  /** The rail's `scrollLeft` on the previous frame, to tell which way it moves. */
  let lastRailScrollLeft = 0;

  const railGames = (games: LibraryGame[], targetStart?: number): LibraryGame[] => {
    if (games.length <= MAX_RENDERED_LIBRARY_CARDS) {
      railWindowStart = 0;
      return games;
    }

    const lastStart = games.length - MAX_RENDERED_LIBRARY_CARDS;
    let start = Math.min(Math.max(0, targetStart ?? railWindowStart), lastStart);
    if (targetStart === undefined && railFollowsSelection) {
      const selectedIndex = Math.max(0, games.findIndex((game) => game.id === state.selectedId));
      if (
        selectedIndex < start + RAIL_WINDOW_MARGIN ||
        selectedIndex >= start + MAX_RENDERED_LIBRARY_CARDS - RAIL_WINDOW_MARGIN
      ) {
        start = selectedIndex - Math.floor(MAX_RENDERED_LIBRARY_CARDS / 2);
      }
    }

    railWindowStart = Math.min(Math.max(0, start), lastStart);
    return games.slice(railWindowStart, railWindowStart + MAX_RENDERED_LIBRARY_CARDS);
  };

  const isPhoneDeckActive = (): boolean => document.documentElement.dataset.device === "phone";
  const phoneDeck = createPhoneDeck({
    container: refs.cards,
    isActive: isPhoneDeckActive,
    prefersReducedMotion,
    onSelectIndex(index) {
      const game = visibleGames()[index];
      if (game && game.id !== state.selectedId) selectGame(game.id, false);
    },
    onOpenIndex(index) {
      const game = visibleGames()[index];
      if (game) openGameDetail(game.id);
    },
  });

  const navigateTopLevelPage = (page: string): void => {
    closeLibraryMenu();
    if (page === "store") {
      if (currentRoute.page === "store") return;
      navigate({ page: "store", store: "all", query: "" });
    } else if (page === "me") {
      if (currentRoute.page === "me") return;
      navigate({ page: "me" });
    } else if (page === "settings") {
      if (currentRoute.page === "settings") return;
      navigate({ page: "settings", section: "general", attachGameId: null });
    } else {
      if (currentRoute.page === "library") return;
      navigate({ page: "library" });
    }
  };

  const pageElementForTopLevel = (page: string): HTMLElement | null => {
    if (page === "library") return refs.libraryPage;
    if (page === "store") return refs.storePage;
    if (page === "me") return refs.mePage;
    if (page === "settings") return refs.settingsPage;
    return null;
  };

  const phonePageSwipe = createPhonePageSwipe({
    root,
    isActive: isPhoneDeckActive,
    isBlocked: () =>
      state.libraryMenuOpen ||
      state.notifications.open ||
      !refs.playLaunchMenu.hidden ||
      !refs.onboarding.hidden,
    prefersReducedMotion,
    getPages: () =>
      refs.navLinks
        .filter((link) => !link.hidden)
        .map((link) => link.dataset.navPage ?? "")
        .filter(Boolean),
    getCurrentPage: () => currentRoute.page,
    getActivePageElement: () => pageElementForTopLevel(currentRoute.page),
    getPageElement: pageElementForTopLevel,
    onPreparePage: (page) => {
      if (page === "store" || page === "me") {
        void pageHosts[page].premount().catch(() => {});
      }
    },
    onNavigate: navigateTopLevelPage,
  });

  const selectedGame = (): LibraryGame => {
    const visible = visibleGames();
    return (
      visible.find((game) => game.id === state.selectedId) ??
      visible[0] ??
      state.games.find((game) => game.id === state.selectedId) ??
      state.games[0] ??
      lastUsedFallback
    );
  };

  const showToast = (message: string): void => {
    refs.toast.textContent = message;
    refs.toast.classList.add("is-visible");
    window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => refs.toast.classList.remove("is-visible"), 3_800);
  };

  const renderLaunchFeedback = (): void => {
    const feedback = state.launchFeedback;
    const isForSelection = feedback?.gameId === selectedGame().id;
    refs.launchFeedback.hidden = !feedback || !isForSelection;
    refs.launchFeedback.replaceChildren();
    if (!feedback || !isForSelection) {
      return;
    }

    refs.launchFeedback.className = "launch-feedback launch-feedback--" + feedback.phase;
    refs.launchFeedback.setAttribute("role", feedback.phase === "failed" ? "alert" : "status");
    refs.launchFeedback.setAttribute("aria-live", feedback.phase === "failed" ? "assertive" : "polite");

    const copy = document.createElement("span");
    copy.textContent = feedback.message;
    refs.launchFeedback.append(copy);

    if (feedback.phase === "failed") {
      const retry = document.createElement("button");
      retry.type = "button";
      retry.className = "launch-feedback__retry";
      retry.dataset.launchAction = "retry";
      retry.dataset.gameId = feedback.gameId;
      retry.textContent = t("app.launch.retryCompat");
      refs.launchFeedback.append(retry);
    }
  };

  const steamAssetUrl = (game: LibraryGame, asset: string): string => {
    const appId = /^steam:(\d+)$/.exec(game.id)?.[1];
    return appId ? `https://cdn.cloudflare.steamstatic.com/steam/apps/${appId}/${asset}` : "";
  };

  /**
   * One card picture, from the first of its sources that loads. A source that
   * fails hands over to the next, for every game rather than Steam's alone, and
   * once none is left the picture is hidden and `onMissing` says so. Removing
   * the src instead left a sized, sourceless <img>, which Android's WebView
   * draws as a broken-picture glyph.
   */
  const assignCardImage = (
    image: HTMLImageElement | null,
    sources: readonly string[],
    priority: "high" | "auto" | "low",
    eager: boolean,
    onMissing?: () => void,
  ): void => {
    if (!image) {
      return;
    }
    const candidates = sources.filter((source, index) => source && sources.indexOf(source) === index);
    image.fetchPriority = priority;
    image.loading = eager ? "eager" : "lazy";
    const key = candidates.join("\n");
    if (image.dataset.sources === key) {
      return;
    }
    image.dataset.sources = key;
    image.classList.remove("is-missing", "is-ready");
    const missing = () => {
      image.onerror = null;
      image.removeAttribute("src");
      image.classList.add("is-missing");
      onMissing?.();
    };
    if (candidates.length === 0) {
      missing();
      return;
    }
    let next = 1;
    image.onerror = () => {
      const source = candidates[next++];
      if (source) {
        image.src = source;
      } else {
        missing();
      }
    };
    image.src = candidates[0];
  };

  /**
   * The wordmark, when the store published one.
   *
   * The image is decoded off-screen before anything on screen changes. Setting
   * the visible <img>'s src directly meant the title came back for the length
   * of every load, so walking the rail was a strobe of titles with the
   * occasional logo — the artwork was fine, the swap was not.
   *
   * The title is not a placeholder to be swapped out and forgotten either: it
   * stays in the markup, holds the accessible name, and is what stands when a
   * game has no wordmark, when a CDN 404s, and when an image decodes to
   * nothing.
   */
  const updateHeroLogo = (game: LibraryGame): void => {
    const source = game.logoUrl ?? "";
    // The artwork is the identity, not a counter: one selection is rendered
    // several times over, and a slower logo for a game already left behind
    // must never land on the one now on screen.
    heroLogoSource = source;

    if (!source) {
      showHeroTitle();
      return;
    }
    const ready = heroLogosReady.get(source);
    if (ready && refs.logo.getAttribute("src") === ready.src && !refs.logo.hidden) {
      return;
    }
    // Until this one is ready the title stands: showing the previous game's
    // wordmark over the new game's artwork would be worse than showing none.
    showHeroTitle();

    if (ready) {
      showHeroLogo(ready, game.title);
      return;
    }
    preloadHeroLogo(source, (logo) => {
      if (heroLogoSource === source) showHeroLogo(logo, game.title);
    });
  };

  /**
   * Decode one wordmark, cut its transparent margin and remember how big it
   * should stand (logo-fit.ts). A second caller for an image already in flight
   * shares the same work, which is what lets the neighbour pass and the
   * selection itself ask for the same picture without racing; one that failed
   * once is not asked for again.
   */
  const preloadHeroLogo = (source: string, done?: (logo: PreparedLogo) => void): void => {
    if (!source) return;
    const ready = heroLogosReady.get(source);
    if (ready) {
      done?.(ready);
      return;
    }
    void prepareLogo(source).then((logo) => {
      if (!logo) return;
      heroLogosReady.set(source, logo);
      done?.(logo);
    });
  };

  /** The wordmarks either side of the selection, decoded while nothing else is. */
  const primeNeighbourLogos = (): void => {
    const games = visibleGames();
    const index = games.findIndex((game) => game.id === state.selectedId);
    if (index < 0) return;
    const idle = window.requestIdleCallback ?? window.setTimeout;
    idle(() => {
      for (const neighbour of [games[index - 1], games[index + 1], games[index + 2]]) {
        if (neighbour?.logoUrl) preloadHeroLogo(neighbour.logoUrl);
      }
    });
  };

  const showHeroLogo = (logo: PreparedLogo, title: string): void => {
    applyLogoFit(refs.logo, logo);
    refs.logo.src = logo.src;
    refs.logo.alt = title;
    refs.logo.hidden = false;
    refs.title.hidden = true;
    // Each new wordmark fades in rather than appearing in one frame.
    refs.logo.classList.remove("is-arriving");
    void refs.logo.offsetWidth;
    refs.logo.classList.add("is-arriving");
  };

  const showHeroTitle = (): void => {
    refs.logo.hidden = true;
    refs.title.hidden = false;
  };

  /**
   * The Play button takes its lights from the scene behind it (ambient-colour.ts).
   * Read off the main thread's busy moments, and only applied if the same game
   * is still selected once the answer comes back; a game with no picture, or
   * one whose pixels cannot be read, keeps the button's own palette.
   */
  const updatePlayAmbient = (game: LibraryGame): void => {
    const source = heroSourceFor(game);
    const button = refs.playButton;
    if (!source) {
      delete button.dataset.ambient;
      return;
    }
    if (button.dataset.ambient === source) return;
    const idle = window.requestIdleCallback ?? window.setTimeout;
    idle(() => {
      void ambientPalette(source).then((palette) => {
        if (selectedGame().id !== game.id) return;
        if (!palette) {
          delete button.dataset.ambient;
          return;
        }
        button.style.setProperty("--ambient-a", palette.a);
        button.style.setProperty("--ambient-b", palette.b);
        button.style.setProperty("--ambient-c", palette.c);
        button.style.setProperty("--ambient-spark", palette.spark);
        button.style.setProperty("--ambient-rim", palette.rim);
        button.dataset.ambient = source;
      });
    });
  };

  /** The artwork a game is shown by, and the artwork its colour comes from. */
  const heroSourceFor = (game: LibraryGame): string =>
    game.heroUrl || game.coverUrl || steamAssetUrl(game, "header.jpg");

  /**
   * What starting a game shows: the picture and the wordmark the Library's
   * hero shows for it, so pressing Play there changes the scene around the art
   * rather than the art itself — and both are already decoded.
   */
  const launchSplashFor = (game: LibraryGame): LaunchSplashGame => ({
    id: game.id,
    title: game.title,
    artUrl: heroSourceFor(game),
    logoUrl: game.logoUrl ?? "",
  });

  const heroCandidates = (game: LibraryGame): string[] => {
    const sources = [heroSourceFor(game), steamAssetUrl(game, "header.jpg")];
    return sources.filter((source, index) => source && sources.indexOf(source) === index);
  };

  /**
   * The wallpapers either side of the selection, fetched while nothing else
   * is, so stepping along the rail crossfades to a picture already here
   * instead of waiting on the network with every press.
   */
  const primedHeroes = new Set<string>();
  const primeNeighbourHeroes = (): void => {
    const games = visibleGames();
    const index = games.findIndex((game) => game.id === state.selectedId);
    if (index < 0) return;
    const idle = window.requestIdleCallback ?? window.setTimeout;
    idle(() => {
      for (const neighbour of [games[index + 1], games[index - 1]]) {
        const source = neighbour ? heroSourceFor(neighbour) : "";
        if (!source || primedHeroes.has(source)) continue;
        primedHeroes.add(source);
        const probe = new Image();
        probe.decoding = "async";
        probe.fetchPriority = "low";
        probe.src = source;
      }
    });
  };

  const updateHeroImage = (game: LibraryGame, immediate = false): void => {
    // The ground under the layers stands for a game with no picture, or one
    // still being looked for, instead of a blank scene.
    refs.heroGround.classList.toggle("is-art-pending", artworkPending.has(game.id));
    const candidates = heroCandidates(game);
    const source = candidates[0] ?? "";
    const current = refs.heroLayers[activeHero];

    if (source && current.getAttribute("src") === source) {
      // Already this game's picture. It may have been hidden in the meantime —
      // a neighbour with no art fades the scene out but leaves the layer's
      // source in place — so coming back has to show it again, not just
      // conclude there is nothing to do.
      if (current.complete && current.naturalWidth > 0) {
        ++heroRequest;
        current.classList.add("is-active");
        refs.heroLayers[1 - activeHero].classList.remove("is-active");
        return;
      }
      if (current.classList.contains("is-active")) return;
    }

    // A game with no picture at all, or whose every picture failed, shows the
    // scene's own dark ground: a sourceless layer left visible is a broken
    // picture in Android's WebView, and the last game's wallpaper behind this
    // game's name would be a lie.
    const clear = (layer: HTMLImageElement) => {
      layer.onerror = null;
      layer.onload = null;
      layer.removeAttribute("src");
      layer.classList.remove("is-active");
    };

    if (immediate) {
      ++heroRequest;
      if (!source) {
        clear(current);
        return;
      }
      let fallbackIndex = 1;
      current.fetchPriority = "high";
      current.onload = () => primeNeighbourHeroes();
      current.onerror = () => {
        const fallback = candidates[fallbackIndex++];
        if (fallback) {
          current.src = fallback;
          return;
        }
        clear(current);
      };
      current.src = source;
      current.classList.add("is-active");
      refs.heroLayers[1 - activeHero].classList.remove("is-active");
      return;
    }

    const request = ++heroRequest;
    const nextIndex = 1 - activeHero;
    const next = refs.heroLayers[nextIndex];
    if (!source) {
      clear(next);
      current.classList.remove("is-active");
      return;
    }
    const reveal = () => {
      if (request !== heroRequest) {
        return;
      }
      next.classList.add("is-active");
      current.classList.remove("is-active");
      activeHero = nextIndex;
      primeNeighbourHeroes();
    };
    // Decoded before it is shown, so the crossfade never paints a picture
    // still being decoded — a visible stall on a phone, mid-fade.
    const revealDecoded = () => {
      if (request !== heroRequest) return;
      next.decode().then(reveal, reveal);
    };

    let fallbackIndex = 1;
    next.onload = revealDecoded;
    next.onerror = () => {
      if (request !== heroRequest) return;
      const fallback = candidates[fallbackIndex++];
      if (fallback) {
        next.src = fallback;
        return;
      }
      clear(next);
      current.classList.remove("is-active");
    };
    next.fetchPriority = "high";
    next.src = source;

    if (next.complete && next.naturalWidth > 0) {
      revealDecoded();
    }
  };

  /**
   * The browse bar and the rail heading. Both are derived from the same two
   * pieces of state — the source and the sort — so the row of sources, the
   * heading above the cards and the cards themselves can never drift apart.
   */
  const renderBrowseBar = (): void => {
    const segments = currentSegments();
    const activeId = currentSegmentId();
    const active = segments.find((segment) => segment.id === activeId) ?? segments[0];

    // The accessible name keeps the visible word intact, so "click Recent"
    // still hits this button under speech control.
    const sort = librarySort(state.browse.sort);
    refs.browseModeLabel.textContent = sort.label;
    if (refs.browseModeIcon.dataset.icon !== sort.icon) {
      refs.browseModeIcon.innerHTML = icon(sort.icon);
      refs.browseModeIcon.dataset.icon = sort.icon;
    }
    refs.browseMode.setAttribute("aria-label", t("app.browse.sortAria", { sort: sort.label }));

    const existing = Array.from(
      refs.browseSegments.querySelectorAll<HTMLButtonElement>(".browse-bar__segment"),
    );
    // Every selection redraws this bar, so the row is only rebuilt when the
    // sources themselves changed. Re-appending a button detaches it first,
    // which would drop the focus a controller or the keyboard is holding.
    const matchesCurrentOrder =
      existing.length === segments.length &&
      existing.every((button, index) => button.dataset.segmentId === segments[index].id);

    if (matchesCurrentOrder) {
      for (const [index, segment] of segments.entries()) {
        syncSegmentButton(existing[index], segment, segment.id === active?.id);
      }
    } else {
      const byId = new Map(existing.map((button) => [button.dataset.segmentId ?? "", button]));
      const fragment = document.createDocumentFragment();
      for (const segment of segments) {
        const button = byId.get(segment.id) ?? createSegmentButton();
        syncSegmentButton(button, segment, segment.id === active?.id);
        fragment.append(button);
      }
      refs.browseSegments.replaceChildren(fragment);
    }

    // The heading names the shelf on screen; a search overrides it, because
    // what is on the rail then is the search, not the source.
    const heading = state.query.trim() ? t("app.browse.searchResults") : (active?.label ?? t("app.browse.library"));
    refs.railTitle.textContent = heading;
    refs.cards.setAttribute("aria-label", heading);
  };

  const createSegmentButton = (): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "browse-bar__segment";

    const mark = document.createElement("span");
    mark.className = "browse-bar__segment-mark";
    mark.setAttribute("aria-hidden", "true");

    const label = document.createElement("span");
    label.className = "browse-bar__segment-label";

    button.append(mark, label);
    button.addEventListener("click", () => {
      const id = button.dataset.segmentId;
      if (id) selectSegment(id);
    });
    return button;
  };

  /** Every segment is the same two things: its source's mark, then its name. */
  const syncSegmentButton = (
    button: HTMLButtonElement,
    segment: BrowseSegment,
    selected: boolean,
  ): void => {
    button.dataset.segmentId = segment.id;
    button.dataset.kind = segment.kind;
    button.classList.toggle("is-active", selected);
    button.setAttribute("aria-pressed", String(selected));
    // A store or a plugin name comes from the backend, so it is set as text
    // and never interpolated into markup.
    const label = button.querySelector<HTMLElement>(".browse-bar__segment-label");
    if (label && label.textContent !== segment.label) label.textContent = segment.label;
    // The mark is Orivo's own markup (`source-marks.ts`), keyed by the id.
    const mark = button.querySelector<HTMLElement>(".browse-bar__segment-mark");
    if (mark && mark.dataset.mark !== segment.id) {
      mark.innerHTML = sourceMark(segment);
      mark.dataset.mark = segment.id;
    }
  };

  /**
   * Changing what the rail holds moves the hero with it: the selection is only
   * kept when the game is still on the new shelf, otherwise the shelf's first
   * game takes over rather than leaving the hero showing something the rail no
   * longer offers.
   */
  const applyBrowseChange = (options: { fromStart?: boolean } = {}): void => {
    const games = visibleGames();
    // A new order is read from its start: the game it puts first takes the
    // hero, rather than the old selection staying wherever it was reshuffled to.
    const kept = !options.fromStart && games.some((game) => game.id === state.selectedId);
    if (!kept) {
      state.selectedId = games[0]?.id ?? state.selectedId;
    }
    railFollowsSelection = true;
    renderSelection();
    if (isPhoneDeckActive()) {
      const idx = Math.max(0, games.findIndex((game) => game.id === state.selectedId));
      phoneDeck.goTo(idx, !kept);
      return;
    }
    if (!kept) {
      refs.cards.scrollTo?.({ left: 0, behavior: prefersReducedMotion() ? "auto" : "smooth" });
      return;
    }
    // The selection survived the change, so the rail must follow it rather than
    // rewind. Offset 0 is not even the start of the new shelf: the rail renders
    // a window centred on the selection, so it landed a couple of dozen cards
    // before the highlighted one, with nothing selected on screen.
    requestAnimationFrame(() => {
      Array.from(refs.cards.querySelectorAll<HTMLElement>(".game-card"))
        .find((card) => card.dataset.gameId === state.selectedId)
        ?.scrollIntoView({
          behavior: prefersReducedMotion() ? "auto" : "smooth",
          block: "nearest",
          inline: "nearest",
        });
    });
  };

  const selectSegment = (id: string): void => {
    if (currentSegmentId() === id) return;
    state.browse.source = id;
    applyBrowseChange();
  };

  const cycleSort = (): void => {
    state.browse.sort = nextLibrarySort(state.browse.sort);
    applyBrowseChange({ fromStart: true });
  };

  /**
   * Rage mode. It changes no data and filters nothing: the mark becomes the
   * spiral and the accent turns, and that is the whole feature for now.
   */
  const setRageMode = (rage: boolean): void => {
    state.browse.rage = rage;
    if (rage) document.body.dataset.mood = "rage";
    else delete document.body.dataset.mood;
    refs.rageToggle.setAttribute("aria-checked", String(rage));
    refs.rageToggle.classList.toggle("is-active", rage);
    refs.rageLabel.textContent = rage ? t("app.rage.label") : "Orivo";
    refs.brandMarkRing.hidden = rage;
    refs.brandMarkSpiral.hidden = !rage;

    // The spiral arrives spinning. Restarting the animation needs the class off,
    // a reflow, then the class on — the same three steps the hero title uses,
    // because re-adding a class the element already wears animates nothing.
    if (rage && !prefersReducedMotion()) {
      refs.brandMarkSpiral.classList.remove("brand-mark--arriving");
      void refs.brandMarkSpiral.offsetWidth;
      refs.brandMarkSpiral.classList.add("brand-mark--arriving");
    } else {
      refs.brandMarkSpiral.classList.remove("brand-mark--arriving");
    }
  };

  /**
   * The leftmost card the rail is showing, and where it sits in the rail's own
   * coordinates. Rendering a different window shifts every card by the width of
   * what was added or dropped in front of it; putting this card back where it
   * was puts the whole shelf back, because the games between them keep their
   * order and their widths.
   */
  const railAnchor = (): { id: string; offset: number; scrollLeft: number } | null => {
    const edge = refs.cards.scrollLeft;
    for (const card of refs.cards.querySelectorAll<HTMLButtonElement>(".game-card")) {
      const id = card.dataset.gameId;
      if (id && card.offsetLeft + card.offsetWidth > edge) {
        return { id, offset: card.offsetLeft, scrollLeft: edge };
      }
    }
    return null;
  };

  const renderCards = (targetStart?: number): LibraryGame[] => {
    const windowBefore = railWindowStart;
    const allVisible = visibleGames();
    const games = railGames(allVisible, targetStart);
    // Only a window that moved can shift the shelf under the eye, and reading
    // an offset forces a layout, so nothing is measured on an ordinary repaint.
    const anchor = windowBefore === railWindowStart ? null : railAnchor();

    if (games.length === 0) {
      if (!refs.cards.querySelector(".rail-empty")) {
        const empty = document.createElement("p");
        empty.className = "rail-empty";
        empty.textContent = t("app.rail.empty");
        refs.cards.replaceChildren(empty);
      }
      phoneDeck.sync({ windowStart: 0, totalCount: 0, selectedIndex: 0 });
      return games;
    }

    refs.cards.querySelector(".rail-empty")?.remove();

    const cardsById = new Map(
      Array.from(refs.cards.querySelectorAll<HTMLButtonElement>(".game-card")).map((card) => [
        card.dataset.gameId,
        card,
      ]),
    );
    const wanted = new Set(games.map((game) => game.id));

    // A card that leaves the rendered window goes, and nothing else is touched.
    // Rebuilding the whole rail used to detach every card, which cancels its
    // transitions: past the 48-card window the cover stopped growing from
    // portrait to landscape on selection, because the browser never saw the
    // class change happen — the node arrived already wearing the result.
    for (const [id, card] of cardsById) {
      if (!wanted.has(id ?? "")) {
        card.remove();
        cardsById.delete(id);
      }
    }

    // Whatever survived kept its relative order, so this walk only ever
    // inserts, and a card that stays put is never moved.
    let cursor = refs.cards.firstElementChild;
    const selectedIndex = games.findIndex((game) => game.id === state.selectedId);
    const focalIndex =
      railFollowsSelection && selectedIndex >= 0 ? selectedIndex : Math.floor(games.length / 2);
    for (const [index, game] of games.entries()) {
      const card = cardsById.get(game.id) ?? createGameCard();
      if (cursor === card) {
        cursor = cursor.nextElementSibling;
      } else {
        refs.cards.insertBefore(card, cursor);
      }
      // How far the card is from what is on screen decides what it fetches
      // and how urgently: the shelf starts at the selection, or at the centre
      // of a window the player scrolled to by hand.
      const distance = Math.abs(index - focalIndex);
      // Every visible layer in the phone vertical deck shows landscape art.
      const landscapeReach = isPhoneDeckActive() ? 3 : 1;
      const nearSelected = selectedIndex >= 0 && Math.abs(index - selectedIndex) <= landscapeReach;
      syncGameCard(card, game, distance, game.id === state.selectedId, nearSelected);
    }

    const globalSelected = Math.max(0, allVisible.findIndex((game) => game.id === state.selectedId));
    phoneDeck.sync({
      windowStart: railWindowStart,
      totalCount: allVisible.length,
      selectedIndex: globalSelected,
    });
    if (isPhoneDeckActive()) return games;

    if (!anchor) return games;
    const moved = Array.from(refs.cards.querySelectorAll<HTMLButtonElement>(".game-card")).find(
      (card) => card.dataset.gameId === anchor.id,
    );
    // A wrap from one end of the library to the other shares no card with the
    // window it left, and that one is meant to jump.
    if (moved) refs.cards.scrollLeft = anchor.scrollLeft + (moved.offsetLeft - anchor.offset);
    lastRailScrollLeft = refs.cards.scrollLeft;
    return games;
  };

  /**
   * Whether this machine has no way to run the game at all, because the store
   * publishes no build for it.
   *
   * This used to be a chip beside the hero ("Windows only"), which said the
   * same thing twice: the row announced the problem and the button underneath
   * still offered Play or Install as though there were none. The button is the
   * one control the answer belongs to, so it carries it alone and greys out.
   *
   * The judgement itself lives in `game-detail-model` — against this host's
   * OS, from the store's platform matrix, with the macOS answer only as a
   * fallback on a Mac — so the hero and the detail page can never disagree.
   */
  const blockedOnThisMachine = (game: LibraryGame): boolean =>
    isBlockedForHost(game, {
      epicSelfDownload: platformFeatures.epicSelfDownload,
      steamWindowsMacos: platformFeatures.steamWindowsMacos,
    });

  /**
   * What the button says instead of Play. It names what the game *does* run on
   * rather than assuming Windows: GOG sells Linux-only titles, and those have
   * no macOS build either, so "Windows only" would be a confident lie.
   */
  const blockedLabel = (game: LibraryGame): string =>
    blockedRunsOnLabel(game);

  const createGameCard = (): HTMLButtonElement => {
    const card = document.createElement("button");
    card.type = "button";
    card.className = "game-card";
    // An entry of the page's rail: left and right step between these.
    card.dataset.navItem = "";
    let pressedWhileDeployed = false;

    const media = document.createElement("span");
    media.className = "card-media";

    const portrait = document.createElement("img");
    portrait.className = "card-art card-art--portrait";
    portrait.alt = "";
    portrait.decoding = "async";

    const landscape = document.createElement("img");
    landscape.className = "card-art card-art--landscape";
    landscape.alt = "";
    landscape.decoding = "async";
    // Only the selected card shows its landscape art, so it is only marked
    // ready — and only then replaces the portrait — once it has loaded.
    landscape.addEventListener("load", () => landscape.classList.add("is-ready"));

    // What a card shows when no picture of the game could be had: its name,
    // which the aria-label already carries for whoever cannot see the card.
    const fallbackTitle = document.createElement("span");
    fallbackTitle.className = "card-fallback";
    fallbackTitle.setAttribute("aria-hidden", "true");
    const fallbackName = document.createElement("span");
    fallbackName.className = "card-fallback__title";
    const fallbackStatus = document.createElement("span");
    fallbackStatus.className = "card-fallback__status";
    fallbackStatus.textContent = t("app.card.findingArtwork");
    fallbackTitle.append(fallbackName, fallbackStatus);

    const progress = document.createElement("span");
    progress.className = "card-progress";
    progress.setAttribute("role", "progressbar");
    progress.setAttribute("aria-valuemin", "0");
    progress.setAttribute("aria-valuemax", "100");
    progress.setAttribute("aria-valuenow", "0");
    progress.hidden = true;
    const progressFill = document.createElement("span");
    progressFill.className = "card-progress__fill";
    progressFill.style.width = "0%";
    progress.append(progressFill);

    media.append(portrait, landscape, fallbackTitle, progress);

    // The art stands alone: no name overlay, no darkening gradient and no
    // playtime stamp. Everything about the game is in the hero above the rail,
    // and the title lives in the aria-label.
    card.append(media);
    // The tilt follows a mouse or a pen, never a touch (a finger is on the
    // card, there is nothing to look at it from) and never with motion reduced.
    let tiltFrame = 0;
    card.addEventListener("pointermove", (event) => {
      if (event.pointerType === "touch" || prefersReducedMotion()) return;
      const { clientX, clientY } = event;
      cancelAnimationFrame(tiltFrame);
      tiltFrame = requestAnimationFrame(() => {
        const box = card.getBoundingClientRect();
        if (box.width === 0 || box.height === 0) return;
        const x = Math.min(1, Math.max(0, (clientX - box.left) / box.width));
        const y = Math.min(1, Math.max(0, (clientY - box.top) / box.height));
        card.classList.add("is-tilting");
        card.style.setProperty("--tilt-x", `${((0.5 - y) * CARD_TILT_DEGREES).toFixed(2)}deg`);
        card.style.setProperty("--tilt-y", `${((x - 0.5) * CARD_TILT_DEGREES).toFixed(2)}deg`);
        card.style.setProperty("--glare-x", `${(x * 100).toFixed(1)}%`);
        card.style.setProperty("--glare-y", `${(y * 100).toFixed(1)}%`);
      });
    });
    card.addEventListener("pointerleave", () => {
      cancelAnimationFrame(tiltFrame);
      card.classList.remove("is-tilting");
      card.style.removeProperty("--tilt-x");
      card.style.removeProperty("--tilt-y");
    });
    card.addEventListener("focus", () => {
      const id = card.dataset.gameId;
      if (id && currentRoute.page === "library") selectGame(id, false);
    });
    card.addEventListener("mousedown", () => {
      const id = card.dataset.gameId;
      pressedWhileDeployed = id !== undefined && id === state.selectedId;
    });
    card.addEventListener("click", (event) => {
      // On phone landscape the vertical deck owns tap vs drag disambiguation;
      // keyboard activations (`detail === 0`) still pass through.
      if (phoneDeck.handlesPointer() && event.detail !== 0) return;
      const id = card.dataset.gameId;
      if (!id) return;
      if (pressedWhileDeployed) {
        // A second click on the deployed card opens its detail page.
        // Launching a game stays exclusive to the Play button so a
        // mis-click never starts a download or a Wine prefix.
        openGameDetail(id);
      } else {
        // First click just deploys the card; the user confirms with a
        // second click before navigation happens.
        selectGame(id, false);
      }
    });
    return card;
  };

  const syncGameCard = (
    card: HTMLButtonElement,
    game: LibraryGame,
    distance: number,
    selected: boolean,
    nearSelected: boolean,
  ): void => {
    const portrait = card.querySelector<HTMLImageElement>(".card-art--portrait");
    const landscape = card.querySelector<HTMLImageElement>(".card-art--landscape");
    const fallback = steamAssetUrl(game, "header.jpg");
    const fallbackName = card.querySelector<HTMLElement>(".card-fallback__title");
    if (fallbackName && fallbackName.textContent !== game.title) fallbackName.textContent = game.title;
    card.classList.toggle("is-art-pending", artworkPending.has(game.id));
    // Its files moved where no search found them: the card dims, the way a
    // game that is not installed reads.
    card.classList.toggle("is-missing", game.missing === true);
    const installing = game.installState === "installing";
    card.classList.toggle("is-installing", installing);
    const cardProgress = card.querySelector<HTMLElement>(".card-progress");
    if (cardProgress) {
      const percent =
        installing && typeof game.installPercent === "number"
          ? Math.min(100, Math.max(0, Math.round(game.installPercent)))
          : 0;
      cardProgress.hidden = !installing;
      cardProgress.setAttribute("aria-valuenow", String(percent));
      const fill = cardProgress.querySelector<HTMLElement>(".card-progress__fill");
      if (fill) fill.style.width = `${percent}%`;
    }

    card.dataset.gameId = game.id;
    // Spatial navigation verbs: A opens the game's page, Enter starts it.
    card.dataset.navOpen = game.id;
    card.dataset.navLaunch = game.id;
    card.classList.toggle("is-selected", selected);
    card.toggleAttribute("data-nav-selected", selected);
    card.setAttribute("aria-pressed", String(selected));
    card.setAttribute(
      "aria-label",
      game.missing
        ? `${t("app.card.openDetails", { title: game.title })} · ${t("app.card.notInstalled")}`
        : t("app.card.openDetails", { title: game.title }),
    );

    // The cards in view load first, the selected one before all of them.
    const priority = selected ? "high" : distance <= 6 ? "auto" : "low";
    assignCardImage(
      portrait,
      [game.coverUrl ?? "", game.heroUrl, fallback],
      priority,
      distance <= 6,
      () => card.classList.add("is-art-missing"),
    );
    if (portrait && !portrait.classList.contains("is-missing")) card.classList.remove("is-art-missing");
    // The landscape art is 1920 pixels wide and shown by one card at a time.
    // Fetching it for every card in the window was dozens of megabytes racing
    // the wallpaper, so only the selection and its two neighbours ask for it.
    if (nearSelected) {
      assignCardImage(
        landscape,
        [game.landscapeUrl ?? "", game.heroUrl, game.coverUrl ?? "", fallback],
        selected ? "high" : "low",
        true,
      );
    }
  };

  const hydrateLibraryMedia = (candidates: LibraryGame[]): void => {
    const request = libraryRequest;
    const seenIds = new Set<string>();
    const targets: Array<{ id: string; tokens: LibraryMediaTokens }> = [];

    for (const game of candidates) {
      if (targets.length >= MAX_LIBRARY_MEDIA_HYDRATION || seenIds.has(game.id)) {
        continue;
      }
      seenIds.add(game.id);
      const tokens = state.libraryMediaTokens.get(game.id);
      if (
        !tokens ||
        (!tokens.heroUrl && !tokens.coverUrl && !tokens.landscapeUrl && !tokens.logoUrl) ||
        pendingLibraryMediaIds.has(game.id)
      ) {
        continue;
      }
      pendingLibraryMediaIds.set(game.id, request);
      targets.push({ id: game.id, tokens });
    }

    if (targets.length === 0) {
      return;
    }

    void Promise.all(
      targets.map(async ({ id, tokens }) => {
        const [heroUrl, coverUrl, landscapeUrl, logoUrl] = await Promise.all([
          tokens.heroUrl ? resolveMediaUrl(tokens.heroUrl) : Promise.resolve(""),
          tokens.coverUrl ? resolveMediaUrl(tokens.coverUrl) : Promise.resolve(""),
          tokens.landscapeUrl ? resolveMediaUrl(tokens.landscapeUrl) : Promise.resolve(""),
          tokens.logoUrl ? resolveMediaUrl(tokens.logoUrl) : Promise.resolve(""),
        ]);
        return { id, heroUrl, coverUrl, landscapeUrl, logoUrl };
      }),
    )
      .then((resolved) => {
        if (request !== libraryRequest) {
          return;
        }
        const mediaById = new Map(resolved.map((media) => [media.id, media]));
        let changed = false;
        for (const game of state.games) {
          const media = mediaById.get(game.id);
          if (!media) {
            continue;
          }
          const heroUrl = media.heroUrl || game.heroUrl;
          const coverUrl = media.coverUrl || game.coverUrl;
          const landscapeUrl = media.landscapeUrl || game.landscapeUrl;
          const logoUrl = media.logoUrl || game.logoUrl || "";
          if (
            heroUrl !== game.heroUrl ||
            coverUrl !== game.coverUrl ||
            landscapeUrl !== game.landscapeUrl ||
            logoUrl !== game.logoUrl
          ) {
            game.heroUrl = heroUrl;
            game.coverUrl = coverUrl;
            game.landscapeUrl = landscapeUrl;
            game.logoUrl = logoUrl;
            changed = true;
          }
        }
        if (changed) {
          renderSelection();
        }
      })
      .catch(() => {
        // A cache token is optional presentation data. Keep the stable
        // fallback artwork if a single asset cannot be resolved.
      })
      .finally(() => {
        for (const { id } of targets) {
          if (pendingLibraryMediaIds.get(id) === request) {
            pendingLibraryMediaIds.delete(id);
          }
        }
      });
  };

  /** Close the "how to start this" list, if it is open. */
  const closeLaunchMenu = (): void => {
    refs.playLaunchMenu.hidden = true;
    refs.playLaunchMenu.replaceChildren();
  };

  /**
   * Whether Install asks the host where this game can be got rather than
   * asking a store's client to download it: on iOS, a Steam game always — its
   * Steam page is there — and a GOG or Epic game too, since the App Store may
   * sell its iPhone version (Fortnite) and Playport may take the PC one.
   */
  const hasStoreChoices = (game: LibraryGame): boolean =>
    platformFeatures.storeChoices &&
    !game.launchable &&
    (game.source === "steam" ||
      (platformFeatures.appStoreVersions && (game.source === "epic" || game.source === "gog")) ||
      (playportInstalled && playportTakes(game)));

  /**
   * "Install" on a device that installs nothing: the host says where the game
   * can be got instead (`store-choices.ts`). One answer opens straight away;
   * several are offered in the menu beside the button that asked, the way Play
   * offers two ways to start a game.
   */
  const offerStoreChoices = async (
    gameId: string,
    menu: HTMLElement,
    closeMenu: () => void,
  ): Promise<void> => {
    let choices: StoreChoice[];
    try {
      choices = await storeChoices.list(gameId);
    } catch (error) {
      showToast(messageFromError(error, t("app.store.lookupFailed")));
      return;
    }
    const open = (choice: StoreChoice): void => {
      closeMenu();
      void storeChoices
        .open(gameId, choice.id)
        // The game opened, so the host now offers Play on its card.
        .then((opened) => (opened ? refreshLibrary() : undefined))
        .catch((error) => {
          showToast(messageFromError(error, t("app.store.openFailed")));
        });
    };
    if (choices.length === 0) {
      showToast(t("app.store.nowhere"));
      return;
    }
    if (choices.length === 1) {
      open(choices[0]);
      return;
    }
    fillStoreChoiceMenu(menu, choices, open);
    menu.hidden = false;
    menu.querySelector<HTMLButtonElement>("button")?.focus();
  };

  /**
   * Install menu for a Windows-only Epic game on macOS: checks Whisky's
   * readiness in Rust and displays a compact "PC version" row with a status
   * pill (Ready / Whisky missing).
   */
  const offerEpicPcInstall = async (
    game: LibraryGame,
    menu: HTMLElement,
    closeMenu: () => void,
  ): Promise<void> => {
    let status: EpicPcRunnerStatus;
    try {
      status = await epicPcInstall.status();
    } catch (error) {
      showToast(messageFromError(error, t("app.epicPc.statusFailed")));
      return;
    }
    fillEpicPcInstallMenu(menu, status, (chooseFolder) => {
      closeMenu();
      showToast(t("app.launch.startingDownload", { title: game.title }));
      void epicPcInstall
        .install(game.id, chooseFolder)
        .then(() => {
          startInstallWatch(INSTALL_WATCH_GRACE_TICKS);
        })
        .catch((error) => {
          if (String(error).toLowerCase() === "cancelled") return;
          showToast(messageFromError(error, t("app.launch.failed", { title: game.title })));
        });
    });
    menu.hidden = false;
    menu.querySelector<HTMLButtonElement>("button")?.focus();
  };

  const offerSteamPcInstall = async (
    game: LibraryGame,
    menu: HTMLElement,
    closeMenu: () => void,
  ): Promise<void> => {
    let status: SteamPcRunnerStatus;
    try {
      status = await steamPcInstall.status();
    } catch (error) {
      showToast(messageFromError(error, t("app.epicPc.statusFailed")));
      return;
    }
    fillSteamPcInstallMenu(menu, status, () => {
      closeMenu();
      showToast(t("app.launch.startingDownload", { title: game.title }));
      void steamPcInstall
        .install(game.id)
        .then(() => {
          startInstallWatch(INSTALL_WATCH_GRACE_TICKS);
        })
        .catch((error) => {
          if (String(error).toLowerCase() === "cancelled") return;
          showToast(messageFromError(error, t("app.launch.failed", { title: game.title })));
        });
    });
    menu.hidden = false;
    menu.querySelector<HTMLButtonElement>("button")?.focus();
  };

  const renderSelection = (immediateHero = false): void => {
    renderLibraryOnboarding();
    // With no games there is no selection to render. Everything below reads
    // `selectedGame()`, which has to answer with something — so letting it run
    // here is what used to paint a fixture's hero over an empty library.
    if (!libraryLoaded || libraryIsEmpty()) {
      return;
    }

    const game = selectedGame();
    const titleChanged = refs.title.textContent !== game.title;
    if (!visibleGames().some((candidate) => candidate.id === state.selectedId)) {
      state.selectedId = game.id;
      railFollowsSelection = true;
    }

    // The pill is the genre and only the genre. "Library" is what the backend
    // returns when nothing published one, so it is an absence, not a label:
    // printing it put a word on the artwork that told the player nothing.
    refs.genre.textContent = knownGenre(game.genre);
    refs.genre.hidden = refs.genre.textContent === "";
    // A game that is not installed any more says so in the meta line, where
    // the eye already reads what kind of game it is.
    refs.missing.hidden = game.missing !== true;
    refs.heroMedia.classList.toggle("is-missing", game.missing === true);
    refs.title.textContent = game.title;
    updateHeroLogo(game);
    if (titleChanged && !immediateHero && !prefersReducedMotion()) {
      refs.title.classList.remove("is-changing");
      void refs.title.offsetWidth;
      refs.title.classList.add("is-changing");
    }
    const isSteamInstallable = game.source === "steam" && !game.launchable;
    // Epic is the one connected store that will accept an install request from
    // Orivo, so it is the one that gets a live Install button here — where its
    // launcher can be asked, which an iPhone never can.
    const isEpicInstallable =
      game.source === "epic" &&
      game.installState === "not-installed" &&
      !platformFeatures.storeChoices;
    const isEpicInstalling = game.installState === "installing";
    const offersStoreChoices = hasStoreChoices(game);
    const isLocatable = isLocatableGame(game);
    // A game with no build for this machine's OS cannot be played or installed
    // here whatever its store client would accept, so the button says which
    // and goes quiet.
    const blocked = blockedOnThisMachine(game);
    // A download already running is not a second install to start, so the
    // button reports it rather than offering to queue another. It says so with
    // `aria-disabled` rather than with the property: a greyed Play still takes
    // focus, which is how the arrow keys reach it from the rail below and read
    // the reason out of its label, while a press on it stays as quiet as the
    // `disabled` attribute used to make it.
    const quiet =
      blocked ||
      (!game.launchable &&
        !isSteamInstallable &&
        !isEpicInstallable &&
        !isEpicInstalling &&
        !isLocatable &&
        !offersStoreChoices);
    if (quiet) refs.playButton.setAttribute("aria-disabled", "true");
    else refs.playButton.removeAttribute("aria-disabled");
    // The button doubles as the progress bar, so it keeps its size and place
    // rather than being swapped for a separate control mid-download.
    const fill = refs.playButton.querySelector<HTMLElement>(".play-button__fill");
    if (fill) {
      const percent =
        isEpicInstalling && typeof game.installPercent === "number"
          ? Math.min(100, Math.max(0, game.installPercent))
          : null;
      fill.hidden = percent === null;
      fill.style.width = percent === null ? "0%" : `${percent}%`;
      refs.playButton.classList.toggle("is-downloading", percent !== null);
    }
    refs.playButton.title = isEpicInstalling && game.metadata ? game.metadata : "";
    // Greyed rather than merely disabled: a dead Play button reads as a bug,
    // and this one is reporting a fact about the game.
    refs.playButton.classList.toggle("is-blocked", blocked);
    refs.playButton.setAttribute(
      "aria-label",
      blocked
        ? t("app.play.aria.blocked", {
            title: game.title,
            host: HOST_NAMES[game.hostPlatform ?? "macos"] ?? "macOS",
          })
        : game.launchable
          ? t("app.play.aria.play", { title: game.title })
          : isLocatable
            ? t("app.play.aria.locate", { title: game.title })
          : offersStoreChoices
            ? t("app.play.aria.install", { title: game.title })
            : isSteamInstallable
              ? t("app.play.aria.installSteam", { title: game.title })
              : isEpicInstallable
                ? t("app.play.aria.installEpic", { title: game.title })
                : isEpicInstalling
                  ? t("app.play.aria.downloading", { title: game.title })
                  : t("app.play.aria.unavailable", { title: game.title }),
    );
    // What pressing it does decides how it looks (styles.css, `data-kind`):
    // the scene's one call to action is vivid only when it will start something.
    const kind: PlayButtonKind = blocked
      ? "blocked"
      : game.launchable
        ? playKindFor(game)
        : isLocatable
          ? "locate"
        : isSteamInstallable || isEpicInstallable || offersStoreChoices
          ? "install"
          : isEpicInstalling
            ? "downloading"
            : "unavailable";
    if (refs.playButton.dataset.kind !== kind) {
      refs.playButton.dataset.kind = kind;
      const glyph = refs.playButton.querySelector<HTMLElement>(".play-button__icon");
      if (glyph) glyph.innerHTML = PLAY_BUTTON_ICONS[kind] ? icon(PLAY_BUTTON_ICONS[kind]) : "";
    }
    const playLabel = refs.playButton.querySelector<HTMLElement>(".play-button__label");
    if (playLabel) {
      playLabel.textContent =
        kind === "blocked"
          ? blockedLabel(game)
          : kind === "downloading"
            ? typeof game.installPercent === "number"
              ? t("app.play.downloadingPercent", { percent: game.installPercent })
              : t("app.playButton.downloading")
            : PLAY_BUTTON_LABELS[kind];
    }
    updateHeroImage(game, immediateHero);
    updatePlayAmbient(game);
    primeNeighbourLogos();
    renderBrowseBar();
    const renderedCards = renderCards();
    renderLaunchFeedback();
    hydrateLibraryMedia([game, ...renderedCards]);
  };

  const selectGame = (id: string, scroll = true): void => {
    if (!state.games.some((game) => game.id === id)) {
      return;
    }

    state.selectedId = id;
    railFollowsSelection = true;
    // The list was about *that* game. Left and right on Play change the game
    // under it, so an open list would be answering a question nobody asked.
    closeLaunchMenu();
    renderSelection();

    if (isPhoneDeckActive()) {
      if (scroll) {
        const idx = Math.max(0, visibleGames().findIndex((game) => game.id === id));
        phoneDeck.goTo(idx);
      }
      return;
    }

    if (scroll) {
      requestAnimationFrame(() => {
        const card = Array.from(refs.cards.querySelectorAll<HTMLElement>(".game-card")).find(
          (candidate) => candidate.dataset.gameId === id,
        );
        if (!card) return;
        const reveal = (): void =>
          card.scrollIntoView({
            behavior: prefersReducedMotion() ? "auto" : "smooth",
            block: "nearest",
            inline: "nearest",
          });
        reveal();
        // The card is still growing into its selected width and the one it took
        // over from still shrinking, so the scroll above measured a layout the
        // rail is about to leave: stepping fast, it stopped short and left the
        // next game half hidden. Once the growth settles, measure again.
        const settle = (event: TransitionEvent): void => {
          if (event.propertyName !== "flex-basis") return;
          card.removeEventListener("transitionend", settle);
          card.removeEventListener("transitioncancel", settle);
          if (event.type === "transitionend" && state.selectedId === id) reveal();
        };
        card.addEventListener("transitionend", settle);
        card.addEventListener("transitioncancel", settle);
      });
    }
  };

  const moveSelection = (direction: 1 | -1): void => {
    const games = visibleGames();
    if (games.length === 0) {
      return;
    }

    const currentIndex = Math.max(0, games.findIndex((game) => game.id === state.selectedId));
    const nextIndex = (currentIndex + direction + games.length) % games.length;
    selectGame(games[nextIndex].id);
  };

  const closeLibraryMenu = (): void => {
    state.libraryMenuOpen = false;
    refs.libraryMenu.hidden = true;
    refs.libraryMenuButton.setAttribute("aria-expanded", "false");
    refs.topbar.classList.remove("is-library-menu-open");
  };

  const libraryMenuItems = (): HTMLButtonElement[] =>
    Array.from(refs.libraryMenu.querySelectorAll<HTMLButtonElement>("[role='menuitem']:not(:disabled)"));

  const focusLibraryMenuItem = (edge: "first" | "last"): void => {
    const items = libraryMenuItems();
    (edge === "first" ? items[0] : items.at(-1))?.focus();
  };

  // The Steam account status only loads once Settings has been visited, so the
  // library itself is the reliable witness that a Steam source is connected.
  const steamSourceConnected = (): boolean =>
    state.steamAccount.status?.connected === true ||
    state.games.some((game) => game.source === "steam");

  // Same rule for every other store: a synced game is proof the account was
  // connected, even before Settings has loaded its status list.
  const renderLibrarySources = (): void => {
    const list = refs.librarySourceList;
    list.replaceChildren();

    if (steamSourceConnected()) {
      const steam = document.createElement("button");
      steam.type = "button";
      steam.className = "library-source-action";
      steam.setAttribute("role", "menuitem");
      steam.dataset.libraryAction = "source-steam";
      steam.innerHTML =
        `<span class="library-source-action__icon library-source-action__icon--library" aria-hidden="true">${icon("steam")}</span>` +
        `<span class="library-source-action__copy"><strong>Steam</strong><small>${t("app.librarySource.steamHint")}</small></span>` +
        icon("chevron-right", "library-source-action__chevron");
      list.append(steam);
    }

    // Connected stores are deliberately not listed here. They live in
    // Settings › Libraries & Sources, which is where they can actually be
    // managed; repeating them in this menu made it long without adding an
    // action beyond "sync now".

    renderWinlatorReview(list);
    renderConsoleReview(list);
  };

  /**
   * One confirmation, for either source that turns a file in a shared folder into
   * a card. Everything in it came out of such a file, so all of it goes in through
   * `textContent`: `innerHTML` would let a file name write markup.
   */
  const renderSourceReview = (
    list: HTMLElement,
    review: {
      heading: string;
      prompt: string;
      /** One line about the source itself, above the files it found. */
      note?: string | null;
      entries: SourceReviewEntry[];
      importAction: string;
      dismissAction: string;
    },
  ): void => {
    const heading = document.createElement("p");
    heading.className = "library-source-menu__label";
    heading.textContent = review.heading;
    const prompt = document.createElement("p");
    prompt.className = "library-source-review__prompt";
    prompt.textContent = review.prompt;
    if (review.note) {
      const note = document.createElement("small");
      note.className = "library-source-review__note";
      note.textContent = review.note;
      prompt.append(note);
    }
    const found = document.createElement("ul");
    found.className = "library-source-review__list";
    for (const entry of review.entries) {
      const item = document.createElement("li");
      const title = document.createElement("strong");
      title.textContent = entry.title;
      // The file and its folder: the title is whatever the file says, so this is
      // the part the user can actually go and check.
      const origin = document.createElement("span");
      origin.className = "library-source-review__origin";
      origin.textContent = entry.origin;
      item.append(title, origin);
      if (entry.collision) {
        const collision = document.createElement("span");
        collision.className = "library-source-review__collision";
        collision.textContent = entry.collision;
        item.append(collision);
      }
      found.append(item);
    }

    const add = document.createElement("button");
    add.type = "button";
    add.className = "library-source-action library-source-action--review";
    add.setAttribute("role", "menuitem");
    add.dataset.libraryAction = review.importAction;
    const addCopy = document.createElement("span");
    addCopy.className = "library-source-action__copy";
    const addLabel = document.createElement("strong");
    // The count is the list's, not a separate number: the button imports exactly
    // the rows above it, and saying so with the same value is what keeps that true.
    addLabel.textContent =
      review.entries.length === 1
        ? t("app.review.addOne")
        : t("app.review.addMany", { count: review.entries.length });
    addCopy.append(addLabel);
    add.append(addCopy);

    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "library-source-action library-source-action--review";
    dismiss.setAttribute("role", "menuitem");
    dismiss.dataset.libraryAction = review.dismissAction;
    const dismissCopy = document.createElement("span");
    dismissCopy.className = "library-source-action__copy";
    const dismissLabel = document.createElement("strong");
    dismissLabel.textContent = t("app.review.notNow");
    dismissCopy.append(dismissLabel);
    dismiss.append(dismissCopy);

    list.append(heading, prompt, found, add, dismiss);
  };

  const renderWinlatorReview = (list: HTMLElement): void => {
    const review = state.winlatorReview;
    if (!review || review.shortcuts.length === 0) {
      return;
    }
    const { entries } = winlatorReviewList(review.shortcuts, review.folderLabel);
    renderSourceReview(list, {
      heading: review.folderLabel ? `Winlator · ${review.folderLabel}` : "Winlator",
      prompt: winlatorReviewPrompt(review.shortcuts),
      entries,
      importAction: "winlator-import",
      dismissAction: "winlator-dismiss",
    });
  };

  const renderConsoleReview = (list: HTMLElement): void => {
    const review = state.consoleReview;
    if (!review || review.roms.length === 0) {
      return;
    }
    const { entries } = consoleReviewList(review.roms, review.folderLabel);
    renderSourceReview(list, {
      heading: review.folderLabel
        ? `${review.emulatorLabel} · ${review.folderLabel}`
        : review.emulatorLabel,
      prompt: consoleReviewPrompt(review.roms, review.emulatorLabel),
      // What the emulator's own install looks like from here. A game is about to
      // be handed to that app, so who put it on the device is worth a line.
      note: consoleEmulatorNote(review),
      entries,
      importAction: "console-import",
      dismissAction: "console-dismiss",
    });
  };

  const setLibraryMenuOpen = (open: boolean, focus?: "first" | "last", restoreFocus = false): void => {
    state.libraryMenuOpen = open;
    refs.libraryMenu.hidden = !open;
    refs.libraryMenuButton.setAttribute("aria-expanded", String(open));
    refs.topbar.classList.toggle("is-library-menu-open", open);
    if (open) {
      renderLibrarySources();
    }

    if (open && focus) {
      requestAnimationFrame(() => focusLibraryMenuItem(focus));
    } else if (!open && restoreFocus) {
      refs.libraryMenuButton.focus();
    }
  };

  /**
   * Epic never calls back while it downloads, so Orivo measures the launcher's
   * own manifests itself. Refreshing the library re-reads them, which is what
   * makes the percentage move — including for a download the user started in
   * the Epic launcher rather than here.
   */
  const startInstallWatch = (graceTicks = 0): void => {
    if (installWatchTimer !== null) return;
    // Epic takes a few seconds to write its pending manifest and create the
    // folder, so a watch started by an explicit Install click waits that out
    // rather than concluding after one empty tick that nothing is happening.
    let remainingGrace = graceTicks;
    const tick = async (): Promise<void> => {
      installWatchTimer = null;
      await refreshLibrary();
      const inFlight = state.games.some(
        (game) => game.installState === "installing",
      );
      if (inFlight) remainingGrace = 0;
      // Stop as soon as nothing is in flight: an idle library must not keep
      // re-reading the disk every few seconds forever.
      if (inFlight || remainingGrace-- > 0) {
        installWatchTimer = window.setTimeout(
          () => void tick(),
          INSTALL_WATCH_MS,
        );
      }
    };
    installWatchTimer = window.setTimeout(() => void tick(), INSTALL_WATCH_MS);
  };

  const stopInstallWatch = (): void => {
    if (installWatchTimer !== null) window.clearTimeout(installWatchTimer);
    installWatchTimer = null;
  };

  /**
   * The artwork the scene was just given, decoded — or failed, which is an
   * answer too. The startup animation waits for this (briefly), so what it
   * uncovers is the picture rather than the dark surface the picture lands on.
   */
  const heroArtworkSettled = (): Promise<void> =>
    Promise.all(
      refs.heroLayers
        .filter((layer) => layer.getAttribute("src") && !layer.complete)
        .map(
          (layer) =>
            new Promise<void>((resolve) => {
              layer.addEventListener("load", () => resolve(), { once: true });
              layer.addEventListener("error", () => resolve(), { once: true });
            }),
        ),
    ).then(() => undefined);

  /** The first library answer is what the startup animation waits for. Once. */
  let bootSplashReleased = false;
  const releaseBootSplash = (): void => {
    if (bootSplashReleased) return;
    bootSplashReleased = true;
    options.bootSplash?.release(heroArtworkSettled());
  };

  const refreshLibrary = async (importedId?: string): Promise<void> => {
    // A library refresh mutates state every page reads, not just the Library
    // DOM, so it is deliberately *not* gated on the Library page still being
    // active: an import that lands after the user clicked Store must still be
    // applied. The generation check stays, so an older load never clobbers a
    // newer one.
    const request = ++libraryRequest;
    const library = await loadLibrary();
    if (request !== libraryRequest) {
      return;
    }
    if (!library) {
      // The catalogue could not be read at all. The page has to stop waiting,
      // and the failure is said out loud rather than dressed up as an empty
      // library — the welcome screen's actions are the right ones either way.
      if (!libraryLoaded) {
        libraryLoaded = true;
        renderSelection();
        releaseBootSplash();
      }
      showToast(t("app.library.readFailed"));
      return;
    }

    state.games = library.games;
    state.libraryMediaTokens = library.mediaTokens;
    pendingLibraryMediaIds.clear();
    const previousSelectedId = state.selectedId;
    state.selectedId = library.games.some((game) => game.id === importedId)
      ? importedId!
      : library.games.some((game) => game.id === state.selectedId)
        ? state.selectedId
        : library.games[0]?.id ?? "";
    if (importedId || state.selectedId !== previousSelectedId) {
      railFollowsSelection = true;
    }
    // Set before the render: it is what lets the Library commit to showing
    // either the scene or the welcome screen instead of holding its backdrop.
    libraryLoaded = true;
    renderSelection();
    releaseBootSplash();
    // The Accounts cards state how many games each source brought in, so a
    // sync or a scan that lands while they are on screen updates the number.
    renderSteamSourceRow();
    renderSourceAccountsPanel();
    renderGameFoldersCard();
    // A download started in the Epic launcher is just as real as one started
    // here, so the watch follows the data rather than the click.
    if (state.games.some((game) => game.installState === "installing")) {
      startInstallWatch();
    } else {
      stopInstallWatch();
    }
    // A pending Wine attachment cannot resolve its game until the library has
    // arrived, so the Wine plugin detail re-renders as soon as it does.
    if (currentPluginView() === "wine") {
      renderWineSettingsPanel();
    }
  };

  /** The PC a phone streams from through Moonlight (`moonlight_android.rs`). */
  const loadMoonlightStream = async (): Promise<void> => {
    const input = root.querySelector<HTMLInputElement>("#moonlight-pc-name");
    if (!input || !isTauriRuntime()) return;
    try {
      const settings = await invoke<{ pcName?: string }>("get_moonlight_stream_settings");
      if (document.activeElement !== input) input.value = settings?.pcName ?? "";
    } catch {
      // The field stays empty, which is what "not set up" looks like anyway.
    }
  };

  const saveMoonlightStream = async (): Promise<void> => {
    const input = root.querySelector<HTMLInputElement>("#moonlight-pc-name");
    const status = root.querySelector<HTMLElement>("#moonlight-stream-status");
    if (!input) return;
    try {
      const settings = await invoke<{ pcName?: string }>("set_moonlight_stream_settings", {
        pcName: input.value,
      });
      input.value = settings?.pcName ?? "";
      if (status) {
        status.textContent = settings?.pcName
          ? t("app.streaming.pcOffer", { name: settings.pcName })
          : t("app.streaming.off");
      }
      // Every card's menu changes with this, so the library is read again.
      void refreshLibrary();
    } catch (error) {
      if (status) status.textContent = messageFromError(error, t("app.streaming.nameSaveFailed"));
    }
  };

  /**
   * The games installed on the phone as apps of their own (`android_games.rs`).
   * Asked after the first library load and whenever Orivo returns to the
   * foreground; never more than once every twenty seconds, because a phone
   * that flips between apps would otherwise re-read its whole app list on
   * every flip.
   */
  let phoneGamesAskedAt = 0;
  const syncPhoneGames = (): void => {
    if (!isTauriRuntime() || !/\bAndroid\b/.test(navigator.userAgent)) return;
    const now = Date.now();
    if (now - phoneGamesAskedAt < PHONE_GAMES_INTERVAL_MS) return;
    phoneGamesAskedAt = now;
    void invoke<{ changed?: boolean }>("sync_android_games")
      .then((result) => {
        if (result?.changed) void refreshLibrary();
      })
      .catch((error: unknown) => {
        // The library still has every other game; a phone that refuses the
        // list is worth one line in the log, not a toast on every return.
        console.warn("orivo: the phone's games could not be listed", error);
      });
  };

  const importGame = async (): Promise<void> => {
    closeLibraryMenu();
    if (!isTauriRuntime()) {
      showToast(t("app.import.desktopOnly"));
      return;
    }

    try {
      const result = await invoke<unknown>("import_game");
      const importedId = readImportedId(result);
      const importedIds = readImportedIds(result, importedId);
      await refreshLibrary(importedId);
      if (importedIds.length > 0) {
        const added =
          importedIds.length === 1
            ? t("app.import.added")
            : t("app.import.addedMany", { count: importedIds.length });
        const failed = readFailedImports(result);
        showToast(
          failed === 0
            ? added
            : `${added} ${failed === 1 ? t("app.import.skippedOne") : t("app.import.skippedMany", { count: failed })}`,
        );
        // A manual import rarely ships its own artwork, so look one up in the
        // background and refresh the cards as it lands.
        fetchArtworkFor(importedIds, importedId);
      }
    } catch (error) {
      showToast(messageFromError(error, t("app.import.failed")));
    }
  };

  const chooseGameFolder = async (): Promise<void> => {
    closeLibraryMenu();
    if (!isTauriRuntime()) {
      showToast(t("app.folder.desktopOnly"));
      return;
    }

    try {
      // Null means the dialog was cancelled. Otherwise the host is scanning now,
      // and the GAME_FOLDER_SCANNED_EVENT listener reports what it added.
      const folder = await invoke<string | null>("choose_game_folder");
      if (folder) {
        showToast(t("app.folder.looking", { folder }));
        void loadGameFolders();
      }
    } catch (error) {
      showToast(messageFromError(error, t("app.folder.useFailed")));
    }
  };

  /**
   * Artwork for freshly added cards, a few lookups at a time so a folder of
   * fifty shortcuts does not fire fifty requests at once. Best-effort: a game
   * with no online match keeps its placeholder.
   */
  const fetchArtworkFor = (gameIds: string[], selectId?: string): void => {
    const queue = [...gameIds];
    const worker = async (): Promise<void> => {
      for (let gameId = queue.shift(); gameId; gameId = queue.shift()) {
        try {
          await invoke("fetch_game_artwork", { gameId, force: false });
          await refreshLibrary(selectId);
        } catch {
          // Nothing found for this one; the next still gets its turn.
        }
      }
    };
    for (let index = 0; index < Math.min(3, queue.length); index += 1) void worker();
  };

  const loadGameFolders = async (): Promise<void> => {
    if (!isTauriRuntime() || !platformFeatures.localRunners) {
      gameFolders = [];
    } else {
      try {
        gameFolders = readGameFolders(await invoke<unknown>("list_game_folders"));
      } catch {
        // A host from before the list existed: the row still adds a folder.
        gameFolders = [];
      }
    }
    renderGameFolders();
  };

  const renderGameFolders = (): void => {
    renderGameFoldersPanel(
      refs.gameFoldersPanel,
      gameFolders,
      isTauriRuntime() && platformFeatures.localRunners,
    );
    renderGameFoldersCard();
  };

  /**
   * The games folders as one more card in the Accounts grid: what they
   * brought in, and the list itself one click away underneath, the way
   * Steam's sign-in opens under its card. No folder yet: the card adds one.
   */
  const renderGameFoldersCard = (): void => {
    const container = root.querySelector<HTMLElement>("#game-folders-card");
    const inline = root.querySelector<HTMLElement>("#game-folders-inline");
    if (!container || !inline) return;
    const offered = isTauriRuntime() && platformFeatures.localRunners;
    container.hidden = !offered;
    if (!offered) {
      container.replaceChildren();
      inline.hidden = true;
      return;
    }
    const label = t("app.menu.gamesFolder");
    const hasFolders = gameFolders.length > 0;
    const { row, actions } = sourceRowElement("folders", label, icon("folder"), hasFolders);
    // A card of the grid, not a store: the stores' row selector must not see it.
    delete row.dataset.sourceRow;
    row.dataset.folderCard = "";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "source-account-row__account";
    const name = document.createElement("span");
    name.className = "source-account-row__account-name";
    if (hasFolders) {
      const count = gameCountLabel(sourceGameCount(state.games, ["local"]));
      button.dataset.gameFolderAction = "manage";
      button.classList.add("source-account-row__account--count");
      button.setAttribute("aria-expanded", String(!inline.hidden));
      button.setAttribute("aria-label", `${label} · ${count} — ${t("app.folder.manage")}`);
      button.title = t("app.folder.manage");
      name.classList.add("provider-health", "provider-health--available");
      name.textContent = count;
    } else {
      button.dataset.gameFolderAction = "add";
      name.textContent = t("app.folder.addShort");
      button.setAttribute("aria-label", t("app.folder.add"));
    }
    button.append(name);
    actions.append(button);
    container.replaceChildren(row);
  };

  const rescanGameFolder = (folderId: string): void => {
    closeLibraryMenu();
    const folder = gameFolders.find((entry) => entry.id === folderId);
    if (!folder) return;
    showToast(t("app.folder.looking", { folder: folder.label }));
    void invoke("scan_game_folders", { folderId }).catch((error: unknown) => {
      showToast(messageFromError(error, t("app.folder.useFailed")));
    });
  };

  const removeGameFolder = async (folderId: string): Promise<void> => {
    const folder = gameFolders.find((entry) => entry.id === folderId);
    try {
      gameFolders = readGameFolders(await invoke<unknown>("remove_game_folder", { folderId }));
      renderGameFolders();
      if (folder) showToast(t("app.folder.removed", { folder: folder.label }));
    } catch (error) {
      showToast(messageFromError(error, t("app.folder.removeFailed")));
    }
  };

  const connectWinlatorExportFolder = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      closeLibraryMenu();
      showToast(t("app.folder.connectUnavailable"));
      return;
    }

    try {
      const answer = normaliseWinlatorExportFolder(
        await invoke<unknown>("connect_winlator_export_folder"),
      );
      if (!answer) {
        closeLibraryMenu();
        showToast(t("app.folder.readFailed"));
        return;
      }
      const waiting = winlatorShortcutsToOffer(answer);
      state.winlatorReview = waiting.length
        ? { token: answer.token, folderLabel: answer.folderLabel, shortcuts: waiting }
        : null;
      // Nothing was imported: the host found shortcuts and is asking. The menu
      // stays open, now carrying that question, instead of closing on a toast
      // the user would have to act on from memory.
      if (state.winlatorReview) {
        setLibraryMenuOpen(true);
      } else {
        closeLibraryMenu();
      }
      showToast(answer.message);
    } catch (error) {
      closeLibraryMenu();
      showToast(messageFromError(error, t("app.folder.connectFailed")));
    }
  };

  const importWinlatorShortcuts = async (): Promise<void> => {
    const review = state.winlatorReview;
    if (!review || !isTauriRuntime()) {
      return;
    }
    closeLibraryMenu();
    state.winlatorReview = null;
    try {
      const result = normaliseWinlatorImportResult(
        await invoke<unknown>("import_winlator_shortcuts", {
          // The list's own token: the host refuses an answer that belongs to a
          // scan it has already replaced.
          token: review.token,
          gameRefs: review.shortcuts.map((shortcut) => shortcut.gameRef),
        }),
      );
      if (!result) {
        showToast(t("app.winlator.addFailed"));
        return;
      }
      if (result.importedIds.length > 0) {
        await refreshLibrary(result.importedIds[0]);
      }
      showToast(result.message);
    } catch (error) {
      showToast(messageFromError(error, t("app.winlator.addFailed")));
    }
  };

  const connectConsoleRomFolder = async (emulator: string): Promise<void> => {
    if (!isTauriRuntime()) {
      closeLibraryMenu();
      showToast(t("app.folder.connectUnavailable"));
      return;
    }

    try {
      const answer = normaliseConsoleRomFolder(
        await invoke<unknown>("connect_console_rom_folder", { emulator }),
      );
      if (!answer) {
        closeLibraryMenu();
        showToast(t("app.folder.readFailed"));
        return;
      }
      const waiting = consoleRomsToOffer(answer);
      state.consoleReview = waiting.length
        ? {
            token: answer.token,
            emulator: answer.emulator,
            emulatorLabel: answer.emulatorLabel,
            emulatorInstalled: answer.emulatorInstalled,
            emulatorInstaller: answer.emulatorInstaller,
            folderLabel: answer.folderLabel,
            roms: waiting,
          }
        : null;
      // Nothing was imported: the host found files and is asking. The menu stays
      // open, now carrying that question, instead of closing on a toast the user
      // would have to act on from memory.
      if (state.consoleReview) {
        setLibraryMenuOpen(true);
      } else {
        closeLibraryMenu();
      }
      showToast(answer.message);
    } catch (error) {
      closeLibraryMenu();
      showToast(messageFromError(error, t("app.folder.connectFailed")));
    }
  };

  const importConsoleRoms = async (): Promise<void> => {
    const review = state.consoleReview;
    if (!review || !isTauriRuntime()) {
      return;
    }
    closeLibraryMenu();
    state.consoleReview = null;
    try {
      const result = normaliseConsoleImportResult(
        await invoke<unknown>("import_console_roms", {
          // The list's own token: the host refuses an answer that belongs to a
          // scan it has already replaced.
          token: review.token,
          gameRefs: review.roms.map((rom) => rom.gameRef),
        }),
      );
      if (!result) {
        showToast(t("app.games.addFailed"));
        return;
      }
      if (result.importedIds.length > 0) {
        await refreshLibrary(result.importedIds[0]);
      }
      showToast(result.message);
    } catch (error) {
      showToast(messageFromError(error, t("app.games.addFailed")));
    }
  };

  const wineActionButton = (
    action: string,
    label: string,
    className = "steam-secondary-button",
    iconName?: "folder" | "refresh" | "close" | "monitor" | "download" | "search",
  ): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = className;
    button.dataset.wineAction = action;
    if (iconName) {
      button.innerHTML = icon(iconName) + "<span>" + label + "</span>";
    } else {
      button.textContent = label;
    }
    return button;
  };

  const appendWineNotice = (parent: HTMLElement, message: string, tone: SteamNoticeTone): void => {
    if (!message) {
      return;
    }
    const notice = document.createElement("p");
    notice.className = "steam-notice steam-notice--" + tone;
    notice.setAttribute("role", tone === "error" ? "alert" : "status");
    notice.textContent = message;
    parent.append(notice);
  };

  const appendWineLoadingState = (
    parent: HTMLElement,
    headingText: string,
    messageText: string,
  ): void => {
    const loading = document.createElement("section");
    loading.className = "steam-state steam-state--loading";
    loading.setAttribute("aria-live", "polite");
    const spinner = document.createElement("span");
    spinner.className = "steam-spinner";
    spinner.setAttribute("aria-hidden", "true");
    const heading = document.createElement("h2");
    heading.textContent = headingText;
    const message = document.createElement("p");
    message.textContent = messageText;
    loading.append(spinner, heading, message);
    parent.append(loading);
  };

  const runnerStatusLabel = (runner: WineRunnerStatus | null): string => {
    if (!runner || runner.state === "checking") {
      return t("app.wine.checking");
    }
    if (runner.state === "ready") {
      return runner.version ? t("app.wine.readyVersion", { version: runner.version }) : t("app.wine.ready");
    }
    if (runner.state === "unavailable") {
      return t("app.wine.notFound");
    }
    if (runner.state === "invalid") {
      return t("app.wine.invalid");
    }
    return t("app.wine.unavailable");
  };

  const appendWineRunnerSummary = (
    parent: HTMLElement,
    runner: WineRunnerStatus | null,
    // Inside the Wine-Staging settings card the surrounding header already says
    // "Wine-Staging", so the summary names what it reports instead of repeating
    // the card title.
    headingText = "Wine-Staging",
  ): void => {
    const overview = document.createElement("section");
    overview.className = "wine-runner-summary";
    const mark = document.createElement("span");
    mark.className = "steam-state__icon";
    mark.innerHTML = icon(runner?.state === "ready" ? "monitor" : "alert");
    mark.setAttribute("aria-hidden", "true");
    const copy = document.createElement("div");
    const heading = document.createElement("h2");
    heading.textContent = headingText;
    const message = document.createElement("p");
    message.textContent = runnerStatusLabel(runner);
    copy.append(heading, message);
    overview.append(mark, copy);
    parent.append(overview);
    if (runner?.message) {
      appendWineNotice(parent, runner.message, runner.state === "ready" ? "info" : "error");
    }
  };

  // The plugin registry lives in the host. Settings never learns whether it
  // answered: an empty catalogue and a host binary with no registry render the
  // same panel, which is the panel that shipped before this feature existed.
  const pluginManager = createPluginManagerController(createDefaultPluginManagerClient());
  pluginManager.onChange(() => renderPluginList());
  refs.pluginsCatalogFilters.addEventListener("click", (event) => {
    const chip = (event.target as HTMLElement | null)?.closest<HTMLElement>("[data-plugin-filter]");
    if (!chip) return;
    const category = chip.dataset.pluginFilter as PluginCategory;
    state.pluginCategoryFilter = state.pluginCategoryFilter === category ? "" : category;
    renderPluginList();
  });
  let stopWatchingPluginUpdates = (): void => {};
  // Plugins' Store tabs: listed once the shell is painted, and again whenever
  // the host reports a plugin installed, updated, rolled back or removed. The
  // Store page may also call `syncPluginStoreTabs` when it opens.
  const stopWatchingPluginStoreTabs = watchPluginStoreTabs(listen);
  if (isTauriRuntime()) {
    // The host announces releases it found but may not install without consent:
    // refresh, then say so once, wherever the user is.
    stopWatchingPluginUpdates = watchPluginUpdates(listen, () => {
      void pluginManager.refreshCatalog().then(() => {
        const count = pendingUpdateCount(pluginManager.catalog().installed);
        if (count > 0) showToast(updatesLabel(count));
      });
    });
  }

  // Health and the journal are a second, smaller surface (`plugin_health.rs`):
  // whether a plugin is degraded, and the sentences behind why. Kept apart
  // from the catalogue above so a registry with no health commands — an older
  // host binary — still renders the rest of the panel exactly as before.
  const pluginHealthClient = createDefaultPluginHealthClient();
  let pluginHealthById = new Map<string, PluginHealthView>();
  let pluginHealthIdsKey = "";
  // `null` means the last read failed; absent means never (yet) read this
  // time it was opened — the panel tells all three states apart.
  let pluginJournalById = new Map<string, PluginJournalEntryView[] | null>();
  let openPluginLogId: string | null = null;

  // "Add an emulator" and the runner profiles inside Settings › Plugins own
  // their whole subtree (`runner-view.ts`): this call is the only thing this
  // file does with them beyond toggling the panel's `hidden` attribute.
  const runnerManager = createRunnerManagerController(createDefaultRunnerManagerClient());
  mountRunnerPanel(refs.runnersPanelBody, runnerManager, { showToast });
  // Game streaming has one place: a guided setup behind its plugin's row. It
  // owns its subtree the same way, and this file only opens and closes it.
  const gameStreamClient = createGameStreamClient();
  const gamestreamSetup = createGameStreamSetup({
    runners: runnerManager,
    stream: gameStreamClient,
    showToast,
    openLibrary: () => navigate({ page: "library" }),
  });
  // Its ⋯ menu also carries the plugin's own entries (update, removal, the
  // version line): there is no other detail above it to hold them.
  const gamestreamView = mountGameStreamSetup(refs.gamestreamSetupBody, gamestreamSetup, {
    canPickClient: () => platformFeatures.streamClientPicker,
    pluginMenu: () => {
      const plugin = pluginManager.catalog().installed.find((entry) => entry.id === GAMESTREAM_PLUGIN_ID);
      return plugin ? pluginMenuEntries(plugin, { withUpdate: true }) : [];
    },
  });
  // Whether Settings is showing the Plugins section. The detail open by
  // default runs things (the streaming setup asks the PC, Switch reads the
  // Mac), so nothing is opened by default anywhere else.
  let pluginsSectionShown = false;
  /** What Switch's checklist said last; its card shows how it stands. */
  let nxnativeStatus: NxnativeStatus | null = null;
  let dlss5Status: Dlss5Status | null = null;
  /** The saved gaming PC, for the streaming card before its setup is opened. */
  let streamingHost = "";
  // The streaming card counts the games an import brings in as they land.
  runnerManager.onChange(() => {
    if (pluginsSectionShown) renderDiscoveredPlugins();
  });
  gamestreamSetup.onChange(() => {
    const view = gamestreamSetup.snapshot();
    if (view.opened && !view.loading && view.host.saved !== streamingHost) {
      streamingHost = view.host.saved;
      renderDiscoveredPlugins();
    }
  });
  // Native Switch games (nxnative): a Mac-only built-in, set up and built from
  // its own panel. Its build events are listened to from startup, so a build
  // left running behind another page still lands in the library.
  const nxnativeAvailable =
    isTauriRuntime() &&
    platformFeatures.localRunners &&
    typeof navigator !== "undefined" &&
    /Macintosh/.test(navigator.userAgent);
  const nxnativePanel = nxnativeAvailable
    ? mountNxnativePanel(refs.nxnativeBody, {
        invoke: (command, args) => invoke(command, args),
        listen: (event, handler) => listen(event, handler),
        toast: (message) => showToast(message),
        libraryChanged: () => void refreshLibrary(),
        play: (gameId) => void launchGame(gameId),
        statusChanged: (status) => {
          nxnativeStatus = status;
          renderDiscoveredPlugins();
        },
        removed: () => {
          nxnativeInstalled = false;
          state.pluginView = "list";
          renderPluginList();
          showToast(t("nxnative.removedToast"));
        },
      })
    : null;
  const dlss5Available = nxnativeAvailable;
  const dlss5Panel = dlss5Available
    ? mountDlss5Panel(refs.dlss5Body, {
        invoke: (command, args) => invoke(command, args),
        listen: (event, handler) => listen(event, handler),
        toast: (message) => showToast(message),
        statusChanged: (status) => {
          dlss5Status = status;
          renderDiscoveredPlugins();
        },
        removed: () => {
          dlss5Installed = false;
          state.pluginView = "list";
          renderPluginList();
          showToast(t("dlss5.removedToast"));
        },
      })
    : null;
  // Switch, Dolphin and Custom emulator: desktop built-ins the host says it
  // supports (not on a phone, not in the App Store edition). Their install
  // events are listened to from startup, like nxnative's.
  let emulatorsView: EmulatorsView | null = null;
  const emulatorPanels = isTauriRuntime()
    ? mountEmulatorPanels(
        {
          switchBody: refs.switchEmulatorBody,
          dolphinBody: refs.dolphinBody,
          customBody: refs.customEmulatorBody,
        },
        {
          invoke: (command, args) => invoke(command, args),
          listen: (event, handler) => listen(event, handler),
          toast: (message) => showToast(message),
          libraryChanged: () => void refreshLibrary(),
          statusChanged: (view) => {
            const appeared = Boolean(view?.supported) !== Boolean(emulatorsView?.supported);
            emulatorsView = view;
            if (appeared) renderPluginList();
            else {
              // An installed emulator leaves the catalogue for "mine".
              renderDiscoveredPlugins();
              renderPluginCatalog();
            }
          },
        },
      )
    : null;
  void emulatorPanels?.refresh();
  const emulatorsSupported = (): boolean => Boolean(emulatorsView?.supported);

  // Removed by the player: the card leaves the installed list and waits in the
  // catalogue, where Add brings it back. Read from the host (it keeps the choice).
  let nxnativeInstalled = true;
  if (nxnativeAvailable) {
    void invoke<boolean>("nxnative_installed")
      .then((installed) => {
        nxnativeInstalled = installed;
        renderPluginList();
      })
      .catch(() => undefined);
  }
  const restoreNxnative = async (): Promise<void> => {
    try {
      await invoke("nxnative_restore");
      nxnativeInstalled = true;
      openPluginDetail("nxnative");
    } catch (error) {
      showToast(String(error));
    }
  };
  let dlss5Installed = true;
  if (dlss5Available) {
    void invoke<boolean>("dlss5_installed")
      .then((installed) => {
        dlss5Installed = installed;
        renderPluginList();
      })
      .catch(() => undefined);
  }
  const restoreDlss5 = async (): Promise<void> => {
    try {
      await invoke("dlss5_restore");
      dlss5Installed = true;
      openPluginDetail("dlss5");
    } catch (error) {
      showToast(String(error));
    }
  };
  // A streamed game: the host reads Moonlight's steps and says each one, then
  // brings Orivo back when the stream is over (`stream_session.rs`).
  if (isTauriRuntime()) {
    void listen<StreamSessionEvent>("stream-session", ({ payload }) => {
      const game = state.games.find((candidate) => candidate.id === payload.gameId);
      if (payload.stage === "ended") {
        if (game) launchSplash.welcomeBack(launchSplashFor(game), payload.seconds ?? null);
        if (payload.message) showToast(t("misc.splash.stream.failedWith", { message: payload.message }));
        // The time just played is on the card now.
        void refreshLibrary();
        return;
      }
      launchSplash.stream(payload.gameId, { stage: payload.stage, resumed: payload.resumed });
      if (payload.stage === "failed") {
        showToast(
          payload.message
            ? t("misc.splash.stream.failedWith", { message: payload.message })
            : t("misc.splash.stream.failed", { title: game?.title ?? "" }),
        );
      }
    });
  }
  // A game whose window the host watches for (a built Switch game): Orivo
  // steps aside when that window is up, and comes back if the game ends first.
  if (isTauriRuntime()) {
    void listen<{ gameId: string; shown: boolean }>("game-window", ({ payload }) => {
      launchSplash.gameWindow(payload.gameId, payload.shown);
      if (!payload.shown) {
        const game = state.games.find((candidate) => candidate.id === payload.gameId);
        if (game) showToast(t("app.launch.failed", { title: game.title }));
      }
    });
  }
  // Any tracked game process (direct, Wine, emulator, Steam, Epic, or launcher):
  // show when it is running, drop a still-open launch splash if it exits early,
  // and refresh play time once it finishes (`game_session.rs`).
  const applyGameSession = (payload: GameSessionEvent): void => {
    if (!payload || typeof payload.gameId !== "string") return;
    if (payload.state === "running") {
      const title =
        state.games.find((candidate) => candidate.id === payload.gameId)?.title ??
        t("app.launch.theGame");
      state.launchFeedback = {
        gameId: payload.gameId,
        phase: "started",
        message: t("app.launch.running", { title }),
      };
      renderLaunchFeedback();
      return;
    }
    if (payload.state === "ended") {
      launchSplash.failed(payload.gameId);
      if (
        state.launchFeedback?.gameId === payload.gameId &&
        state.launchFeedback.phase !== "failed"
      ) {
        state.launchFeedback = null;
        renderLaunchFeedback();
      }
      if (typeof payload.seconds === "number") {
        void refreshLibrary();
      }
    }
  };
  if (isTauriRuntime()) {
    void listen<GameSessionEvent>(GAME_SESSION_EVENT, ({ payload }) => {
      applyGameSession(payload);
    });
    void invoke<GameSessionEvent | null>("active_game_session")
      .then((active) => {
        if (root.isConnected && active) applyGameSession(active);
      })
      .catch(() => undefined);
  }
  let gamestreamSetupOpen = false;

  /** The view a registry plugin's card opens: streaming opens its own setup. */
  const managedPluginView = (pluginId: string): PluginView =>
    pluginId === GAMESTREAM_PLUGIN_ID && platformFeatures.localRunners
      ? "game-streaming"
      : `plugin:${pluginId}`;

  /** The registry plugin whose detail is open beside the list, if any. */
  const openManagedPluginId = (): string | null => {
    const view = currentPluginView();
    if (view === "game-streaming") return GAMESTREAM_PLUGIN_ID;
    return view.startsWith(MANAGED_PLUGIN_VIEW) ? view.slice(MANAGED_PLUGIN_VIEW.length) : null;
  };

  /**
   * What is wrong with an installed plugin, in a few words, or "" when
   * nothing is. A plugin the host refused to load, one that keeps failing,
   * and an update that did not finish all wear the same corner mark.
   */
  const pluginTrouble = (plugin: InstalledPluginView): string => {
    if (plugin.state === "incompatible" || plugin.state === "invalid") return formatPluginStatus(plugin);
    const health = pluginHealthById.get(plugin.id) ?? null;
    if (health?.degraded) return pluginHealthSummary(health) || t("app.plugins.needsAttention");
    const update = pluginManager.progressFor(plugin.id);
    if (update?.phase === "failed") return update.message || t("app.plugin.updateFailed");
    return "";
  };

  const renderPluginCatalogCard = (entry: AvailablePluginView): HTMLElement => {
    const progress = pluginManager.progressFor(entry.id);
    const busy = isPluginInstallBusy(progress);
    const installed = entry.installed || progress?.phase === "installed";
    const failed = progress?.phase === "failed";
    let action: HTMLElement | null = null;
    if (!installed) {
      const install = document.createElement("button");
      install.type = "button";
      install.className = "plugin-install-button";
      install.dataset.pluginInstall = entry.id;
      install.disabled = busy;
      const label = formatInstallLabel(progress, entry);
      install.setAttribute("aria-label", `${label} ${entry.name}`);
      install.title = label;
      install.textContent = busy ? `${pluginPercent(progress)}%` : t("app.plugin.install");
      action = install;
    }
    const view = managedPluginView(entry.id);
    const card = pluginCard({
      id: entry.id,
      name: entry.name,
      category: pluginCategory(entry.id, entry.name, [], entry.category),
      // While it comes in, the card's own line says how far along it is: an
      // install that takes a minute stays legible next to what it installs.
      lines: [
        busy && progress ? progress.message || formatInstallLabel(progress, entry) : entry.summary,
        t("app.plugins.official"),
      ],
      open: installed ? { view, label: t("app.plugins.openNamed", { name: entry.name }) } : null,
      flag: failed
        ? { tone: "warn", label: progress?.message || formatInstallLabel(progress, entry) }
        : null,
      action,
      selected: installed && currentPluginView() === view,
      progress: busy ? pluginPercent(progress) : null,
    });
    card.classList.add("plugin-card--catalog");
    card.dataset.pluginRow = entry.id;
    card.title = [entry.summary, entry.version ? `v${entry.version}` : "", formatPluginSize(entry.sizeBytes)]
      .filter(Boolean)
      .join(" · ");
    return card;
  };

  /** Game streaming's card: whether it is set up, then the app and the PC. */
  const streamingCard = (): ReturnType<typeof streamingCardStatus> => {
    const runner = runnerManager.runners().find((entry) => entry.id === GAMESTREAM_PLUGIN_ID);
    return streamingCardStatus({
      issue: null,
      profile: runner?.profiles[0] ?? null,
      savedHost: streamingHost,
    });
  };

  let quikyPluginStatus: QuikyStatus | null = null;
  let quikyToolsChecking = false;
  let quikyInstallingTool: QuikyInstallableTool | null = null;
  let quikyLogs: string[] = [];
  let quikyLogsLoaded = false;
  let quikyLogsLoading = false;

  const isInstallerPlugin = (plugin: InstalledPluginView): boolean =>
    plugin.extensions.some((kind) => kind.toLocaleLowerCase() === "installer");

  const renderManagedPluginCard = (plugin: InstalledPluginView): HTMLElement => {
    const trouble = pluginTrouble(plugin);
    const update = pluginManager.progressFor(plugin.id);
    const view = managedPluginView(plugin.id);
    // What is wrong with the plugin itself comes first; otherwise streaming
    // says how far its setup got, an installer plugin reports missing host
    // tools, and any other plugin is simply ready.
    const streaming = plugin.id === GAMESTREAM_PLUGIN_ID ? streamingCard() : null;
    const missingTools =
      isInstallerPlugin(plugin) && quikyPluginStatus?.tools
        ? quikyMissingTools(quikyPluginStatus.tools)
        : [];
    const status =
      streaming && !trouble && !isPluginInstallBusy(update)
        ? streaming.status
        : !trouble && !isPluginInstallBusy(update) && missingTools.length > 0
          ? { text: t("app.plugins.missingTools"), tone: "warn" as const }
          : managedPluginStatus({ trouble, updating: isPluginInstallBusy(update) });
    const card = pluginCard({
      id: plugin.id,
      name: plugin.name,
      category: pluginCategory(plugin.id, plugin.name, plugin.extensions),
      status,
      lines: [
        plugin.updateTo
          ? t("app.plugin.versionAvailable", { version: plugin.updateTo })
          : missingTools.length > 0
            ? missingTools.join(" · ")
            : streaming?.detail ||
              (plugin.trusted ? t("app.plugins.official") : t("app.plugins.community")),
      ],
      open: { view, label: t("app.plugins.openNamed", { name: plugin.name }) },
      flag:
        status.tone === "warn"
          ? {
              tone: "warn",
              label:
                missingTools.length > 0
                  ? `${status.text}: ${missingTools.join(", ")}`
                  : status.text,
            }
          : plugin.updateTo
            ? { tone: "info", label: t("app.plugin.updateTo", { version: plugin.updateTo }) }
            : null,
      selected: currentPluginView() === view,
      progress: update?.phase === "downloading" ? pluginPercent(update) : null,
    });
    card.dataset.pluginManaged = plugin.id;
    return card;
  };

  /** Native Switch after a removal: a catalogue card with the verb that brings it back. */
  const renderRemovedNxnativeCard = (): HTMLElement => {
    const add = document.createElement("button");
    add.type = "button";
    add.className = "plugin-install-button";
    add.dataset.nxnativeAdd = "";
    add.textContent = t("nxnative.add");
    add.setAttribute("aria-label", `${t("nxnative.add")} ${t("nxnative.name")}`);
    add.addEventListener("click", () => void restoreNxnative());
    const card = pluginCard({
      id: "nxnative",
      name: t("nxnative.name"),
      category: pluginCategory("nxnative", t("nxnative.name")),
      lines: [t("app.plugins.builtIn")],
      open: null,
      action: add,
    });
    card.classList.add("plugin-card--catalog");
    return card;
  };

  const renderRemovedDlss5Card = (): HTMLElement => {
    const add = document.createElement("button");
    add.type = "button";
    add.className = "plugin-install-button";
    add.dataset.dlss5Add = "";
    add.textContent = t("dlss5.add");
    add.setAttribute("aria-label", `${t("dlss5.add")} ${t("dlss5.name")}`);
    add.addEventListener("click", () => void restoreDlss5());
    const card = pluginCard({
      id: "dlss5",
      name: t("dlss5.name"),
      category: pluginCategory("dlss5", t("dlss5.name")),
      badge: { text: t("dlss5.experimental"), tone: "warn" },
      lines: [t("app.plugins.builtIn")],
      open: null,
      action: add,
    });
    card.classList.add("plugin-card--catalog");
    return card;
  };

  const WHISKY_PLUGIN_ID = "com.orivo.whisky";

  /** Wine before its runner is detected: still set up from its own panel. */
  const renderWineCatalogCard = (): HTMLElement => {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "plugin-install-button";
    open.dataset.pluginOpen = "wine";
    const label = t("app.plugins.openWine");
    open.textContent = label;
    open.setAttribute("aria-label", `${label} Wine`);
    const card = pluginCard({
      id: "wine",
      name: "Wine",
      category: "compatibility",
      status: { text: t("app.plugins.missing"), tone: "warn" },
      lines: [t("app.plugins.builtIn")],
      open: null,
      action: open,
    });
    card.classList.add("plugin-card--catalog");
    card.classList.toggle("is-selected", currentPluginView() === "wine");
    return card;
  };

  /** An emulator before it is installed: its card opens the install panel. */
  const renderEmulatorCatalogCard = (id: "switch-emulator" | "dolphin", name: string, label: string): HTMLElement => {
    const open = document.createElement("button");
    open.type = "button";
    open.className = "plugin-install-button";
    open.dataset.pluginOpen = id;
    open.textContent = label;
    open.setAttribute("aria-label", `${label} ${name}`);
    const card = pluginCard({
      id,
      name,
      category: "emulation",
      status: { text: t("emulators.missing"), tone: "warn" },
      lines: [t("app.plugins.builtIn")],
      open: null,
      action: open,
    });
    card.classList.add("plugin-card--catalog");
    card.classList.toggle("is-selected", currentPluginView() === id);
    return card;
  };

  /**
   * Whisky ships with Orivo as a runner, but no signed package is published
   * for it: offer it as a catalogue card without pretending there is a
   * download. It only leaves the catalogue if a package was installed.
   */
  const renderWhiskyCatalogCard = (): HTMLElement => {
    const card = pluginCard({
      id: WHISKY_PLUGIN_ID,
      name: "Whisky",
      category: "compatibility",
      status: { text: t("app.plugins.builtIn"), tone: "muted" },
      lines: [t("app.epicPc.whiskyHint")],
      open: null,
      action: null,
    });
    card.classList.add("plugin-card--catalog");
    return card;
  };

  interface BuiltInCard {
    id: PluginId | "winlator";
    name: string;
    label: string;
    badge?: { text: string; tone?: "ok" | "warn" } | null;
    status?: ReturnType<typeof wineCardStatus>;
    line?: string;
    /** Why the status is amber, when there is more to say than its words. */
    reason?: string;
  }

  /**
   * Wine belongs to "mine" only once its runner is there. Until the probe
   * finishes, keep its place so the list does not shuffle under the pointer;
   * a missing runner moves the card to the catalogue instead.
   */
  const wineIsInstalled = (): boolean => {
    const wine = state.wineSettings;
    return (
      wine.loading ||
      wine.runner?.state === "checking" ||
      wine.runner?.state === "ready" ||
      wine.profiles.length > 0
    );
  };

  /** An emulator is "mine" once the host says its copy is ready. */
  const emulatorReady = (id: "lichii" | "fritchii" | "dolphin"): boolean =>
    Boolean(emulatorsView?.managed.find((entry) => entry.id === id)?.ready);
  const switchEmulatorInstalled = (): boolean => emulatorReady(emulatorsView?.switchEmulator ?? "lichii");
  const dolphinInstalled = (): boolean => emulatorReady("dolphin");

  /**
   * The built-ins, in the order their cards are listed. Wine is the
   * desktop's built-in runner; a phone has Winlator instead, set up where its
   * games come from, under Libraries.
   */
  const builtInCards = (): BuiltInCard[] => {
    const winlator = isWinlatorHost(typeof navigator === "undefined" ? "" : navigator.userAgent);
    const cards: BuiltInCard[] = [];
    if (platformFeatures.localRunners && !winlator && wineIsInstalled()) {
      const wine = state.wineSettings;
      const profiles = wine.profiles.length;
      cards.push({
        id: "wine",
        name: "Wine",
        label: t("app.plugins.openWine"),
        status: wineCardStatus(wine.runner, wine.loading),
        line: profiles > 0 ? profileCount(profiles) : (wine.runner?.version ?? ""),
        reason: wine.runner?.message,
      });
    }
    if (nxnativeAvailable && nxnativeInstalled && !winlator) {
      cards.push({
        id: "nxnative",
        name: t("nxnative.name"),
        label: t("nxnative.open"),
        status: nxnativeCardStatus(nxnativeStatus),
        line: nxnativeStatus?.checkout ?? t("app.plugins.builtIn"),
      });
    }
    if (dlss5Available && dlss5Installed && !winlator) {
      cards.push({
        id: "dlss5",
        name: t("dlss5.name"),
        label: t("dlss5.open"),
        badge: { text: t("dlss5.experimental"), tone: "warn" },
        status: dlss5CardStatus(dlss5Status),
        line: dlss5Status?.activeApp ?? dlss5Status?.checkout ?? t("app.plugins.builtIn"),
      });
    }
    if (emulatorsSupported() && !winlator) {
      if (switchEmulatorInstalled()) {
        cards.push({
          id: "switch-emulator",
          name: t("emulators.switch.name"),
          label: t("emulators.switch.open"),
          status: switchCardStatus(emulatorsView),
          line: switchCardLine(emulatorsView),
        });
      }
      if (dolphinInstalled()) {
        cards.push({
          id: "dolphin",
          name: t("emulators.dolphin.name"),
          label: t("emulators.dolphin.open"),
          status: dolphinCardStatus(emulatorsView),
          line: emulatorsView?.managed.find((entry) => entry.id === "dolphin")?.version ?? t("app.plugins.builtIn"),
        });
      }
      // A custom emulator is the player's own entry, so it stays here.
      cards.push({
        id: "custom-emulator",
        name: t("emulators.custom.name"),
        label: t("emulators.custom.open"),
        line: customCardLine(emulatorsView),
      });
    }
    // Its free sources need no key, so it always works.
    cards.push({
      id: "wallpaper-searcher",
      name: "Wallpaper Searcher",
      label: t("app.plugins.openWallpaper"),
      status: { text: t("app.plugins.ready"), tone: "ok" },
      line: t("app.plugins.builtIn"),
    });
    if (winlator) {
      cards.push({ id: "winlator", name: "Winlator", label: t("app.plugins.setupWinlator"), line: t("app.plugins.builtIn") });
    }
    return cards;
  };

  /** A built-in's card: its detail is always one of the panels in the page. */
  const renderBuiltInCard = (entry: BuiltInCard): HTMLElement =>
    pluginCard({
      id: entry.id,
      name: entry.name,
      category: pluginCategory(entry.id, entry.name),
      badge: entry.badge ?? null,
      status: entry.status ?? null,
      lines: [entry.line ?? ""],
      open: { view: entry.id, label: entry.label },
      flag:
        entry.status?.tone === "warn"
          ? { tone: "warn", label: entry.reason || entry.status.text }
          : null,
      selected: currentPluginView() === entry.id,
    });

  /** Every card's view, in list order. */
  const pluginCardViews = (): string[] => [
    ...builtInCards().map((entry) => entry.id),
    ...pluginManager.catalog().installed.map((plugin) => managedPluginView(plugin.id)),
  ];

  /**
   * The detail open beside the list: the one picked, or the first plugin's
   * when none was. Only while the Plugins section is on screen; anywhere else
   * nothing is open.
   */
  function currentPluginView(): PluginView {
    if (!pluginsSectionShown) return state.pluginView;
    // Winlator's card leads to Libraries; it is never opened by default.
    return defaultPluginView<string>(state.pluginView, pluginCardViews(), (view) => view === "winlator") as PluginView;
  }

  /**
   * A registry plugin's rare actions, for its ⋯ menu: update when the header
   * does not already offer it, automatic updates, removal, the debug tools
   * with Beta features on, then the version line.
   */
  const pluginMenuEntries = (
    plugin: InstalledPluginView,
    options: { withUpdate?: boolean } = {},
  ): MoreMenuEntry[] => {
    const debug = state.preferences.betaFeatures;
    const automatic = pluginManager.updatePolicy().automatic;
    const entries: MoreMenuEntry[] = [];
    if (options.withUpdate) {
      if (plugin.updateTo && !isPluginInstallBusy(pluginManager.progressFor(plugin.id))) {
        entries.push({
          kind: "item",
          label: t("app.plugin.updateTo", { version: plugin.updateTo }),
          icon: "download",
          data: { pluginUpdate: plugin.id },
        });
      }
      if (pluginHealthById.get(plugin.id)?.degraded) {
        entries.push({ kind: "item", label: t("app.plugin.resume"), icon: "refresh", data: { pluginResume: plugin.id } });
      }
    }
    entries.push({
      kind: "item",
      label: automatic ? t("app.plugins.turnOffAutoUpdates") : t("app.plugins.turnOnAutoUpdates"),
      icon: "download",
      data: { pluginAutoUpdates: automatic ? "off" : "on" },
    });
    if (debug && plugin.rollbackTo) {
      entries.push({
        kind: "item",
        // Said in the entry itself, before the click that would act on it: a
        // rollback may put a development build back in place of a signed one.
        label:
          plugin.rollbackTrusted === false
            ? t("app.plugin.rollbackUnsigned", { version: plugin.rollbackTo })
            : t("app.plugin.rollback", { version: plugin.rollbackTo }),
        icon: "arrow-left",
        data: { pluginRollback: plugin.id },
      });
    }
    if (debug) {
      entries.push({
        kind: "item",
        label: openPluginLogId === plugin.id ? t("app.plugin.hideLog") : t("app.plugin.viewLog"),
        icon: "book",
        data: { pluginLog: plugin.id },
      });
    }
    entries.push(
      { kind: "separator" },
      { kind: "item", label: t("app.plugin.uninstall"), icon: "trash", danger: true, data: { pluginUninstall: plugin.id } },
      {
        kind: "meta",
        text: pluginMetaLine({ version: plugin.version, trusted: plugin.trusted, automatic }),
      },
    );
    return entries;
  };
  /** A registry plugin's ⋯ stays open through the repaints its own actions cause. */
  let managedMenuOpen = false;

  /** The header every detail panel opens with: back (narrow only), name, pill. */
  const pluginDetailHeader = (
    id: string,
    name: string,
    category: PluginCategory,
    actions: HTMLElement[] = [],
  ): HTMLElement => {
    const header = document.createElement("header");
    header.className = "plugin-detail__header";
    const back = document.createElement("button");
    back.type = "button";
    back.className = "plugin-back-button";
    back.dataset.pluginBack = "";
    back.setAttribute("aria-label", t("app.plugins.backAria"));
    back.innerHTML = icon("chevron-left");
    const title = document.createElement("div");
    title.className = "plugin-detail__title";
    const strong = document.createElement("strong");
    strong.textContent = name;
    title.append(strong, pluginPill(category));
    const tools = document.createElement("div");
    tools.className = "plugin-detail__actions";
    tools.append(...actions);
    header.append(back, pluginIcon(id, name, category), title, tools);
    return header;
  };

  /** One label/value line of a detail panel. */
  const pluginFact = (label: string, value: string | Node, tone = ""): HTMLElement => {
    const row = document.createElement("div");
    row.className = "plugin-fact";
    if (tone) row.dataset.tone = tone;
    const term = document.createElement("span");
    term.className = "plugin-fact__label";
    term.textContent = label;
    const data = document.createElement("span");
    data.className = "plugin-fact__value";
    data.append(value);
    row.append(term, data);
    return row;
  };

  /** Status text plus a same-row Install button for a missing Quiky host tool. */
  const quikyToolFactValue = (tool: QuikyInstallableTool, ready: boolean): string | DocumentFragment => {
    if (ready) return t("app.plugins.ready");
    const installing = quikyInstallingTool === tool;
    const fragment = document.createDocumentFragment();
    const label = document.createElement("span");
    label.textContent = installing ? t("app.plugins.installingTool") : t("app.plugins.missing");
    const button = document.createElement("button");
    button.type = "button";
    button.className = "plugin-install-button plugin-fact__button";
    button.dataset.pluginInstallTool = tool;
    button.disabled = quikyInstallingTool !== null;
    button.textContent = installing ? t("app.plugins.installingTool") : t("app.plugins.installTool");
    fragment.append(label, button);
    return fragment;
  };

  /**
   * The detail of a plugin the registry installed: its version and where it
   * came from, what is wrong if anything is, Update in the header the moment
   * there is one, and removal at the bottom. Debug tools (rollback, the log)
   * only with Beta features on.
   */
  const renderManagedPluginDetail = (): void => {
    const panel = refs.pluginManagedPanel;
    const id = openManagedPluginId();
    const plugin = id ? pluginManager.catalog().installed.find((entry) => entry.id === id) : undefined;
    // Streaming's own panel is the whole detail (its ⋯ holds the plugin's
    // entries); only its log, with Beta features on, opens here.
    const streaming = currentPluginView() === "game-streaming";
    panel.hidden = !plugin || (streaming && openPluginLogId !== plugin.id);
    if (!plugin || panel.hidden) {
      panel.replaceChildren();
      managedMenuOpen = false;
      return;
    }
    if (streaming) {
      panel.replaceChildren(renderPluginLogPanel(plugin.id));
      return;
    }
    const debug = state.preferences.betaFeatures;
    const health = pluginHealthById.get(plugin.id) ?? null;
    const updateProgress = pluginManager.progressFor(plugin.id);
    const updateBusy = isPluginInstallBusy(updateProgress);

    const installerPlugin = isInstallerPlugin(plugin);
    const headerActions: HTMLElement[] = [];
    if (installerPlugin && supportsQuikyCache(platformFeatures)) {
      const check = document.createElement("button");
      check.type = "button";
      check.className = "plugin-install-button";
      check.dataset.pluginCheckTools = plugin.id;
      check.disabled = quikyToolsChecking || quikyInstallingTool !== null;
      check.textContent = quikyToolsChecking
        ? t("app.plugins.checkingTools")
        : t("app.plugins.checkTools");
      headerActions.push(check);
    }
    if (plugin.updateTo || updateBusy) {
      const update = document.createElement("button");
      update.type = "button";
      update.className = "plugin-install-button";
      update.dataset.pluginUpdate = plugin.id;
      // A second click while one is already running must not restart it — the
      // controller ignores it too, but the button should already look done.
      update.disabled = updateBusy;
      update.textContent = updateBusy
        ? updateProgress?.phase === "downloading"
          ? `${pluginPercent(updateProgress)}%`
          : t("app.plugin.updatingEllipsis")
        : t("app.plugin.update");
      update.title = plugin.updateTo
        ? t("app.plugin.updateTo", { version: plugin.updateTo })
        : t("app.plugin.updating");
      headerActions.push(update);
    }
    headerActions.push(
      pluginMoreMenu({
        label: t("app.plugins.more"),
        entries: pluginMenuEntries(plugin),
        open: managedMenuOpen,
        onToggle: (open) => {
          managedMenuOpen = open;
        },
      }),
    );
    const category = pluginCategory(plugin.id, plugin.name, plugin.extensions);
    const header = pluginDetailHeader(plugin.id, plugin.name, category, headerActions);

    const facts = document.createElement("div");
    facts.className = "plugin-facts";
    facts.append(
      pluginFact(
        t("app.plugins.version"),
        [plugin.version ? `v${plugin.version}` : "—", plugin.updateTo ? `→ v${plugin.updateTo}` : ""]
          .filter(Boolean)
          .join(" "),
      ),
      pluginFact(
        t("app.plugins.source"),
        plugin.trusted ? t("app.plugins.official") : t("app.plugins.community"),
      ),
    );
    const trouble = pluginTrouble(plugin);
    const quikyTools = installerPlugin ? quikyPluginStatus?.tools ?? null : null;
    const missingTools = quikyMissingTools(quikyTools);
    if (trouble) {
      const value = document.createElement("span");
      value.textContent = trouble;
      if (health?.degraded) {
        const resume = document.createElement("button");
        resume.type = "button";
        resume.className = "plugin-text-button";
        resume.dataset.pluginResume = plugin.id;
        resume.textContent = t("app.plugin.resume");
        value.append(resume);
      }
      facts.append(pluginFact(t("app.plugins.status"), value, "warn"));
    } else if (installerPlugin && missingTools.length > 0) {
      facts.append(pluginFact(t("app.plugins.status"), t("app.plugins.missingTools"), "warn"));
    } else {
      facts.append(pluginFact(t("app.plugins.status"), t("app.plugins.working"), "ok"));
    }
    if (installerPlugin && supportsQuikyCache(platformFeatures)) {
      if (quikyTools) {
        if (quikyTools.wineRequired !== false) {
          facts.append(
            pluginFact(
              t("app.plugins.quikyToolWine"),
              quikyTools.wine ?? t("app.plugins.quikyToolMissingWine"),
              quikyTools.wine ? "ok" : "warn",
            ),
          );
        }
        facts.append(
          pluginFact(
            t("app.plugins.quikyToolAria2"),
            quikyToolFactValue("aria2", quikyTools.aria2),
            quikyTools.aria2 ? "ok" : "warn",
          ),
        );
        if (quikyTools.innoextractRequired !== false) {
          facts.append(
            pluginFact(
              t("app.plugins.quikyToolInnoextract"),
              quikyToolFactValue("innoextract", quikyTools.innoextract),
              quikyTools.innoextract ? "ok" : "warn",
            ),
          );
        }
      } else if (!quikyToolsChecking) {
        void refreshQuikyPluginStatus();
      }
    }
    if (debug) {
      const summary = pluginHealthSummary(health);
      if (summary) facts.append(pluginFact(t("app.plugins.health"), summary));
      if (plugin.extensions.length) facts.append(pluginFact(t("app.plugins.provides"), plugin.extensions.join(", ")));
    }

    panel.replaceChildren(header, facts);
    if (installerPlugin && supportsQuikyCache(platformFeatures)) {
      if (!quikyLogsLoaded && !quikyLogsLoading) {
        void refreshQuikyLogs();
      }
      panel.append(renderQuikyLogsSection());
    }
    if (debug && openPluginLogId === plugin.id) panel.append(renderPluginLogPanel(plugin.id));
  };

  const renderQuikyLogsSection = (): HTMLElement => {
    const section = document.createElement("div");
    section.className = "quiky-logs";

    const head = document.createElement("div");
    head.className = "quiky-logs__header";
    const heading = document.createElement("p");
    heading.className = "plugin-detail__section quiky-logs__live";
    const dot = document.createElement("span");
    dot.className = "quiky-logs__dot";
    dot.setAttribute("aria-hidden", "true");
    heading.append(dot, document.createTextNode(t("app.plugins.quikyLogs")));

    const refresh = document.createElement("button");
    refresh.type = "button";
    refresh.className = "plugin-text-button";
    refresh.dataset.pluginRefreshLogs = "";
    refresh.disabled = quikyLogsLoading;
    refresh.textContent = t("app.plugins.quikyLogsRefresh");
    head.append(heading, refresh);

    const body = document.createElement("pre");
    body.className = "nxnative-log quiky-logs__body";
    body.textContent =
      quikyLogs.length > 0
        ? quikyLogs.map(formatQuikyLogLine).join("\n")
        : t("app.plugins.quikyLogsEmpty");
    section.append(head, body);
    // Keep the tail in view once attached to the DOM.
    queueMicrotask(() => {
      body.scrollTop = body.scrollHeight;
    });
    return section;
  };

  const updateQuikyLogsInPlace = (): void => {
    const body = refs.pluginManagedPanel.querySelector<HTMLElement>(".quiky-logs__body");
    if (!body) return;
    const nearBottom = body.scrollHeight - body.scrollTop - body.clientHeight < 36;
    body.textContent =
      quikyLogs.length > 0
        ? quikyLogs.map(formatQuikyLogLine).join("\n")
        : t("app.plugins.quikyLogsEmpty");
    if (nearBottom) body.scrollTop = body.scrollHeight;
  };

  const renderPluginLogPanel = (pluginId: string): HTMLElement => {
    const panel = document.createElement("div");
    panel.className = "plugin-row__log";
    const entries = pluginJournalById.get(pluginId);
    if (entries === undefined) {
      panel.textContent = t("app.plugin.logLoading");
    } else if (entries === null) {
      // A failed read must never look like a quiet, healthy plugin — the one
      // case this panel exists to tell apart from the other.
      panel.classList.add("plugin-row__log--error");
      panel.textContent = t("app.plugin.logFailed");
    } else if (entries.length === 0) {
      panel.textContent = t("app.plugin.logEmpty");
    } else {
      const list = document.createElement("ul");
      for (const line of entries) {
        const item = document.createElement("li");
        item.textContent = phraseJournalEntry(line);
        list.append(item);
      }
      panel.append(list);
    }
    return panel;
  };

  /**
   * Health is a second command from a second module, so a freshly rendered
   * registry list re-fetches it only when the id set actually changed — a
   * caller that wants a forced re-check (after `resume`, after an import
   * settles, or on opening the Plugins section) calls this directly instead
   * of going through that guard.
   */
  const refreshPluginHealth = async (pluginIds: string[]): Promise<void> => {
    if (pluginIds.length === 0) {
      pluginHealthIdsKey = "";
      pluginHealthById = new Map();
      return;
    }
    const rows = await pluginHealthClient.getHealthReport(
      pluginIds,
      new AbortController().signal,
    );
    if (rows.length === 0) {
      // The default client collapses every failure — no Tauri, an older host
      // binary, a dropped IPC call — to an empty list, the same as a host
      // with no health commands at all. A real report always answers one row
      // per id it was given, so an empty one back for a non-empty request
      // means the read failed, not that every plugin is healthy. The id key
      // is left unset so the next render retries instead of caching this as
      // "nothing to report".
      return;
    }
    pluginHealthIdsKey = pluginIds.join(",");
    pluginHealthById = new Map(rows.map((row) => [row.pluginId, row]));
    renderDiscoveredPlugins();
  };

  // A runner import can push the plugin that ran it towards `degraded`
  // (repeated `discover-page` failures), so health is worth a fresh read as
  // soon as one settles — not continuously while it runs, only at the
  // transition away from "running", which is what this tracks per profile.
  const runnerImportPhaseByProfile = new Map<string, string>();
  runnerManager.onChange(() => {
    let settled = false;
    for (const runner of runnerManager.runners()) {
      for (const profile of runner.profiles) {
        const phase = runnerManager.importFor(profile.id)?.phase ?? null;
        const previous = runnerImportPhaseByProfile.get(profile.id) ?? null;
        if (previous === "running" && phase !== null && phase !== "running") settled = true;
        if (phase !== null) runnerImportPhaseByProfile.set(profile.id, phase);
      }
    }
    if (settled) {
      void refreshPluginHealth(pluginManager.catalog().installed.map((entry) => entry.id));
    }
  });

  const resumeInstalledPlugin = async (pluginId: string): Promise<void> => {
    try {
      await pluginHealthClient.resume(pluginId, new AbortController().signal);
    } catch (error) {
      showToast(pluginHealthErrorMessage(error));
    }
    await refreshPluginHealth(pluginManager.catalog().installed.map((plugin) => plugin.id));
  };

  // The row itself shows progress and any failure (renderInstalledPluginRow
  // reads pluginManager.progressFor), the same way a registry install already
  // does — so this has nothing left to guess about the outcome, and nothing
  // to toast on success either. The controller rejects on failure so this does
  // not also print a lying "updated" toast; it is caught and dropped here.
  const updateInstalledPlugin = (pluginId: string): void => {
    void pluginManager.update(pluginId).catch(() => {});
  };

  const rollbackInstalledPlugin = async (pluginId: string): Promise<void> => {
    const name = pluginName(pluginId);
    const target = pluginManager.catalog().installed.find((entry) => entry.id === pluginId);
    const unsigned = target?.rollbackTrusted === false;
    try {
      await pluginManager.rollback(pluginId);
      showToast(
        unsigned
          ? t("app.plugin.rolledBackUnsigned", { name })
          : t("app.plugin.rolledBack", { name }),
      );
    } catch (error) {
      showToast(pluginErrorMessage(error));
    }
  };

  const togglePluginLog = async (pluginId: string): Promise<void> => {
    if (openPluginLogId === pluginId) {
      openPluginLogId = null;
      renderDiscoveredPlugins();
      return;
    }
    openPluginLogId = pluginId;
    // Always a fresh read: a log cached from an earlier visit could be exactly
    // the failure this panel must never quietly present as "nothing happened",
    // and the log can genuinely change between visits regardless.
    pluginJournalById.delete(pluginId);
    renderDiscoveredPlugins();
    const entries = await pluginHealthClient.getJournal(pluginId, new AbortController().signal);
    if (openPluginLogId === pluginId) {
      pluginJournalById.set(pluginId, entries);
      renderDiscoveredPlugins();
    }
  };

  // Quiky is the Store's installer, not a plugin the user manages: it has no
  // row in Settings and nothing to query on startup. It is subscribed to
  // because the host writes the finished game straight into the catalog, and
  // the shell reloads the library on its own rather than making the user find
  // a refresh.
  const installerClient = createDefaultQuikyClient();
  const refreshQuikyPluginStatus = async (signal?: AbortSignal): Promise<void> => {
    if (!supportsQuikyCache(platformFeatures) || quikyToolsChecking) return;
    quikyToolsChecking = true;
    renderDiscoveredPlugins();
    try {
      const status = await installerClient.getStatus(signal ?? new AbortController().signal);
      if (signal?.aborted) return;
      quikyPluginStatus = status;
    } catch {
      // Missing command or offline host keeps the previous answer.
    } finally {
      quikyToolsChecking = false;
      if (!signal?.aborted) renderDiscoveredPlugins();
    }
  };

  const installQuikyTool = async (tool: QuikyInstallableTool): Promise<void> => {
    if (!supportsQuikyCache(platformFeatures) || quikyInstallingTool || !installerClient.installTool) return;
    quikyInstallingTool = tool;
    renderDiscoveredPlugins();
    try {
      const tools = await installerClient.installTool(tool);
      quikyPluginStatus = {
        ...(quikyPluginStatus ?? unavailableQuikyStatus()),
        tools,
      };
      showToast(t("app.plugins.toolInstalled", { tool }));
    } catch (error) {
      showToast(quikyErrorMessage(error));
    } finally {
      quikyInstallingTool = null;
      renderDiscoveredPlugins();
    }
  };
  const refreshQuikyLogs = async (signal?: AbortSignal): Promise<void> => {
    if (!supportsQuikyCache(platformFeatures) || quikyLogsLoading || !installerClient.getLogs) return;
    quikyLogsLoading = true;
    try {
      const lines = await installerClient.getLogs(MAX_QUIKY_LOG_LINES, signal);
      if (signal?.aborted) return;
      quikyLogs = lines.slice(-MAX_QUIKY_LOG_LINES);
      quikyLogsLoaded = true;
    } catch {
      // Keep any previously loaded lines.
    } finally {
      quikyLogsLoading = false;
      if (!signal?.aborted) updateQuikyLogsInPlace();
    }
  };

  const stopQuikyProgress = installerClient.subscribe((progress) => {
    if (progress.phase === "installed") void refreshLibrary();
  });
  const stopQuikyLogs = installerClient.subscribeLogs?.((line) => {
    quikyLogs = [...quikyLogs, line].slice(-MAX_QUIKY_LOG_LINES);
    quikyLogsLoaded = true;
    updateQuikyLogsInPlace();
  });

  // The list beside the detail: the built-ins first, then whatever the
  // registry installed. Re-rendered whole: a card is cheap, and its selected
  // state follows the open view.
  function renderDiscoveredPlugins(): void {
    const installed = pluginManager.catalog().installed;
    const cards = [...builtInCards().map(renderBuiltInCard), ...installed.map(renderManagedPluginCard)];
    refs.pluginsInstalledList.replaceChildren(...cards);
    renderManagedPluginDetail();

    const ids = installed.map((plugin) => plugin.id);
    if (ids.join(",") !== pluginHealthIdsKey) {
      void refreshPluginHealth(ids);
    }
  }

  /**
   * What Orivo is being built towards, named rather than promised in a
   * changelog. A card marked "Soon" is an honest roadmap entry — honest right
   * up until the registry can offer the real thing: the day a version is
   * downloadable, its own catalogue card takes the place with a working
   * Install button, and this entry steps aside rather than showing the same
   * plugin twice (`ids` names the ones whose registry id is already decided).
   */
  const COMING_SOON_PLUGINS: ReadonlyArray<{
    name: string;
    summary: string;
    ids?: readonly string[];
  }> = [
    { name: "Spotify", summary: t("app.soon.spotify") },
    {
      name: "Moonlight / Sunshine",
      summary: t("app.soon.moonlight"),
      ids: ["com.orivo.gamestream"],
    },
    { name: "Playnite", summary: t("app.soon.playnite") },
    { name: "Ludusavi", summary: t("app.soon.ludusavi") },
  ];

  const renderComingSoonPlugins = (term: string): HTMLElement[] => {
    // The registry is the present tense of these promises: whatever it
    // already offers — by id, or simply by carrying the same name — renders
    // as a real catalogue card, so the teaser goes.
    const offered = pluginManager.catalog();
    const knownIds = new Set(
      [...offered.available, ...offered.installed].map((plugin) => plugin.id.toLocaleLowerCase()),
    );
    const knownNames = new Set(
      [...offered.available, ...offered.installed].map((plugin) =>
        plugin.name.toLocaleLowerCase(),
      ),
    );
    return COMING_SOON_PLUGINS.filter(
      (entry) =>
        !(entry.ids ?? []).some((id) => knownIds.has(id)) &&
        !knownNames.has(entry.name.toLocaleLowerCase()),
    )
      .filter(
        (entry) => !term || `${entry.name} ${entry.summary}`.toLocaleLowerCase().includes(term),
      )
      .map((entry) => {
        const soon = document.createElement("span");
        soon.className = "plugin-soon";
        soon.textContent = t("app.soon.badge");
        const card = pluginCard({
          id: entry.name,
          name: entry.name,
          category: pluginCategory(entry.ids?.[0] ?? "", entry.name),
          lines: [entry.summary],
          action: soon,
        });
        // A plugin that does not exist yet is a promise, not a control: it
        // only shows with Beta features on.
        card.classList.add("plugin-card--catalog", "plugin-card--soon", "plugins-debug-only");
        return card;
      });
  };

  /**
   * The detail column changes content, never place: whichever panel comes in
   * rises a few pixels into place, once per change of plugin, and not at all
   * under reduced motion (the stylesheet drops the animation there).
   */
  let shownPluginView: PluginView = "list";
  const playPluginDetailEntrance = (): void => {
    const panels = [...refs.pluginsDetail.children].filter(
      (child): child is HTMLElement => child instanceof HTMLElement && !child.hidden,
    );
    panels.forEach((panel, index) => {
      panel.classList.remove("is-entering");
      // Read layout once so the class removed above restarts the animation.
      void panel.offsetWidth;
      panel.style.setProperty("--enter-delay", `${index * 50}ms`);
      panel.classList.add("is-entering");
      panel.addEventListener("animationend", () => panel.classList.remove("is-entering"), {
        once: true,
      });
    });
  };

  // The runner profiles live inside the detail of the plugin that provides
  // them; the panel renders every runner, so the other groups are hidden.
  const filterRunnerGroups = (): void => {
    const only = refs.runnersPanel.dataset.plugin ?? "";
    for (const group of refs.runnersPanelBody.querySelectorAll<HTMLElement>("[data-runner-plugin]")) {
      group.hidden = Boolean(only) && group.dataset.runnerPlugin !== only;
    }
  };
  new MutationObserver(filterRunnerGroups).observe(refs.runnersPanelBody, { childList: true });

  const updatesLabel = (count: number): string =>
    t(count === 1 ? "app.plugins.updateWaiting" : "app.plugins.updatesWaiting", { count });

  const renderCategoryFilters = (categories: PluginCategory[]): void => {
    if (state.pluginCategoryFilter && !categories.includes(state.pluginCategoryFilter)) {
      state.pluginCategoryFilter = "";
    }
    refs.pluginsCatalogFilters.hidden = categories.length < 2;
    refs.pluginsCatalogFilters.replaceChildren(...categoryFilterChips(categories, state.pluginCategoryFilter));
  };

  /** One pill on the Plugins entry: how many releases wait. */
  const renderUpdateBadge = (): void => {
    const link = document.querySelector<HTMLElement>('[data-settings-section="plugins"]');
    if (!link) return;
    const count = pendingUpdateCount(pluginManager.catalog().installed);
    link.querySelector(".plugins-update-badge")?.remove();
    const badge = updateBadge(count, updatesLabel(count));
    if (badge) link.append(badge);
  };

  /** The catalogue half, separate so a Wine probe can refresh it in place. */
  const renderPluginCatalog = (): void => {
    // An iOS build downloads no code and starts no game itself, so what is left
    // of the section there is what is built in and works: the wallpaper search.
    refs.pluginsCatalogGroup.hidden = !platformFeatures.downloadablePlugins;
    refs.pluginsCatalogSearch.value = state.pluginCatalogSearch;
    const available = pluginManager.catalog().available;
    const installedIds = new Set(pluginManager.catalog().installed.map((plugin) => plugin.id));
    const term = state.pluginCatalogSearch.trim().toLocaleLowerCase();
    const shelf = state.pluginCategoryFilter;
    const winlator = isWinlatorHost(typeof navigator === "undefined" ? "" : navigator.userAgent);
    // Built-ins that are not set up go to the catalogue; Wallpaper Searcher and
    // the custom emulator stay beside the installed plugins whatever their state.
    const catalogBuiltIns: Array<{
      id: string;
      name: string;
      category: PluginCategory;
      card: () => HTMLElement;
    }> = [];
    if (platformFeatures.localRunners && !winlator && !wineIsInstalled()) {
      catalogBuiltIns.push({ id: "wine", name: "Wine", category: "compatibility", card: renderWineCatalogCard });
    }
    if (platformFeatures.localRunners && !winlator && !installedIds.has(WHISKY_PLUGIN_ID)) {
      catalogBuiltIns.push({
        id: WHISKY_PLUGIN_ID,
        name: "Whisky",
        category: "compatibility",
        card: renderWhiskyCatalogCard,
      });
    }
    if (emulatorsSupported() && !winlator && !switchEmulatorInstalled()) {
      catalogBuiltIns.push({
        id: "switch-emulator",
        name: t("emulators.switch.name"),
        category: "emulation",
        card: () => renderEmulatorCatalogCard("switch-emulator", t("emulators.switch.name"), t("emulators.switch.open")),
      });
    }
    if (emulatorsSupported() && !winlator && !dolphinInstalled()) {
      catalogBuiltIns.push({
        id: "dolphin",
        name: t("emulators.dolphin.name"),
        category: "emulation",
        card: () => renderEmulatorCatalogCard("dolphin", t("emulators.dolphin.name"), t("emulators.dolphin.open")),
      });
    }
    if (nxnativeAvailable && !nxnativeInstalled) {
      catalogBuiltIns.push({
        id: "nxnative",
        name: t("nxnative.name"),
        category: "emulation",
        card: renderRemovedNxnativeCard,
      });
    }
    if (dlss5Available && !dlss5Installed) {
      catalogBuiltIns.push({
        id: "dlss5",
        name: t("dlss5.name"),
        category: "visuals",
        card: renderRemovedDlss5Card,
      });
    }
    const matches = available.filter((entry) => matchesCatalog(entry, term, shelf));
    renderCategoryFilters(
      catalogCategories([...available, ...catalogBuiltIns.map(({ id, name }) => ({ id, name }))]),
    );
    renderUpdateBadge();
    const soon = renderComingSoonPlugins(term);
    const builtInCardsToShow = catalogBuiltIns
      .filter((entry) => (!shelf || shelf === entry.category) && (!term || entry.name.toLocaleLowerCase().includes(term)))
      .map((entry) => entry.card());
    refs.pluginsCatalogList.replaceChildren(...builtInCardsToShow, ...matches.map(renderPluginCatalogCard), ...soon);
    refs.pluginsCatalogEmpty.hidden = builtInCardsToShow.length + matches.length + soon.length > 0;
    // An empty registry and a search that matched nothing are different
    // problems, and telling the user to refine a search they never typed is
    // the kind of dead end this panel used to have.
    refs.pluginsCatalogEmpty.textContent =
      available.length + catalogBuiltIns.length === 0
        ? t("app.plugins.noneToInstall")
        : t("app.plugins.noMatch");
  };

  const renderPluginList = (): void => {
    const installed = pluginManager.catalog().installed;
    // A plugin removed while its detail was open leaves nothing to show.
    const managedId = openManagedPluginId();
    if (
      state.pluginView.startsWith(MANAGED_PLUGIN_VIEW) &&
      !installed.some((plugin) => plugin.id === managedId)
    ) {
      state.pluginView = "list";
    }
    const view = currentPluginView();
    renderDiscoveredPlugins();
    // Only a pick takes the list's place in a narrow window: the one open by
    // default shows beside the list, or not at all.
    refs.pluginsCatalogPanel.toggleAttribute("data-detail-open", state.pluginView !== "list");
    refs.wallpaperPluginPanel.hidden = view !== "wallpaper-searcher";
    refs.wineSettingsPanel.hidden = view !== "wine";
    refs.nxnativePanel.hidden = view !== "nxnative" || !nxnativePanel || !nxnativeInstalled;
    refs.dlss5Panel.hidden = view !== "dlss5" || !dlss5Panel || !dlss5Installed;
    refs.switchEmulatorPanel.hidden = view !== "switch-emulator" || !emulatorsSupported();
    refs.dolphinPanel.hidden = view !== "dolphin" || !emulatorsSupported();
    refs.customEmulatorPanel.hidden = view !== "custom-emulator" || !emulatorsSupported();
    refs.gamestreamSetupPanel.hidden = view !== "game-streaming" || !platformFeatures.localRunners;
    // The setup reads the PC and the plugin when it is opened and stops its
    // pairing watch when it is left, whichever way that happens: the back
    // button, another plugin, another section, or leaving Settings.
    const settingUp = view === "game-streaming" && platformFeatures.localRunners;
    if (settingUp && !gamestreamSetupOpen) {
      gamestreamSetupOpen = true;
      void gamestreamSetup.open();
    } else if (!settingUp && gamestreamSetupOpen) {
      gamestreamSetupOpen = false;
      gamestreamSetup.close();
    } else if (settingUp) {
      // The plugin's own ⋯ entries (an update, automatic updates) may have changed.
      gamestreamView.render();
    }
    const managed = installed.find((plugin) => plugin.id === openManagedPluginId());
    const runs = Boolean(managed?.extensions.some((kind) => kind.toLocaleLowerCase().includes("runner")));
    // Streaming is a runner too, but it is set up by its own guided steps.
    refs.runnersPanel.hidden = !platformFeatures.localRunners || !runs || view === "game-streaming";
    refs.runnersPanel.dataset.plugin = managed?.id ?? "";
    filterRunnerGroups();
    if (view !== shownPluginView) {
      shownPluginView = view;
      playPluginDetailEntrance();
      // Opened, by a pick or by default: Switch reads the Mac again.
      if (view === "nxnative") nxnativePanel?.open();
      if (view === "dlss5") dlss5Panel?.open();
      if (view === "switch-emulator" || view === "dolphin" || view === "custom-emulator") void emulatorPanels?.refresh();
    }

    renderPluginCatalog();
  };

  /**
   * What the cards say before their detail is ever opened: the PC streaming
   * uses, and Switch's checklist. Both are reads; nothing is set up here.
   */
  const loadPluginCardFacts = async (signal: AbortSignal): Promise<void> => {
    const [stream, nxnative, dlss5, quikyStatus] = await Promise.all([
      gameStreamClient.load(signal).catch(() => null),
      nxnativeAvailable && nxnativeInstalled
        ? invoke<NxnativeStatus>("nxnative_status").catch(() => null)
        : Promise.resolve(null),
      dlss5Available && dlss5Installed
        ? invoke<Dlss5Status>("dlss5_status").catch(() => null)
        : Promise.resolve(null),
      supportsQuikyCache(platformFeatures)
        ? installerClient.getStatus(signal).catch(() => null)
        : Promise.resolve(null),
    ]);
    if (signal.aborted) return;
    if (stream && !gamestreamSetup.snapshot().opened) streamingHost = stream.host.trim();
    if (nxnative) nxnativeStatus = nxnative;
    if (dlss5) dlss5Status = dlss5;
    if (quikyStatus) quikyPluginStatus = quikyStatus;
    void emulatorPanels?.refresh();
    renderDiscoveredPlugins();
  };

  const pluginName = (pluginId: string): string => {
    const catalog = pluginManager.catalog();
    const known =
      catalog.installed.find((plugin) => plugin.id === pluginId) ??
      catalog.available.find((plugin) => plugin.id === pluginId);
    return known?.name ?? pluginId;
  };

  // Removal and file installs have no row to print into, so their outcome goes
  // to the toast. A registry install does have a row, and reports there.
  const uninstallPlugin = async (pluginId: string): Promise<void> => {
    const name = pluginName(pluginId);
    try {
      await pluginManager.uninstall(pluginId);
      showToast(t("app.plugin.uninstalled", { name }));
    } catch (error) {
      showToast(pluginErrorMessage(error));
    }
  };

  const installPluginFromFile = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      showToast(t("app.plugin.fileNeedsDesktop"));
      return;
    }
    try {
      const installed = await pluginManager.installFromFile();
      // A cancelled picker is not a failure and says nothing.
      if (installed) showToast(t("app.plugin.installedToast", { name: pluginName(installed) }));
    } catch (error) {
      showToast(pluginErrorMessage(error));
    }
  };

  const openPluginDetail = (id: PluginView): void => {
    // A second press on the open card reads it again; the first is read as it opens.
    const again = currentPluginView() === id;
    state.pluginView = id;
    renderPluginList();
    renderWineSettingsPanel();
    if (id === "nxnative" && again) nxnativePanel?.open();
    if (id === "dlss5" && again) dlss5Panel?.open();
    if (id === "wine" && state.wineSettings.runner === null && !state.wineSettings.loading) {
      void refreshWineRunnerSettings();
    }
  };

  const renderWineSettingsPanel = (): void => {
    const settings = state.wineSettings;
    const open = currentPluginView() === "wine";
    refs.wineSettingsPanel.hidden = !open;
    refs.wineSettingsPanel.setAttribute("aria-busy", String(settings.loading));
    if (!open) {
      return;
    }

    refs.wineSettingsBody.replaceChildren();
    const body = refs.wineSettingsBody;
    if (settings.loading) {
      // Progress messages ("Downloading DXVK-macOS…") are set alongside
      // `loading`, so the notice has to survive the loading state instead of
      // being replaced by a generic spinner.
      appendWineNotice(body, settings.notice, settings.noticeTone);
      appendWineLoadingState(
        body,
        t("app.wine.loadingTitle"),
        t("app.wine.loadingBody"),
      );
      return;
    }

    appendWineRunnerSummary(body, settings.runner, t("app.wine.runnerStatus"));
    appendWineNotice(body, settings.notice, settings.noticeTone);

    const heading = document.createElement("h2");
    heading.className = "wine-settings-heading";
    heading.textContent = t("app.wine.profiles");
    body.append(heading);

    if (settings.profiles.length === 0) {
      const empty = document.createElement("section");
      empty.className = "wine-directory-empty";
      empty.textContent =
        t("app.wine.noProfiles");
      body.append(empty);
      return;
    }

    const profiles = document.createElement("div");
    profiles.className = "wine-settings-profiles";
    for (const profile of settings.profiles) {
      const card = document.createElement("section");
      card.className = "wine-profile-card";
      const profileHeader = document.createElement("div");
      profileHeader.className = "wine-profile-card__header";
      const copy = document.createElement("div");
      const profileName = document.createElement("h3");
      profileName.textContent = profile.displayName;
      const runnerLabel = document.createElement("p");
      runnerLabel.textContent = profile.wineLabel || "Wine-Staging";
      copy.append(profileName, runnerLabel);
      const stateLabel = document.createElement("span");
      stateLabel.className = "wine-profile-state";
      stateLabel.classList.toggle("is-disabled", !profile.enabled);
      stateLabel.textContent = profile.enabled ? t("app.wine.active") : t("app.wine.disabled");
      profileHeader.append(copy, stateLabel);
      card.append(profileHeader);

      const directoryHeading = document.createElement("p");
      directoryHeading.className = "wine-profile-card__label";
      directoryHeading.textContent = t("app.wine.allowedFolders");
      card.append(directoryHeading);
      const directories = document.createElement("ul");
      directories.className = "wine-profile-directories";
      if (profile.directories.length === 0) {
        const item = document.createElement("li");
        item.textContent = t("app.wine.noFolder");
        directories.append(item);
      } else {
        for (const directory of profile.directories) {
          const item = document.createElement("li");
          item.innerHTML = icon("folder") + "<span></span>";
          item.querySelector("span")!.textContent = directory.label;
          directories.append(item);
        }
      }
      card.append(directories);

      const graphicsHeading = document.createElement("p");
      graphicsHeading.className = "wine-profile-card__label";
      graphicsHeading.textContent = t("app.wine.graphics");
      const graphics = document.createElement("p");
      graphics.className = "wine-profile-card__graphics";
      graphics.textContent = profile.graphicsSummary;
      card.append(graphicsHeading, graphics);
      if (profile.graphicsBackend === "dxvk_macos") {
        const warning = document.createElement("p");
        warning.className = "wine-profile-card__warning";
        warning.textContent = t("app.wine.experimental");
        card.append(warning);
      }

      const lastImport = document.createElement("p");
      lastImport.className = "wine-profile-card__import";
      const importDetails = [
        profile.lastImport ? t("app.wine.lastImport", { when: profile.lastImport }) : "",
        profile.lastImportSummary,
      ].filter(Boolean);
      lastImport.textContent = importDetails.length > 0 ? importDetails.join(" · ") : t("app.wine.noImport");
      card.append(lastImport);

      if (settings.pendingDeleteProfileId === profile.id) {
        const confirmation = document.createElement("div");
        confirmation.className = "wine-delete-confirmation";
        const prompt = document.createElement("p");
        prompt.textContent = t("app.wine.deletePrompt");
        const confirm = wineActionButton("confirm-delete-wine-profile", t("app.wine.deleteConfirm"), "wine-danger-button");
        confirm.dataset.profileId = profile.id;
        const cancel = wineActionButton("cancel-delete-wine-profile", t("app.wine.keep"), "steam-secondary-button");
        confirmation.append(prompt, confirm, cancel);
        card.append(confirmation);
      } else {
        const actions = document.createElement("div");
        actions.className = "wine-profile-card__actions";
        const dxvk = wineActionButton(
          "install-dxvk-macos",
          profile.graphicsBackend === "dxvk_macos" ? t("app.wine.dxvkReinstall") : t("app.wine.dxvkEnable"),
          "steam-secondary-button",
          "monitor",
        );
        dxvk.dataset.profileId = profile.id;
        dxvk.disabled = !profile.enabled;
        if (profile.graphicsBackend === "dxvk_macos") {
          const wine3d = wineActionButton(
            "use-wine-3d",
            t("app.wine.useWine3d"),
            "steam-secondary-button",
          );
          wine3d.dataset.profileId = profile.id;
          actions.append(wine3d);
        }
        const toggle = wineActionButton(
          "toggle-wine-profile",
          profile.enabled ? t("app.wine.disable") : t("app.wine.enable"),
          "steam-secondary-button",
        );
        toggle.dataset.profileId = profile.id;
        toggle.dataset.enabled = String(!profile.enabled);
        const remove = wineActionButton("delete-wine-profile", t("app.wine.delete"), "wine-text-button");
        remove.dataset.profileId = profile.id;
        actions.append(dxvk, toggle, remove);
        card.append(actions);
      }
      profiles.append(card);
    }
    body.append(profiles);
  };

  const refreshWineRunnerSettings = async (render = true): Promise<void> => {
    const settings = state.wineSettings;
    // Settings loaders share one generation counter: a snapshot that resolves
    // after the section changed must never overwrite the fresher one.
    const request = settingsRequest;
    settings.loading = true;
    if (render) {
      renderWineSettingsPanel();
    }
    if (!isTauriRuntime()) {
      settings.loading = false;
      settings.runner = {
        state: "unavailable",
        available: false,
        version: "",
        message: t("app.wine.desktopOnly"),
      };
      settings.profiles = [];
      settings.notice = "";
      settings.noticeTone = "info";
      if (render) {
        renderWineSettingsPanel();
      }
      renderDiscoveredPlugins();
      renderPluginCatalog();
      return;
    }

    try {
      const snapshot = normaliseWineRunnerSettings(await invoke<unknown>("get_wine_runner_settings"));
      if (request !== settingsRequest) return;
      settings.runner = snapshot.runner;
      settings.profiles = snapshot.profiles;
      settings.notice = "";
      settings.noticeTone = "info";
      settings.pendingDeleteProfileId = "";
    } catch (error) {
      if (request !== settingsRequest) return;
      settings.notice = messageFromError(error, t("app.wine.loadFailed"));
      settings.noticeTone = "error";
    }
    settings.loading = false;
    if (render) {
      renderWineSettingsPanel();
    }
    // Wine moves between "mine" and the catalogue as its runner changes.
    renderDiscoveredPlugins();
    renderPluginCatalog();
  };

  const setWineProfileEnabled = async (profileId: string, enabled: boolean): Promise<void> => {
    if (!profileId || !isTauriRuntime()) {
      return;
    }
    state.wineSettings.notice = enabled ? t("app.wine.enabling") : t("app.wine.disabling");
    state.wineSettings.noticeTone = "info";
    renderWineSettingsPanel();
    try {
      await invoke("set_wine_profile_enabled", { profileId, enabled });
      await refreshWineRunnerSettings(false);
      state.wineSettings.notice = enabled ? t("app.wine.enabled") : t("app.wine.disabledDone");
      state.wineSettings.noticeTone = "success";
    } catch (error) {
      state.wineSettings.notice = messageFromError(error, t("app.wine.toggleFailed"));
      state.wineSettings.noticeTone = "error";
    }
    renderWineSettingsPanel();
  };

  const deleteWineProfile = async (profileId: string): Promise<void> => {
    if (!profileId || !isTauriRuntime()) {
      return;
    }
    state.wineSettings.notice = t("app.wine.deleting");
    state.wineSettings.noticeTone = "info";
    renderWineSettingsPanel();
    try {
      await invoke("delete_wine_profile", { profileId });
      state.wineSettings.pendingDeleteProfileId = "";
      await Promise.all([refreshWineRunnerSettings(false), refreshLibrary()]);
      state.wineSettings.notice = t("app.wine.deleted");
      state.wineSettings.noticeTone = "success";
    } catch (error) {
      state.wineSettings.notice = messageFromError(error, t("app.wine.deleteFailed"));
      state.wineSettings.noticeTone = "error";
    }
    renderWineSettingsPanel();
  };

  const focusSteamAccountPanel = (): void => {
    requestAnimationFrame(() => {
      if (!state.steamAccount.open) {
        return;
      }
      const steamId = refs.steamAccountPanel.querySelector<HTMLInputElement>("input[name='steam-id']");
      if (state.steamAccount.phase === "api-key" && steamId) {
        steamId.focus();
        return;
      }
      const primaryAction =
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='connect-qr']") ??
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='connect']") ??
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='sync']") ??
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='cancel-qr']") ??
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='cancel-wait']") ??
        refs.steamAccountPanel.querySelector<HTMLElement>("[data-steam-account-action='back']");
      (primaryAction ?? refs.steamAccountPanel).focus();
    });
  };

  const accountActionButton = (
    action: string,
    label: string,
    className = "steam-secondary-button",
    iconName: "library" | "refresh" | "close" | "settings" | "steam" = "library",
  ): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = className;
    button.dataset.steamAccountAction = action;
    button.innerHTML = icon(iconName) + "<span>" + label + "</span>";
    return button;
  };

  const renderSteamAccountPanel = (): void => {
    const account = state.steamAccount;
    const restoreFocus = refs.steamAccountPanel.contains(document.activeElement);
    // The row states what Steam is doing whether or not the panel is expanded,
    // so it is rendered before the early return below.
    renderSteamSourceRow();
    // The welcome screen runs this very same connector, and it is on screen
    // exactly when Settings is not. Repainting it here is what lets a sign-in
    // window opened from the first-run panel report back into that panel.
    renderOnboardingPanel();
    // The row already carries a connected account: its name, the sync glyph, and
    // Disconnect on hover. The panel is only for signing in, or for an error the
    // row has no room to say.
    const signedIn = account.status?.connected === true;
    const signingIn =
      account.phase === "qr" ||
      account.phase === "connecting" ||
      account.phase === "api-key" ||
      account.phase === "saving-api-key";
    refs.steamAccountPanel.hidden =
      !account.open || (signedIn && !signingIn && account.noticeTone !== "error");
    refs.steamAccountPanel.setAttribute(
      "aria-busy",
      String(account.phase === "loading" || account.phase === "qr" || account.phase === "connecting" || account.phase === "syncing" || account.phase === "saving-api-key"),
    );
    if (refs.steamAccountPanel.hidden) {
      return;
    }

    refs.steamAccountBody.replaceChildren();
    const body = refs.steamAccountBody;

    const appendNotice = (): void => {
      if (!account.notice) {
        return;
      }
      const notice = document.createElement("p");
      notice.className = "steam-notice steam-notice--" + account.noticeTone;
      notice.setAttribute("role", account.noticeTone === "error" ? "alert" : "status");
      notice.textContent = account.notice;
      body.append(notice);
    };

    if (account.phase === "loading" || account.phase === "idle") {
      const loading = document.createElement("section");
      loading.className = "steam-state steam-state--loading";
      loading.setAttribute("aria-live", "polite");
      const spinner = document.createElement("span");
      spinner.className = "steam-spinner";
      spinner.setAttribute("aria-hidden", "true");
      const heading = document.createElement("h2");
      heading.textContent = t("app.steam.checking");
      const message = document.createElement("p");
      message.textContent = t("app.steam.detailsStay", { device: hostDeviceLabel() });
      loading.append(spinner, heading, message);
      body.append(loading);
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    if (account.phase === "qr") {
      const qrSection = document.createElement("section");
      qrSection.className = "steam-state steam-state--loading";
      qrSection.setAttribute("aria-live", "polite");
      if (account.qrChallengeUrl) {
        const frame = document.createElement("div");
        frame.className = "steam-qr-frame";
        frame.innerHTML = renderQrSvg(account.qrChallengeUrl, t("app.steam.qrLabel"));
        qrSection.append(frame);
      } else {
        const spinner = document.createElement("span");
        spinner.className = "steam-spinner";
        spinner.setAttribute("aria-hidden", "true");
        qrSection.append(spinner);
      }
      const heading = document.createElement("h2");
      heading.textContent = t("app.steam.qrTitle");
      const message = document.createElement("p");
      message.textContent = t("app.steam.qrBody");
      const qrActions = document.createElement("div");
      qrActions.className = "steam-qr-actions";
      qrActions.append(
        accountActionButton("connect", t("app.steam.useBrowser"), "steam-secondary-button", "steam"),
        accountActionButton("cancel-qr", t("app.common.cancel"), "steam-secondary-button", "close"),
      );
      qrSection.append(heading, message, qrActions);
      body.append(qrSection);
      appendNotice();
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    if (account.phase === "connecting") {
      const waiting = document.createElement("section");
      waiting.className = "steam-state steam-state--loading";
      waiting.setAttribute("aria-live", "polite");
      const spinner = document.createElement("span");
      spinner.className = "steam-spinner";
      spinner.setAttribute("aria-hidden", "true");
      const heading = document.createElement("h2");
      heading.textContent = t("app.steam.continueTitle");
      const message = document.createElement("p");
      message.textContent = t("app.steam.continueBody");
      const complete = accountActionButton("complete-login", t("app.steam.signedIn"), "steam-import-button", "refresh");
      const cancel = accountActionButton("cancel-wait", t("app.steam.connectLater"), "steam-secondary-button", "close");
      waiting.append(spinner, heading, message, complete, cancel);
      body.append(waiting);
      appendNotice();
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    if (account.phase === "api-key") {
      const intro = document.createElement("section");
      intro.className = "steam-account-intro";
      const heading = document.createElement("h2");
      heading.textContent = t("app.steam.apiKeyTitle");
      const message = document.createElement("p");
      message.textContent = t("app.steam.apiKeyBody");
      intro.append(heading, message);

      const form = document.createElement("form");
      form.className = "steam-api-key-form";
      form.dataset.steamAccountForm = "api-key";

      const steamIdLabel = document.createElement("label");
      steamIdLabel.textContent = "SteamID64";
      const steamId = document.createElement("input");
      steamId.name = "steam-id";
      steamId.inputMode = "numeric";
      steamId.autocomplete = "off";
      steamId.required = true;
      steamId.placeholder = "7656119…";
      steamId.value = account.apiKeySteamId;
      steamIdLabel.append(steamId);

      const apiKeyLabel = document.createElement("label");
      apiKeyLabel.textContent = t("app.steam.apiKeyLabel");
      const apiKey = document.createElement("input");
      apiKey.name = "steam-api-key";
      apiKey.type = "password";
      apiKey.autocomplete = "off";
      apiKey.spellcheck = false;
      apiKey.required = true;
      apiKey.placeholder = t("app.steam.apiKeyPlaceholder");
      apiKeyLabel.append(apiKey);

      const help = document.createElement("a");
      help.className = "steam-api-key-help";
      help.href = "https://steamcommunity.com/dev/apikey";
      help.target = "_blank";
      help.rel = "noreferrer";
      help.textContent = t("app.steam.apiKeyGet");

      const actions = document.createElement("div");
      actions.className = "steam-account-actions";
      const back = accountActionButton("back", t("app.common.back"), "steam-secondary-button", "close");
      const submit = accountActionButton("save-api-key", t("app.steam.connectSync"), "steam-import-button", "library");
      submit.type = "submit";
      actions.append(back, submit);
      form.append(steamIdLabel, apiKeyLabel, help, actions);
      body.append(intro);
      appendNotice();
      body.append(form);
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    if (account.phase === "saving-api-key" || account.phase === "syncing") {
      const syncing = document.createElement("section");
      syncing.className = "steam-state steam-state--loading";
      syncing.setAttribute("aria-live", "polite");
      const spinner = document.createElement("span");
      spinner.className = "steam-spinner";
      spinner.setAttribute("aria-hidden", "true");
      const heading = document.createElement("h2");
      heading.textContent = account.phase === "saving-api-key" ? t("app.steam.saving") : t("app.steam.syncingLibrary");
      const message = document.createElement("p");
      message.textContent = t("app.steam.syncingBody");
      syncing.append(spinner, heading, message);
      body.append(syncing);
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    appendNotice();
    // When an error occurred (for example, the user cancelled the OS Keychain
    // prompt on sync), still offer the fallback sign-in actions below the notice.
    if (signedIn && account.phase !== "error") {
      if (restoreFocus) {
        focusSteamAccountPanel();
      }
      return;
    }

    const actions = document.createElement("div");
    actions.className = "steam-account-actions";
    actions.append(
      accountActionButton("connect-qr", t("app.steam.scanQr"), "steam-import-button", "steam"),
      accountActionButton("connect", t("app.steam.continueWith"), "steam-secondary-button", "steam"),
      accountActionButton("api-key", t("app.steam.useApiKey"), "steam-secondary-button", "settings"),
    );
    body.append(actions);
    if (restoreFocus) {
      focusSteamAccountPanel();
    }
  };

  const refreshSteamAccountStatus = async (): Promise<void> => {
    // Shares the settings generation counter with every other settings loader:
    // a status that resolves after the section changed is stale and must not
    // overwrite the fresher one (a slow "disconnected" beating a "connected").
    const request = settingsRequest;
    if (!isTauriRuntime()) {
      state.steamAccount.status = { connected: false, steamId: "", method: "", personaName: "" };
      state.steamAccount.phase = "disconnected";
      state.steamAccount.notice = t("app.steam.desktopOnly");
      state.steamAccount.noticeTone = "info";
      renderSteamAccountPanel();
      return;
    }

    try {
      const status = normaliseSteamAccountStatus(await invoke<unknown>("get_steam_account_status"));
      if (request !== settingsRequest) return;
      if (!status) {
        throw new Error(t("app.steam.invalidStatus"));
      }
      state.steamAccount.status = status;
      state.steamAccount.phase = status.connected ? "connected" : "disconnected";
      if (state.steamAccount.noticeTone !== "error") {
        state.steamAccount.notice = "";
      }
    } catch (error) {
      if (request !== settingsRequest) return;
      state.steamAccount.phase = "error";
      state.steamAccount.notice = messageFromError(error, t("app.steam.statusFailed"));
      state.steamAccount.noticeTone = "error";
    }
    renderSteamAccountPanel();
  };

  /**
   * One line of the sources list.
   *
   * Every store is built this way: its own logo with the presence dot on the
   * corner, its name, the sync glyph, and the decision right-aligned at the
   * end. A store that only sells data has no account to show, so its
   * right-hand slot carries its status instead — the logo, the name and the
   * spacing stay exactly the same.
   */
  const sourceRowElement = (
    provider: string,
    label: string,
    markHtml: string,
    connected: boolean,
  ): {
    row: HTMLDivElement;
    mark: HTMLSpanElement;
    name: HTMLSpanElement;
    actions: HTMLDivElement;
  } => {
    const row = document.createElement("div");
    row.className = "settings-row source-account-row";
    row.classList.toggle("is-connected", connected);
    row.dataset.sourceRow = provider;

    const mark = document.createElement("span");
    mark.className = "source-account-row__mark";
    // The logo is already named by the text beside it, but the presence dot
    // hanging off its corner is a sentence of its own and has to be reachable.
    mark.innerHTML = markHtml;

    const name = document.createElement("span");
    name.className = "source-account-row__name";
    name.textContent = label;

    const actions = document.createElement("div");
    actions.className = "source-account-row__actions";

    row.append(mark, name, actions);
    return { row, mark, name, actions };
  };

  /**
   * The pin in the logo's corner: that you are signed in to this store, and —
   * when it has one — the health of its price feed. It used to be a second
   * line under the name, and a dot carries the same sentence without costing a
   * line. A store you have not signed in to has no presence to report.
   */
  const sourcePresenceElement = (
    connected: boolean,
    health: ProviderStatus | undefined,
  ): HTMLSpanElement | null => {
    if (!connected) {
      return null;
    }
    const dot = document.createElement("span");
    dot.setAttribute("role", "img");
    if (health) {
      dot.className = `source-account-row__dot source-account-row__dot--${health.health}`;
      dot.title = health.message || t("app.source.storeData", { health: health.health.replace("-", " ") });
      dot.setAttribute("aria-label", t("app.source.storeData", { health: health.health.replace("-", " ") }));
      return dot;
    }
    dot.className = "source-account-row__dot source-account-row__dot--connected";
    dot.setAttribute("aria-label", t("app.common.connectedState"));
    return dot;
  };

  /**
   * The sync glyph beside a connected row. It is the one button in the list
   * that a picture says more than a word does: re-reading the store is the
   * same gesture on every one of them.
   */
  const sourceSyncButton = (provider: string | null, label: string): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "source-account-row__sync";
    button.innerHTML = icon("sync");
    button.setAttribute("aria-label", t("app.source.syncNamed", { name: label }));
    if (provider) {
      button.dataset.sourceAction = "sync";
      button.dataset.sourceProvider = provider;
    } else {
      button.dataset.steamRowAction = "sync";
    }
    return button;
  };

  /**
   * The right-hand slot of a row that has an account: who you are signed in
   * as. Under the pointer it becomes "Disconnect", so at rest the row states
   * an identity and on approach it offers the one thing that identity is for.
   */
  const sourceAccountButton = (options: {
    action: string;
    provider: string | null;
    idle: string;
    hover?: string;
    /**
     * The signed-in account. A connected card states the games it brought in
     * rather than who is signed in, so the account is a tooltip away.
     */
    account?: string;
  }): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "source-account-row__account";
    const said = options.account ? `${options.account} · ${options.idle}` : options.idle;
    button.setAttribute("aria-label", options.hover ? `${said} — ${options.hover}` : said);
    if (options.account) {
      button.title = options.account;
      // The count reads as a state, in the green every healthy state wears;
      // the outline only comes back under the pointer, with "Disconnect".
      button.classList.add("source-account-row__account--count");
    }
    if (options.provider) {
      button.dataset.sourceAction = options.action;
      button.dataset.sourceProvider = options.provider;
    } else {
      button.dataset.steamRowAction = options.action;
    }
    const name = document.createElement("span");
    name.className = options.account
      ? "source-account-row__account-name provider-health provider-health--available"
      : "source-account-row__account-name";
    name.textContent = options.idle;
    button.append(name);
    if (options.hover) {
      const hover = document.createElement("span");
      hover.className = "source-account-row__account-hover";
      hover.setAttribute("aria-hidden", "true");
      hover.textContent = options.hover;
      button.append(hover);
    }
    return button;
  };

  /**
   * Steam's row in the stores list.
   *
   * Steam is not a `ConnectedSource` — it has its own backend, its own sign-in
   * states and a local scan the other stores have no equivalent for — so it
   * cannot come from the same loop. It is rendered to match those rows exactly,
   * because to the person reading the page it is simply another store.
   */
  const renderSteamSourceRow = (): void => {
    const account = state.steamAccount;
    const connected = account.status?.connected === true;
    const busy = account.phase === "qr" || account.phase === "connecting" || account.phase === "syncing";
    // Steam's price-data health rides on its row, the same way every other
    // store's does, instead of being repeated under "Store data only".
    const health = state.providerStatuses.find((provider) => provider.provider === "steam");
    const { row, mark, actions } = sourceRowElement("steam", "Steam", brandIcon("steam"), connected);
    const presence = sourcePresenceElement(connected, health);
    if (presence) {
      mark.append(presence);
    }

    if (connected && !busy) {
      // The glyph belongs to the left group — logo, name, sync — so the
      // right-hand slot stays the account alone.
      row.insertBefore(sourceSyncButton(null, "Steam"), actions);
    }

    if (busy) {
      const spinner = document.createElement("span");
      spinner.className = "steam-spinner";
      spinner.setAttribute("aria-hidden", "true");
      const waiting = document.createElement("span");
      waiting.className = "source-account-row__waiting";
      waiting.setAttribute("role", "status");
      waiting.textContent =
        account.phase === "syncing"
          ? t("app.common.syncing")
          : account.phase === "qr"
            ? t("app.steam.qrWaiting")
            : t("app.common.continueInWindow");
      actions.append(spinner, waiting);
    } else if (connected) {
      actions.append(
        sourceAccountButton({
          action: "disconnect",
          provider: null,
          idle: gameCountLabel(sourceGameCount(state.games, ["steam"])),
          // The persona name is the account's own name; the id stands in
          // whenever Steam showed no profile to take one from.
          account: account.status?.personaName || account.status?.steamId || t("app.common.connectedState"),
          hover: t("app.common.disconnect"),
        }),
      );
    } else {
      actions.append(sourceAccountButton({ action: "connect", provider: null, idle: t("app.common.connect") }));
    }

    refs.steamSourceRow.replaceChildren(row);
  };

  // The Steam account card is part of Settings › Libraries, so "open" simply
  // tracks whether that section is on screen and its status is worth loading.
  const setSteamAccountPanelOpen = (open: boolean): void => {
    if (!open) {
      if (state.steamAccount.phase === "connecting" && isTauriRuntime()) {
        void invoke("cancel_steam_web_login");
      }
      if (state.steamAccount.phase === "qr" && isTauriRuntime()) {
        void invoke("cancel_steam_qr_login");
      }
      state.steamAccount.open = false;
      renderSteamAccountPanel();
      return;
    }

    state.steamAccount.open = true;
    state.steamAccount.phase = "loading";
    state.steamAccount.notice = "";
    renderSteamAccountPanel();
    void refreshSteamAccountStatus();
  };

  const syncSteamAccountLibrary = async (): Promise<void> => {
    if (!isTauriRuntime() || state.steamAccount.phase === "syncing") {
      return;
    }
    state.steamAccount.phase = "syncing";
    state.steamAccount.notice = "";
    renderSteamAccountPanel();

    try {
      const result = normaliseSteamAccountSyncResult(
        await invoke<unknown>("sync_steam_account_library"),
      );
      if (!result) {
        throw new Error(t("app.steam.invalidSync"));
      }
      state.steamAccount.lastSync = result;
      state.steamAccount.phase = "connected";
      state.steamAccount.notice = steamAccountSyncSummary(result);
      state.steamAccount.noticeTone = "success";
      await refreshLibrary();
      showToast(state.steamAccount.notice);
    } catch (error) {
      state.steamAccount.open = true;
      state.steamAccount.phase = "error";
      state.steamAccount.notice = messageFromError(error, t("app.steam.syncFailed"));
      state.steamAccount.noticeTone = "error";
    }
    renderSteamAccountPanel();
  };

  const startSteamQrLogin = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      state.steamAccount.phase = "disconnected";
      state.steamAccount.notice = t("app.steam.desktopOnly");
      state.steamAccount.noticeTone = "info";
      renderSteamAccountPanel();
      return;
    }
    state.steamAccount.open = true;
    state.steamAccount.phase = "qr";
    state.steamAccount.qrChallengeUrl = "";
    state.steamAccount.notice = "";
    renderSteamAccountPanel();
    try {
      const payload = await invoke<SteamQrChallengeEvent>("begin_steam_qr_login");
      if (state.steamAccount.phase !== "qr") return;
      state.steamAccount.qrChallengeUrl =
        typeof payload?.challengeUrl === "string" ? payload.challengeUrl : "";
      renderSteamAccountPanel();
    } catch (error) {
      state.steamAccount.qrChallengeUrl = "";
      state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
      state.steamAccount.notice = messageFromError(error, t("app.steam.qrFailed"));
      state.steamAccount.noticeTone = "error";
      renderSteamAccountPanel();
    }
  };

  const startSteamWebLogin = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      state.steamAccount.phase = "disconnected";
      state.steamAccount.notice = t("app.steam.desktopOnly");
      state.steamAccount.noticeTone = "info";
      renderSteamAccountPanel();
      return;
    }
    state.steamAccount.phase = "connecting";
    state.steamAccount.notice = "";
    renderSteamAccountPanel();
    try {
      await invoke("begin_steam_web_login");
    } catch (error) {
      state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
      state.steamAccount.notice = messageFromError(error, t("app.steam.windowFailed"));
      state.steamAccount.noticeTone = "error";
      renderSteamAccountPanel();
    }
  };

  const connectSteamWithApiKey = async (steamId: string, apiKey: string): Promise<void> => {
    if (!isTauriRuntime()) {
      return;
    }
    state.steamAccount.phase = "saving-api-key";
    state.steamAccount.notice = "";
    renderSteamAccountPanel();
    try {
      const status = normaliseSteamAccountStatus(
        await invoke<unknown>("connect_steam_with_api_key", { steamId, apiKey }),
      );
      if (!status?.connected) {
        throw new Error(t("app.steam.keySaveFailed"));
      }
      state.steamAccount.status = status;
      state.steamAccount.phase = "connected";
      await syncSteamAccountLibrary();
    } catch (error) {
      state.steamAccount.phase = "api-key";
      state.steamAccount.notice = messageFromError(error, t("app.steam.keyConnectFailed"));
      state.steamAccount.noticeTone = "error";
      renderSteamAccountPanel();
    }
  };

  const disconnectSteamAccount = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      return;
    }
    try {
      await invoke("disconnect_steam_account");
      state.steamAccount.status = { connected: false, steamId: "", method: "", personaName: "" };
      state.steamAccount.phase = "disconnected";
      state.steamAccount.lastSync = null;
      state.steamAccount.apiKeySteamId = "";
      state.steamAccount.notice = t("app.steam.disconnected");
      state.steamAccount.noticeTone = "info";
    } catch (error) {
      state.steamAccount.phase = "error";
      state.steamAccount.notice = messageFromError(error, t("app.steam.disconnectFailed"));
      state.steamAccount.noticeTone = "error";
    }
    renderSteamAccountPanel();
  };

  // -------------------------------------------------------------------------
  // Connected libraries (Epic, GOG, Ubisoft, Xbox, Microsoft Store, Instant Gaming)
  // -------------------------------------------------------------------------

  const sourceStatus = (provider: ConnectedSource): SourceAccountStatus =>
    state.sourceAccounts.statuses.find((status) => status.provider === provider) ??
    defaultSourceAccounts().find((status) => status.provider === provider)!;

  const setSourceNotice = (
    provider: ConnectedSource | null,
    notice: string,
    tone: SteamNoticeTone = "info",
  ): void => {
    state.sourceAccounts.notice = notice;
    state.sourceAccounts.noticeTone = tone;
    state.sourceAccounts.noticeProvider = provider;
  };

  const setSourceBusy = (provider: ConnectedSource, busy: boolean): void => {
    if (busy) {
      state.sourceAccounts.busy.add(provider);
    } else {
      state.sourceAccounts.busy.delete(provider);
    }
  };

  const sourceActionButton = (
    provider: ConnectedSource,
    action: string,
    label: string,
    className: string,
    iconName: IconName,
  ): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = className;
    button.dataset.sourceAction = action;
    button.dataset.sourceProvider = provider;
    button.innerHTML = icon(iconName) + "<span>" + label + "</span>";
    return button;
  };

  const renderSourceAccountsPanel = (): void => {
    // The welcome screen offers the same stores through the same commands, and
    // is on screen exactly when this panel is not. Repainting it here is what
    // carries a connect, a sync or a failure back to whichever of the two the
    // user actually started it from.
    renderOnboardingPanel();
    const body = refs.sourceAccountsBody;
    const restoreFocus = body.contains(document.activeElement);
    const focusedAction = restoreFocus
      ? (document.activeElement as HTMLElement | null)?.dataset.sourceAction ?? ""
      : "";
    const focusedProvider = restoreFocus
      ? (document.activeElement as HTMLElement | null)?.dataset.sourceProvider ?? ""
      : "";
    body.replaceChildren();
    refs.sourceAccountsPanel.setAttribute(
      "aria-busy",
      String(state.sourceAccounts.loading || state.sourceAccounts.busy.size > 0),
    );

    if (state.sourceAccounts.notice && state.sourceAccounts.noticeProvider === null) {
      body.append(sourceNoticeElement());
    }

    const list = document.createElement("div");
    list.className = "source-account-list";
    for (const descriptor of CONNECTED_SOURCES) {
      const status = sourceStatus(descriptor.provider);
      // Xbox and Microsoft Store are one Microsoft sign-in, so they are one
      // card: Xbox's, wearing both marks. The Store's own row is not drawn.
      if (descriptor.provider === "microsoft-store" && status.sharesSignInWith.includes("xbox")) {
        continue;
      }
      const pairedStore =
        descriptor.provider === "xbox" && status.sharesSignInWith.includes("microsoft-store")
          ? CONNECTED_SOURCES.find((entry) => entry.provider === "microsoft-store")
          : undefined;
      const busy = state.sourceAccounts.busy.has(descriptor.provider);
      const pending = state.sourceAccounts.pendingDisconnect === descriptor.provider;
      // This store's price-data health rides on the same row as its
      // connection, as a dot on the corner of its logo. It used to be a red
      // "Unavailable" pill on every row, which read as an error about the
      // store itself rather than a note about its price feed.
      const health = state.providerStatuses.find(
        (provider) => providerStatusForSource(provider.provider) === descriptor.provider,
      );
      const { row, mark, name, actions } = sourceRowElement(
        descriptor.provider,
        pairedStore ? "Xbox & Microsoft Store" : status.label,
        // Settings presents each store as itself, in its own colours and at a
        // size where the logo is the logo. The library, the hero badge and the
        // detail page keep the white marks.
        brandIcon(descriptor.icon) + (pairedStore ? brandIcon(pairedStore.icon) : ""),
        status.connected,
      );
      if (pairedStore) {
        mark.classList.add("source-account-row__mark--pair");
        // The one sentence the pair needs, behind an "i" rather than a line.
        const info = document.createElement("span");
        info.className = "source-account-row__info";
        info.tabIndex = 0;
        info.innerHTML = icon("info");
        const sentence = t("app.source.microsoftPair");
        info.title = sentence;
        info.setAttribute("role", "img");
        info.setAttribute("aria-label", sentence);
        name.append(info);
      }
      const presence = sourcePresenceElement(status.connected, health);
      if (presence) {
        mark.append(presence);
      }

      if (status.connected && !busy && !pending) {
        // Same place as Steam's: the left group, right after the name, so the
        // right-hand slot stays the account alone.
        row.insertBefore(sourceSyncButton(descriptor.provider, status.label), actions);
      }

      if (busy) {
        const spinner = document.createElement("span");
        spinner.className = "steam-spinner";
        spinner.setAttribute("aria-hidden", "true");
        const waiting = document.createElement("span");
        waiting.className = "source-account-row__waiting";
        waiting.setAttribute("role", "status");
        waiting.textContent = status.connected
          ? t("app.common.syncing")
          : status.style === "session"
            ? t("app.common.continueInWindow")
            : t("app.source.waitingSignIn");
        actions.append(spinner, waiting);
        actions.append(
          sourceActionButton(
            descriptor.provider,
            "cancel",
            t("app.common.cancel"),
            "steam-secondary-button",
            "close",
          ),
        );
      } else if (pending) {
        // Disconnecting is two decisions, not one: sign out, and optionally
        // forget what was already imported. Never guess the second.
        const confirm = document.createElement("span");
        confirm.className = "source-account-row__confirm";
        confirm.textContent = t("app.source.keepPrompt");
        actions.append(confirm);
        actions.append(
          sourceActionButton(
            descriptor.provider,
            "disconnect-keep",
            t("app.source.keepThem"),
            "steam-secondary-button",
            "check",
          ),
          sourceActionButton(
            descriptor.provider,
            "disconnect-forget",
            t("app.source.removeThem"),
            "steam-secondary-button",
            "close",
          ),
          sourceActionButton(
            descriptor.provider,
            "disconnect-cancel",
            t("app.common.cancel"),
            "steam-secondary-button",
            "chevron-left",
          ),
        );
      } else if (status.connected) {
        actions.append(
          sourceAccountButton({
            action: "disconnect",
            provider: descriptor.provider,
            // What the store brought in; the paired card counts both stores.
            idle: gameCountLabel(
              sourceGameCount(
                state.games,
                pairedStore ? [descriptor.provider, pairedStore.provider] : [descriptor.provider],
              ),
            ),
            // Who you are signed in as: the account, not a verdict about it.
            account: status.accountLabel || t("app.common.connectedState"),
            hover: t("app.common.disconnect"),
          }),
        );
      } else {
        actions.append(
          sourceAccountButton({
            action: "connect",
            provider: descriptor.provider,
            idle: t("app.common.connect"),
          }),
        );
      }

      if (
        state.sourceAccounts.notice &&
        state.sourceAccounts.noticeProvider === descriptor.provider
      ) {
        const wrapper = document.createElement("div");
        wrapper.className = "source-account-entry";
        wrapper.append(row, sourceNoticeElement());
        list.append(wrapper);
      } else {
        list.append(row);
      }

    }
    body.append(list);

    if (restoreFocus && focusedAction && focusedProvider) {
      requestAnimationFrame(() => {
        const next = body.querySelector<HTMLElement>(
          `[data-source-action="${focusedAction}"][data-source-provider="${focusedProvider}"]`,
        );
        (next ?? body.querySelector<HTMLElement>(`[data-source-provider="${focusedProvider}"] button`))?.focus();
      });
    }
  };

  const sourceNoticeElement = (): HTMLParagraphElement => {
    const notice = document.createElement("p");
    notice.className = "steam-notice steam-notice--" + state.sourceAccounts.noticeTone;
    notice.setAttribute(
      "role",
      state.sourceAccounts.noticeTone === "error" ? "alert" : "status",
    );
    notice.textContent = state.sourceAccounts.notice;
    return notice;
  };

  const refreshSourceAccounts = async (): Promise<void> => {
    // Shares the settings generation counter with every other settings loader,
    // so a status that resolves after the section changed cannot overwrite a
    // fresher one.
    const request = settingsRequest;
    if (!isTauriRuntime()) {
      state.sourceAccounts.statuses = defaultSourceAccounts();
      state.sourceAccounts.loading = false;
      renderSourceAccountsPanel();
      return;
    }
    state.sourceAccounts.loading = true;
    renderSourceAccountsPanel();
    try {
      const statuses = normaliseSourceAccounts(await invoke<unknown>("get_source_accounts"));
      if (request !== settingsRequest) return;
      state.sourceAccounts.statuses = statuses;
      if (state.sourceAccounts.noticeTone !== "error") {
        setSourceNotice(null, "");
      }
    } catch (error) {
      if (request !== settingsRequest) return;
      setSourceNotice(
        null,
        messageFromError(error, t("app.source.loadFailed")),
        "error",
      );
    }
    state.sourceAccounts.loading = false;
    renderSourceAccountsPanel();
  };

  const connectSourceAccount = async (provider: ConnectedSource): Promise<void> => {
    if (!isTauriRuntime() || state.sourceAccounts.busy.has(provider)) {
      return;
    }
    const label = connectedSourceDescriptor(provider).label;
    setSourceBusy(provider, true);
    setSourceNotice(provider, "");
    renderSourceAccountsPanel();
    try {
      await invoke<unknown>("connect_source_account", { provider });
      // The backend is the authority on what a sign-in produced, including for
      // the sibling source that shares the same account.
      await refreshSourceAccounts();
      // A session-style store imports its library as part of connecting, so
      // the Library has to be re-read either way.
      await refreshLibrary();
      setSourceNotice(provider, t("app.source.connected", { name: label }), "success");
      showToast(t("app.source.connected", { name: label }));
    } catch (error) {
      setSourceNotice(provider, messageFromError(error, t("app.source.connectFailed", { name: label })), "error");
    }
    setSourceBusy(provider, false);
    renderSourceAccountsPanel();
  };

  const syncSourceLibrary = async (provider: ConnectedSource): Promise<void> => {
    if (!isTauriRuntime() || state.sourceAccounts.busy.has(provider)) {
      return;
    }
    const label = connectedSourceDescriptor(provider).label;
    setSourceBusy(provider, true);
    setSourceNotice(provider, "");
    renderSourceAccountsPanel();
    try {
      const result = normaliseSourceSyncResult(
        await invoke<unknown>("sync_source_library", { provider }),
      );
      if (!result) {
        throw new Error(t("app.source.invalidSync", { name: label }));
      }
      state.sourceAccounts.lastSync.set(provider, result);
      await refreshLibrary();
      setSourceNotice(provider, sourceSyncSummary(result), "success");
      showToast(sourceSyncSummary(result));
    } catch (error) {
      setSourceNotice(provider, messageFromError(error, t("app.source.syncFailed", { name: label })), "error");
    }
    setSourceBusy(provider, false);
    renderSourceAccountsPanel();
  };

  /**
   * Re-sync every connected store, one after another.
   *
   * A library already in the catalog keeps the artwork it was imported with:
   * a connector that learns to fetch something new — a wordmark, a cleaner
   * wallpaper — changes nothing for the games already there. This is how the
   * user asks for that work to be done again without disconnecting anything.
   *
   * Sequential on purpose: each store is rate-limited on its own account, and
   * a burst of parallel syncs is how a provider decides to stop answering.
   */
  const resyncEveryLibrary = async (): Promise<void> => {
    if (!isTauriRuntime()) return;
    const connected = state.sourceAccounts.statuses
      .filter((status) => status.connected)
      .map((status) => status.provider);
    if (connected.length === 0) {
      showToast(t("app.source.connectFirst"));
      return;
    }

    showToast(
      connected.length === 1
        ? t("app.source.refreshingOne")
        : t("app.source.refreshingMany", { count: connected.length }),
    );
    for (const provider of connected) {
      await syncSourceLibrary(provider);
    }
    showToast(t("app.source.refreshed"));
  };

  const cancelSourceLogin = async (provider: ConnectedSource): Promise<void> => {
    if (!isTauriRuntime()) {
      return;
    }
    try {
      // Closing the window is what settles the pending connect: the awaiting
      // call resolves on its own, so nothing is cleared here.
      await invoke("cancel_source_login", { provider });
    } catch {
      // A window that is already gone is exactly the outcome asked for.
    }
  };

  const disconnectSourceAccount = async (
    provider: ConnectedSource,
    forgetGames: boolean,
  ): Promise<void> => {
    if (!isTauriRuntime()) {
      return;
    }
    const label = connectedSourceDescriptor(provider).label;
    state.sourceAccounts.pendingDisconnect = null;
    setSourceBusy(provider, true);
    renderSourceAccountsPanel();
    try {
      const removed = await invoke<unknown>("disconnect_source_account", {
        provider,
        forgetGames,
      });
      state.sourceAccounts.lastSync.delete(provider);
      const removedCount = typeof removed === "number" && Number.isFinite(removed) ? removed : 0;
      setSourceNotice(
        provider,
        forgetGames
          ? removedCount === 1
            ? t("app.source.disconnectedRemovedOne", { name: label })
            : t("app.source.disconnectedRemovedMany", { name: label, count: removedCount })
          : t("app.source.disconnectedKept", { name: label }),
        "info",
      );
      await refreshSourceAccounts();
      await refreshLibrary();
    } catch (error) {
      setSourceNotice(
        provider,
        messageFromError(error, t("app.source.disconnectFailed", { name: label })),
        "error",
      );
    }
    setSourceBusy(provider, false);
    renderSourceAccountsPanel();
  };

  /* -------------------------------------------------------------------------
     Notifications.

     The bell is the only place in Orivo that speaks without being asked, so it
     speaks quietly: a dot, a shake, and a card that waits. Everything it can
     say is optional advice about an optional key, which is exactly why none of
     it is allowed to become a modal, a toast or a badge with a number on it.
     ---------------------------------------------------------------------- */

  const persistNotifications = (): void => {
    saveNotificationRecord(notificationStorage, state.notifications.record);
  };

  /** What the app looks like right now, as far as this advice is concerned. */
  const notificationContext = (): NotificationContext => ({
    hasGames: !libraryIsEmpty(),
    hasArtworkKey: hasWallpaperKey(state.wallpaperCredentials),
    visitedLibrarySources: state.notifications.record.visitedLibrarySources,
  });

  const renderNotifications = (): void => {
    const record = state.notifications.record;
    const items = visibleNotifications(record);
    const unread = unreadNotificationCount(record);
    refs.notificationsDot.hidden = unread === 0;
    // Nothing new, no bell (`bellShown`). The last notice dismissed from an
    // open panel takes the panel with it, and focus that was in there lands on
    // the mark, the next control along, rather than on a node that just left
    // the page.
    const shown = bellShown(record, state.notifications.open);
    if (!shown && !refs.notificationsControl.hidden) {
      const hadFocus = refs.notificationsControl.contains(document.activeElement);
      if (state.notifications.open) {
        state.notifications.open = false;
        state.notifications.highlighted = [];
        refs.notificationsPanel.hidden = true;
        refs.notificationsButton.setAttribute("aria-expanded", "false");
        refs.topbar.classList.remove("is-notifications-open");
      }
      refs.notificationsControl.hidden = true;
      if (hadFocus) refs.libraryMenuButton.focus();
    }
    refs.notificationsControl.hidden = !shown;
    // Icon-only controls carry their own name, and this one's name changes.
    refs.notificationsButton.setAttribute(
      "aria-label",
      unread === 0 ? t("app.notifications.title") : t("app.notifications.unread", { count: unread }),
    );

    refs.notificationsList.replaceChildren();
    if (items.length === 0) {
      const empty = document.createElement("p");
      empty.className = "notifications-panel__empty";
      empty.textContent =
        t("app.notifications.empty");
      refs.notificationsList.append(empty);
      return;
    }

    for (const item of items) {
      const card = document.createElement("article");
      card.className = "notification-card";
      card.classList.toggle("is-unread", state.notifications.highlighted.includes(item.id));

      const mark = document.createElement("span");
      mark.className = "notification-card__mark";
      mark.setAttribute("aria-hidden", "true");
      mark.innerHTML = icon(item.icon);

      const copy = document.createElement("div");
      copy.className = "notification-card__copy";
      const title = document.createElement("strong");
      title.textContent = item.title;
      const body = document.createElement("p");
      body.textContent = item.body;
      const action = document.createElement("button");
      action.type = "button";
      action.className = "notification-card__action";
      action.dataset.notificationAction = "open";
      action.dataset.notificationId = item.id;
      action.textContent = item.actionLabel;
      copy.append(title, body, action);

      const dismiss = document.createElement("button");
      dismiss.type = "button";
      dismiss.className = "notification-card__dismiss";
      dismiss.dataset.notificationAction = "dismiss";
      dismiss.dataset.notificationId = item.id;
      dismiss.setAttribute("aria-label", t("app.notifications.dismiss", { title: item.title }));
      dismiss.innerHTML = icon("close");

      card.append(mark, copy, dismiss);
      refs.notificationsList.append(card);
    }
  };

  const setNotificationsOpen = (open: boolean, restoreFocus = false): void => {
    state.notifications.open = open;
    refs.notificationsPanel.hidden = !open;
    refs.notificationsButton.setAttribute("aria-expanded", String(open));
    refs.topbar.classList.toggle("is-notifications-open", open);
    if (open) {
      // Opening is what counts as reading. The dot goes now; the highlight on
      // the cards themselves survives until the panel closes again.
      state.notifications.highlighted = visibleNotifications(state.notifications.record)
        .filter((item) => !state.notifications.record.read.includes(item.id))
        .map((item) => item.id);
      state.notifications.record = markAllRead(state.notifications.record);
      persistNotifications();
      refs.notificationsButton.classList.remove("is-arriving");
    } else {
      state.notifications.highlighted = [];
    }
    renderNotifications();
    // Closing reads everything, and with nothing unread the bell has gone:
    // focus then goes to the mark, the next control along.
    if (!open && restoreFocus) {
      (refs.notificationsControl.hidden ? refs.libraryMenuButton : refs.notificationsButton).focus();
    }
  };

  /**
   * Where a notice's action goes. The artwork keys sit one level inside the
   * Plugins browser, which the route grammar has no way to name, so the plugin
   * to open is handed to the Settings page rather than written into the hash.
   */
  const openNotificationTarget = (id: NotificationId): void => {
    const notification = NOTIFICATIONS.find((entry) => entry.id === id);
    if (!notification) return;
    if (notification.target === "wallpaper-keys") {
      pendingPluginView = "wallpaper-searcher";
      navigate({ page: "settings", section: "plugins", attachGameId: null });
      return;
    }
    navigate({ page: "settings", section: "libraries", attachGameId: null });
  };

  /**
   * Deliver whatever has come due.
   *
   * Re-checked on a slow tick rather than scheduled once, because every notice
   * is conditional on the app as it stands: a key added while the timer runs,
   * or a library that is still empty, changes the answer.
   */
  const deliverDueNotifications = (): void => {
    const due = dueNotifications(
      Date.now() - notificationsStartedAt,
      notificationContext(),
      state.notifications.record,
    );
    for (const notification of due) {
      state.notifications.record = markDelivered(state.notifications.record, notification.id);
    }
    if (due.length > 0) {
      persistNotifications();
      renderNotifications();
      // Restarting an animation needs the class off, a reflow, then the class
      // on: re-adding a class the element already wears animates nothing.
      refs.notificationsButton.classList.remove("is-arriving");
      void refs.notificationsButton.offsetWidth;
      refs.notificationsButton.classList.add("is-arriving");
    }
    if (notificationsSettled(state.notifications.record) && notificationTimer !== null) {
      window.clearInterval(notificationTimer);
      notificationTimer = null;
    }
  };

  /* -------------------------------------------------------------------------
     The welcome screen: the Library when it holds nothing yet.

     It stands in front of the Library's own wallpaper rather than on a page of
     its own, so connecting a store dissolves into the library instead of
     navigating away from it. Its right-hand panel is three views deep at most
     and runs the very same connectors Settings does.
     ---------------------------------------------------------------------- */

  /** How deep a view sits, which is what tells a slide which way to go. */
  const onboardingDepth = (view: OnboardingView): number =>
    view.step === "choice" ? 0 : view.step === "sources" ? 1 : 2;

  const onboardingConnected = (provider: OnboardingSource): boolean =>
    provider === "steam" ? steamSourceConnected() : sourceStatus(provider).connected;

  const onboardingBusy = (provider: OnboardingSource): boolean =>
    provider === "steam"
      ? state.steamAccount.phase === "connecting" || state.steamAccount.phase === "syncing"
      : state.sourceAccounts.busy.has(provider);

  /** The last thing this store said, read from whichever state owns it. */
  const onboardingNotice = (
    provider: OnboardingSource,
  ): { message: string; tone: SteamNoticeTone } => {
    if (provider === "steam") {
      return { message: state.steamAccount.notice, tone: state.steamAccount.noticeTone };
    }
    return state.sourceAccounts.noticeProvider === provider
      ? { message: state.sourceAccounts.notice, tone: state.sourceAccounts.noticeTone }
      : { message: "", tone: "info" };
  };

  /** What the store says it is, falling back to Orivo's own copy for it. */
  const onboardingSourceDetail = (provider: OnboardingSource): string => {
    const descriptor = onboardingSourceDescriptor(provider);
    return provider === "steam"
      ? descriptor.detail
      : sourceStatus(provider).description || descriptor.detail;
  };

  const onboardingSignInDetail = (provider: OnboardingSource): string =>
    provider === "steam"
      ? onboardingSourceDescriptor("steam").signIn ?? ""
      : onboardingSignInLine(sourceStatus(provider).style);

  const onboardingBackButton = (): HTMLButtonElement => {
    const back = document.createElement("button");
    back.type = "button";
    back.className = "onboarding__back";
    back.dataset.onboardingAction = "back";
    back.innerHTML = icon("chevron-left");
    back.append(document.createTextNode(onboardingBackLabel(state.onboarding.view)));
    return back;
  };

  const onboardingHeading = (title: string, lead?: string): DocumentFragment => {
    const fragment = document.createDocumentFragment();
    const heading = document.createElement("h2");
    heading.className = "onboarding__panel-title";
    heading.textContent = title;
    fragment.append(heading);
    if (lead) {
      const paragraph = document.createElement("p");
      paragraph.className = "onboarding__panel-lead";
      paragraph.textContent = lead;
      fragment.append(paragraph);
    }
    return fragment;
  };

  const onboardingRow = (config: {
    action: string;
    provider?: OnboardingSource;
    mark: string;
    title: string;
    detail: string;
    connected?: boolean;
    /** A chevron promises another view. An action that opens the system file
     *  picker is not another view, so it wears none. */
    chevron?: boolean;
  }): HTMLButtonElement => {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "onboarding__row";
    row.dataset.onboardingAction = config.action;
    if (config.provider) row.dataset.onboardingProvider = config.provider;

    const mark = document.createElement("span");
    mark.className = "onboarding__row-mark";
    mark.setAttribute("aria-hidden", "true");
    mark.innerHTML = config.mark;

    const copy = document.createElement("span");
    copy.className = "onboarding__row-copy";
    const title = document.createElement("strong");
    title.textContent = config.title;
    const detail = document.createElement("small");
    detail.textContent = config.detail;
    copy.append(title, detail);

    row.append(mark, copy);
    if (config.connected) {
      const pill = document.createElement("span");
      pill.className = "onboarding__pill";
      pill.textContent = t("app.common.connectedState");
      row.append(pill);
    } else if (config.chevron !== false) {
      row.insertAdjacentHTML("beforeend", icon("chevron-right", "onboarding__chevron"));
    }
    return row;
  };

  const onboardingButton = (
    action: string,
    label: string,
    provider: OnboardingSource,
    primary = false,
  ): HTMLButtonElement => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = primary ? "onboarding__cta onboarding__cta--primary" : "onboarding__cta";
    button.dataset.onboardingAction = action;
    button.dataset.onboardingProvider = provider;
    button.textContent = label;
    return button;
  };

  /** Said once, in whichever view is on screen, when there is no backend. */
  const onboardingDesktopOnlyNote = (): HTMLParagraphElement => {
    const note = document.createElement("p");
    note.className = "onboarding__aside";
    note.textContent = t("app.onboarding.desktopOnly");
    return note;
  };

  const onboardingChoiceView = (): HTMLElement => {
    const view = document.createElement("div");
    view.className = "onboarding__view";

    const mark = document.createElement("span");
    mark.className = "onboarding__panel-mark";
    mark.setAttribute("aria-hidden", "true");
    mark.innerHTML = icon("folder");

    const rows = document.createElement("div");
    rows.className = "onboarding__rows";
    rows.append(
      onboardingRow({
        action: "sources",
        mark: icon("collections"),
        title: t("app.onboarding.connectTitle"),
        detail: t("app.onboarding.connectDetail"),
      }),
      onboardingRow({
        action: "local",
        mark: icon("folder"),
        title: t("app.onboarding.localTitle"),
        detail: t("app.onboarding.localDetail", { device: hostDeviceLabel() }),
        chevron: false,
      }),
    );
    // A whole folder of games or shortcuts in one go, where the host can read
    // one: the same door as the menu's "Games folders".
    if (platformFeatures.localRunners) {
      rows.append(
        onboardingRow({
          action: "game-folder",
          mark: icon("folder"),
          title: t("app.onboarding.folderTitle"),
          detail: t("app.onboarding.folderDetail"),
          chevron: false,
        }),
      );
    }

    const aside = document.createElement("p");
    aside.className = "onboarding__aside";
    aside.append(document.createTextNode(t("app.onboarding.alsoIn")));
    const link = document.createElement("button");
    link.type = "button";
    link.className = "onboarding__link";
    link.dataset.onboardingAction = "settings";
    link.textContent = t("app.onboarding.settingsLink");
    aside.append(link, document.createTextNode("."));

    view.append(
      mark,
      onboardingHeading(t("app.onboarding.emptyTitle"), t("app.onboarding.emptyBody")),
      rows,
      aside,
    );
    return view;
  };

  const onboardingSourcesView = (): HTMLElement => {
    const view = document.createElement("div");
    view.className = "onboarding__view";
    view.append(
      onboardingBackButton(),
      onboardingHeading(
        t("app.onboarding.connectTitle"),
        t("app.onboarding.sourcesBody"),
      ),
    );

    const rows = document.createElement("div");
    rows.className = "onboarding__rows onboarding__rows--scroll";
    for (const source of ONBOARDING_SOURCES) {
      rows.append(
        onboardingRow({
          action: "choose-source",
          provider: source.provider,
          mark: brandIcon(source.icon),
          title: source.label,
          detail: onboardingSourceDetail(source.provider),
          connected: onboardingConnected(source.provider),
        }),
      );
    }
    view.append(rows);
    if (!isTauriRuntime()) view.append(onboardingDesktopOnlyNote());
    return view;
  };

  const onboardingConnectView = (provider: OnboardingSource): HTMLElement => {
    const descriptor = onboardingSourceDescriptor(provider);
    const connected = onboardingConnected(provider);
    const busy = onboardingBusy(provider);
    const notice = onboardingNotice(provider);

    const view = document.createElement("div");
    view.className = "onboarding__view";
    view.append(onboardingBackButton());

    const head = document.createElement("div");
    head.className = "onboarding__connect-head";
    const mark = document.createElement("span");
    mark.className = "onboarding__panel-mark onboarding__panel-mark--brand";
    mark.setAttribute("aria-hidden", "true");
    mark.innerHTML = brandIcon(descriptor.icon);
    head.append(mark, onboardingHeading(descriptor.label));

    const fact = (name: IconName, text: string): HTMLLIElement => {
      const item = document.createElement("li");
      item.insertAdjacentHTML("afterbegin", icon(name));
      const copy = document.createElement("span");
      copy.textContent = text;
      item.append(copy);
      return item;
    };

    const facts = document.createElement("ul");
    facts.className = "onboarding__facts";
    facts.append(
      fact("collections", onboardingSourceDetail(provider)),
      fact("cloud", onboardingSignInDetail(provider)),
    );
    // A store Orivo can list but not start says so before the sign-in, not
    // afterwards when the Play button turns out to be missing.
    if (provider !== "steam" && !sourceStatus(provider).launchable) {
      facts.append(
        fact(
          "alert",
          t("app.onboarding.cannotLaunch", { store: descriptor.label }),
        ),
      );
    }
    view.append(head, facts);

    if (notice.message) {
      const element = document.createElement("p");
      element.className = `steam-notice steam-notice--${notice.tone}`;
      element.setAttribute("role", notice.tone === "error" ? "alert" : "status");
      element.textContent = notice.message;
      view.append(element);
    }

    const actions = document.createElement("div");
    actions.className = "onboarding__actions";

    if (busy) {
      const waiting = document.createElement("p");
      waiting.className = "onboarding__waiting";
      waiting.setAttribute("role", "status");
      const spinner = document.createElement("span");
      spinner.className = "steam-spinner";
      spinner.setAttribute("aria-hidden", "true");
      const label = document.createElement("span");
      label.textContent =
        provider === "steam" && state.steamAccount.phase === "syncing"
          ? t("app.onboarding.readingSteam")
          : t("app.onboarding.continueSignIn");
      waiting.append(spinner, label);
      actions.append(waiting, onboardingButton("cancel", t("app.common.cancel"), provider));
    } else if (connected) {
      // Connected, and the library is still empty. Asking again is the only
      // thing left that can change that, so it is the only thing offered.
      actions.append(
        onboardingButton("sync", t("app.onboarding.syncAgain", { store: descriptor.label }), provider, true),
      );
    } else {
      actions.append(
        onboardingButton("connect", t("app.onboarding.connectStore", { store: descriptor.label }), provider, true),
      );
    }
    view.append(actions);
    if (!isTauriRuntime()) view.append(onboardingDesktopOnlyNote());
    return view;
  };

  /**
   * Everything the panel is drawn from, flattened.
   *
   * Loading the account statuses repaints this panel in the same tick the user
   * pressed a row in it. Without this, that repaint replaced the DOM the slide
   * had just started on, and the navigation the panel is built around never
   * animated at all.
   */
  const onboardingSignature = (): string => {
    const view = state.onboarding.view;
    const store = view.step === "connect" ? view.provider : null;
    const notice = store ? onboardingNotice(store) : null;
    return JSON.stringify([
      view,
      isTauriRuntime(),
      platformFeatures.localRunners,
      store
        ? [
            onboardingConnected(store),
            onboardingBusy(store),
            onboardingSourceDetail(store),
            onboardingSignInDetail(store),
            notice?.message,
            notice?.tone,
            store === "steam" ? state.steamAccount.phase : "",
          ]
        : null,
      view.step === "sources"
        ? ONBOARDING_SOURCES.map((source) => [
            onboardingConnected(source.provider),
            onboardingSourceDetail(source.provider),
          ])
        : null,
    ]);
  };

  const renderOnboardingPanel = (): void => {
    if (refs.onboarding.hidden) return;
    const view = state.onboarding.view;
    const previous = state.onboarding.rendered;
    const signature = onboardingSignature();
    if (previous !== null && signature === state.onboarding.signature) return;
    const navigated = previous !== null && !isSameOnboardingView(previous, view);
    // WebKit does not focus a button on click, so this is only ever true when
    // the keyboard drove the change — which is exactly when focus has to move.
    const hadFocus = refs.onboardingPanel.contains(document.activeElement);

    const element =
      view.step === "sources"
        ? onboardingSourcesView()
        : view.step === "connect"
          ? onboardingConnectView(view.provider)
          : onboardingChoiceView();

    if (navigated) {
      element.classList.add(
        onboardingDepth(view) >= onboardingDepth(previous)
          ? "onboarding__view--forward"
          : "onboarding__view--back",
      );
      // The rows arrive just behind the view they sit in.
      element.querySelectorAll<HTMLElement>(".onboarding__row").forEach((row, index) => {
        row.style.animationDelay = `${60 + index * 40}ms`;
      });
    }

    state.onboarding.rendered = view;
    state.onboarding.signature = signature;
    refs.onboardingPanel.replaceChildren(element);

    if (navigated && hadFocus) {
      const next =
        element.querySelector<HTMLElement>(".onboarding__row, .onboarding__cta--primary") ??
        element.querySelector<HTMLElement>("button");
      next?.focus();
    }
  };

  const setOnboardingView = (view: OnboardingView): void => {
    if (isSameOnboardingView(state.onboarding.view, view)) return;
    state.onboarding.view = view;
    renderOnboardingPanel();
  };

  /** The bundled artwork the welcome screen stands on. */
  const showWelcomeWallpaper = (): void => {
    // A library that emptied out may have a hero still decoding. Its `reveal`
    // checks this counter, so bumping it is what stops the last game's artwork
    // fading in behind a screen that says there are no games.
    heroRequest += 1;
    const layer = refs.heroLayers[activeHero];
    if (layer.getAttribute("src") === WELCOME_WALLPAPER) return;
    // Straight onto the active layer: there is no outgoing artwork to cross
    // fade from, and the entrance animation is already carrying the arrival.
    layer.src = WELCOME_WALLPAPER;
    layer.classList.add("is-active");
    refs.heroLayers[1 - activeHero].classList.remove("is-active");
  };

  /**
   * Show or hide the welcome screen, and take the Library's own furniture out
   * of the layout while it is up.
   *
   * Nothing shows at all until the first load has answered: the two
   * alternatives are both a lie told for one frame — a hero with no game in
   * it, or a welcome screen shown to someone whose library is about to arrive.
   */
  const renderLibraryOnboarding = (): void => {
    const welcome = libraryLoaded && libraryIsEmpty();
    refs.libraryPage.classList.toggle("is-empty", !libraryLoaded || libraryIsEmpty());

    if (!welcome) {
      if (!refs.onboarding.hidden) {
        refs.onboarding.hidden = true;
        refs.onboarding.classList.remove("is-entering");
        // A library that empties again starts the walkthrough from the top
        // rather than resuming a store page nobody asked for twice.
        state.onboarding.view = INITIAL_ONBOARDING_VIEW;
        state.onboarding.rendered = null;
        state.onboarding.signature = "";
      }
      return;
    }

    if (!refs.onboarding.hidden) return;
    refs.onboarding.hidden = false;
    // A library that emptied out leaves its rail behind. CSS takes it out of
    // the layout, but the cards and their artwork are still in the document.
    refs.cards.replaceChildren();
    renderOnboardingPanel();
    showWelcomeWallpaper();
    refs.onboarding.classList.remove("is-entering");
    void refs.onboarding.offsetWidth;
    refs.onboarding.classList.add("is-entering");
    // The statuses decide which stores already read as connected, and Settings
    // has always been the only place that loads them.
    void refreshOnboardingStatuses();
  };

  const refreshOnboardingStatuses = async (): Promise<void> => {
    if (!isTauriRuntime()) return;
    await Promise.all([refreshSteamAccountStatus(), refreshSourceAccounts()]);
  };

  const connectFromOnboarding = async (provider: OnboardingSource): Promise<void> => {
    if (!isTauriRuntime()) {
      showToast(t("app.onboarding.desktopOnly"));
      return;
    }
    // Both of these repaint through the state their store already owns, which
    // is what pulls the welcome panel along with them.
    if (provider === "steam") await startSteamWebLogin();
    else await connectSourceAccount(provider);
  };

  const syncFromOnboarding = async (provider: OnboardingSource): Promise<void> => {
    if (!isTauriRuntime()) return;
    if (provider === "steam") await syncSteamAccountLibrary();
    else await syncSourceLibrary(provider);
  };

  const cancelFromOnboarding = async (provider: OnboardingSource): Promise<void> => {
    if (!isTauriRuntime()) return;
    if (provider !== "steam") {
      await cancelSourceLogin(provider);
      return;
    }
    try {
      await invoke("cancel_steam_web_login");
    } catch {
      // A window that is already gone is exactly the outcome asked for.
    }
  };

  const installDxvkMacosForProfile = async (profileId: string): Promise<void> => {
    const settings = state.wineSettings;
    if (!profileId || !isTauriRuntime() || settings.loading) {
      return;
    }
    settings.loading = true;
    settings.notice = t("app.wine.dxvkInstalling");
    settings.noticeTone = "info";
    renderWineSettingsPanel();
    try {
      await invoke("install_dxvk_macos_for_profile", { profileId });
      await refreshWineRunnerSettings(false);
      settings.notice = t("app.wine.dxvkReady");
      settings.noticeTone = "success";
      showToast(settings.notice);
    } catch (error) {
      settings.notice = messageFromError(error, t("app.wine.dxvkFailed"));
      settings.noticeTone = "error";
    }
    settings.loading = false;
    renderWineSettingsPanel();
  };

  const useWine3dForProfile = async (profileId: string): Promise<void> => {
    const settings = state.wineSettings;
    if (settings.loading || !isTauriRuntime()) {
      return;
    }
    settings.loading = true;
    settings.notice = t("app.wine.switching");
    settings.noticeTone = "info";
    renderWineSettingsPanel();
    try {
      await invoke("use_wine_3d_for_profile", { profileId });
      await refreshWineRunnerSettings(false);
      settings.notice = t("app.wine.switched");
      settings.noticeTone = "success";
      showToast(settings.notice);
    } catch (error) {
      settings.notice = messageFromError(error, t("app.wine.switchFailed"));
      settings.noticeTone = "error";
    }
    settings.loading = false;
    renderWineSettingsPanel();
  };

  /**
   * The ways a game can be started that are worth offering. A game installed
   * here and streamable from another machine has two; everything else has one,
   * and one is never a question.
   */
  const launchChoicesFor = (game: LibraryGame): LaunchOption[] =>
    (game.launchOptions ?? []).filter((option) => option.launchable);

  const launchGame = async (requestedGameId?: string, launchOption?: string): Promise<void> => {
    const requested = requestedGameId
      ? state.games.find((candidate) => candidate.id === requestedGameId)
      : undefined;
    // A caller that names a game means *that* game. Falling back to the
    // Library's current selection here would launch a different game than the
    // one on screen, which is exactly what a deep link opened before the
    // library loaded would do.
    if (requestedGameId && !requested) {
      showToast(t("app.launch.notInLibrary"));
      return;
    }
    const game = requested ?? selectedGame();
    if (!isTauriRuntime()) {
      showToast(t("app.launch.desktopOnly"));
      return;
    }
    // Enter and the controller still reach this while a game is starting; a
    // second launch on top of the first is never what was meant.
    if (launchSplash.isOpen()) return;

    try {
      // Offered beside a stream for an Epic game not yet on the phone: the
      // download itself, answered exactly as the Install button answers it.
      if (launchOption === INSTALL_ON_PHONE_OPTION) {
        showToast(t("app.launch.startingDownload", { title: game.title }));
        await invoke("install_epic_game", { gameId: game.id });
        startInstallWatch(INSTALL_WATCH_GRACE_TICKS);
        return;
      }
      if (!game.launchable) {
        if (isLocatableGame(game)) {
          await locateGame(game);
        } else if (hasStoreChoices(game)) {
          await offerStoreChoices(game.id, refs.playLaunchMenu, closeLaunchMenu);
        } else if (game.installState === "installing") {
          // Any in-flight install (Steam, Epic or Quiky) reports itself rather
          // than falling through to a generic showcase toast.
          showToast(t("app.launch.alreadyDownloading", { title: game.title }));
        } else if (
          game.source === "steam" &&
          isSteamMacPcInstallable(game, platformFeatures.steamWindowsMacos)
        ) {
          await offerSteamPcInstall(game, refs.playLaunchMenu, closeLaunchMenu);
        } else if (game.source === "steam") {
          showToast(t("app.launch.openingSteam", { title: game.title }));
          await invoke("install_steam_game", { gameId: game.id });
        } else if (game.source === "epic" && isEpicMacPcInstallable(game, platformFeatures.epicSelfDownload)) {
          await offerEpicPcInstall(game, refs.playLaunchMenu, closeLaunchMenu);
        } else if (game.source === "epic") {
          showToast(t("app.launch.startingDownload", { title: game.title }));
          await invoke("install_epic_game", { gameId: game.id });
          // Epic reports nothing back, so Orivo starts watching the launcher's
          // own manifests and paints the percentage itself. The grace ticks
          // cover the dialog the launcher puts up before the transfer begins.
          startInstallWatch(INSTALL_WATCH_GRACE_TICKS);
        } else if (game.source === "wine") {
          state.launchFeedback = {
            gameId: game.id,
            phase: "failed",
            message: t("app.launch.wineProfile"),
          };
          renderLaunchFeedback();
        } else {
          showToast(t("app.launch.showcase"));
        }
        return;
      }
      if (game.source === "wine") {
        state.launchFeedback = {
          gameId: game.id,
          phase: "launching",
          message: t("app.launch.wineLaunching"),
        };
        renderLaunchFeedback();
      }
      // The splash says "Starting" over the game's own art, so the toast that
      // used to say it is gone; a failure still speaks through it below.
      launchSplash.open(launchSplashFor(game));
      const result = await invoke<unknown>("launch_game", {
        gameId: game.id,
        launchOption: launchOption ?? null,
      });
      launchSplash.launched(game.id, readLaunchHandoff(result));
    } catch (error) {
      launchSplash.failed(game.id);
      const message = messageFromError(error, t("app.launch.failed", { title: game.title }));
      // A local game that would not start may have moved: the host has just
      // looked for it and marked it, and the card should say so now.
      if (game.source === "local") void refreshLibrary();
      // An iPhone version that no longer opens was deleted: the card goes back to Install.
      if (game.launchOptions?.some((option) => option.id === IOS_APP_OPTION)) void refreshLibrary();
      if (game.source === "wine") {
        state.launchFeedback = {
          gameId: game.id,
          phase: "failed",
          message,
        };
        renderLaunchFeedback();
      }
      showToast(message);
    }
  };

  /**
   * Ask where a game that moved is now. The host opens the file dialog and
   * points the card at what was picked; the card keeps its play time.
   */
  const locateGame = async (game: LibraryGame): Promise<boolean> => {
    if (!isTauriRuntime()) return false;
    try {
      const title = await invoke<string | null>("locate_game", { gameId: game.id });
      if (!title) return false;
      await refreshLibrary();
      showToast(t("app.locate.found", { title }));
      return true;
    } catch (error) {
      showToast(messageFromError(error, t("app.locate.failed", { title: game.title })));
      return false;
    }
  };

  const retryWineGameInCompatibility = async (gameId: string): Promise<void> => {
    if (!isTauriRuntime()) {
      return;
    }
    state.launchFeedback = {
      gameId,
      phase: "launching",
      message: t("app.launch.nextCompat"),
    };
    renderLaunchFeedback();
    try {
      await invoke("retry_wine_game_in_compatibility", { gameId });
      await launchGame(gameId);
    } catch (error) {
      const message = messageFromError(error, t("app.launch.compatUnavailable"));
      state.launchFeedback = { gameId, phase: "failed", message };
      renderLaunchFeedback();
      showToast(message);
    }
  };

  const applyMotionPreference = (): void => {
    const value = state.preferences.motion;
    root.dataset.motion = value;
    // Mirrored onto <html> so the CSS guards that cut motion (
    // `html:not([data-motion="full"])` under prefers-reduced-motion) can see
    // the per-app choice and stay out of the way for "full" motion.
    document.documentElement.dataset.motion = value;
    // And remembered, so the next start's first frame — the startup animation,
    // painted before the host is asked — already honours it.
    rememberMotionPreference(value);
  };

  const applyDeckSidePreference = (): void => {
    const value = state.preferences.deckSide;
    document.documentElement.dataset.deckSide = value;
    rememberDeckSide(value);
  };

  /**
   * What Orivo does once a game is on screen. The row exists only where Orivo
   * can actually get out of the way, which the host says once it has answered.
   */
  const renderGameStartPreference = (): void => {
    const row = root.querySelector<HTMLElement>("#preference-game-start-row");
    if (row) row.hidden = !platformFeatures.stepsAside;
    syncSegmented(root.querySelector<HTMLElement>("[data-segmented='onGameStart']"), state.preferences.onGameStart);
  };

  const renderPreferenceControls = (): void => {
    const segmented = (preference: string): HTMLElement | null =>
      root.querySelector<HTMLElement>(`[data-segmented='${preference}']`);
    syncSegmented(segmented("startPage"), state.preferences.startPage);
    syncSegmented(segmented("language"), state.preferences.language);
    syncSegmented(segmented("motion"), state.preferences.motion);
    syncSegmented(segmented("streamAnimation"), state.preferences.streamAnimation);
    syncSegmented(segmented("deckSide"), state.preferences.deckSide);
    const storeRegion = root.querySelector<HTMLSelectElement>("#preference-store-region");
    if (storeRegion) storeRegion.value = state.preferences.storeRegion;
    renderGameStartPreference();
    const showcase = root.querySelector<HTMLInputElement>("#preference-show-showcase");
    if (showcase) showcase.checked = state.preferences.showShowcaseGames;
    const sampleSocial = root.querySelector<HTMLInputElement>("#preference-debug-social");
    if (sampleSocial) sampleSocial.checked = state.preferences.debugSampleSocial;
    const editorialGames = root.querySelector<HTMLInputElement>("#preference-editorial-games");
    if (editorialGames) editorialGames.checked = state.preferences.showEditorialGames;
    const beta = root.querySelector<HTMLInputElement>("#preference-beta");
    if (beta) beta.checked = state.preferences.betaFeatures;
    const trailerAutoplay = root.querySelector<HTMLInputElement>("#preference-trailer-autoplay");
    if (trailerAutoplay) trailerAutoplay.checked = !state.preferences.trailerAutoplayOff;
    const trailerSound = root.querySelector<HTMLInputElement>("#preference-trailer-sound");
    if (trailerSound) trailerSound.checked = !state.preferences.trailerMuted;
    applyBetaFeatures();
    applyMotionPreference();
    applyDeckSidePreference();
  };

  /**
   * The price-data providers that are *not* a connectable library. A store you
   * can sign into shows its health inline on its own row instead, so nothing is
   * listed twice.
   */
  const renderProviderStatuses = (): void => {
    const list = root.querySelector<HTMLElement>("#provider-status-list");
    const soonRow = root.querySelector<HTMLElement>("#provider-soon-row");
    // Steam's row carries its health dot, so it has to be redrawn whenever
    // these statuses land.
    renderSteamSourceRow();
    if (!list) return;
    // Steam is excluded by name rather than through `providerStatusForSource`:
    // it is a row in this list now, but it is not a `ConnectedSource`, so it
    // has no descriptor for that mapping to return.
    const remaining = state.providerStatuses.filter(
      (provider) =>
        provider.provider !== "steam" && providerStatusForSource(provider.provider) === null,
    );
    // A store whose feed answers is a card beside the others; the ones that
    // can only say "Soon" share one line of logos under the grid, because a
    // card each made a roadmap the loudest thing on the page.
    const live = remaining.filter(
      (provider) => provider.health === "available" || provider.health === "degraded",
    );
    const soon = remaining.filter((provider) => !live.includes(provider));
    const fragment = document.createDocumentFragment();
    for (const provider of live) {
      const row = document.createElement("article");
      row.className = "provider-status-row";
      row.dataset.settingsSearchable = "";
      const mark = document.createElement("span");
      mark.className = "source-account-row__mark";
      mark.setAttribute("aria-hidden", "true");
      mark.innerHTML = providerLogoMarkup(provider.provider);
      const title = document.createElement("strong");
      title.textContent = provider.label;
      const status = document.createElement("span");
      status.className = `provider-health provider-health--${provider.health}`;
      status.textContent = providerHealthLabel(provider.health);
      // The feed's own words are still one pointer away; they simply no longer
      // earn a second line on every row.
      status.title = provider.message || status.textContent;
      row.append(mark, title, status);
      fragment.append(row);
    }
    list.replaceChildren(fragment);
    if (soonRow) {
      soonRow.hidden = soon.length === 0;
      const label = document.createElement("span");
      label.className = "source-soon__label";
      label.textContent = providerHealthLabel("not-configured");
      const items = soon.map((provider) => {
        const item = document.createElement("span");
        item.className = "source-soon__item";
        item.dataset.soonProvider = provider.provider;
        item.title = provider.message || provider.label;
        const mark = document.createElement("span");
        mark.className = "source-soon__mark";
        mark.setAttribute("aria-hidden", "true");
        mark.innerHTML = providerLogoMarkup(provider.provider);
        const name = document.createElement("span");
        name.textContent = provider.label;
        item.append(mark, name);
        return item;
      });
      soonRow.replaceChildren(label, ...items);
    }
    // The connectable rows carry the rest of the health chips, so they have to
    // repaint whenever provider status lands.
    renderSourceAccountsPanel();
  };

  /**
   * The logo of a store that has no account row of its own, in the same slot
   * every other store's logo occupies. These sell data only, so there is no
   * sign-in to show on the right — everything else about the line is the same.
   */
  const providerLogoMarkup = (provider: StoreProvider): string => {
    const file = STORE_LOGO_FILES[provider];
    if (file) {
      return `<img class="source-account-row__logo" src="/media/logos/${file}" alt="" />`;
    }
    const source = providerStatusForSource(provider);
    if (source) {
      return brandIcon(connectedSourceDescriptor(source).icon);
    }
    if (provider === "steam") {
      return brandIcon("steam");
    }
    return icon("store");
  };

  /**
   * Map a store-data provider onto the library source it is the same shop as.
   * `microsoft` covers both Microsoft surfaces, and the pairing is what lets
   * one row speak for both meanings.
   */
  const providerStatusForSource = (provider: StoreProvider): ConnectedSource | null => {
    switch (provider) {
      case "epic":
        return "epic";
      case "gog":
        return "gog";
      case "ubisoft":
        return "ubisoft";
      case "instant-gaming":
        return "instant-gaming";
      case "microsoft":
        return "microsoft-store";
      default:
        return null;
    }
  };

  const renderDataUsage = (): void => {
    const size = root.querySelector<HTMLElement>("#derived-cache-size");
    const bar = root.querySelector<HTMLElement>("#derived-cache-bar");
    if (size) size.textContent = formatDataSize(state.dataUsage.derivedCacheBytes);
    // One colour for the one figure the host measures: full when there is a
    // cache, empty once it has been cleared.
    if (bar) bar.style.width = state.dataUsage.derivedCacheBytes > 0 ? "100%" : "0%";
    const quikyHint = root.querySelector<HTMLElement>("#quiky-cache-hint");
    const quikyClear = root.querySelector<HTMLButtonElement>("#clear-quiky-cache");
    const hasQuikyData = state.quikyCacheUsage.bytes > 0 || state.quikyCacheUsage.entries > 0;
    if (quikyHint) {
      quikyHint.textContent = hasQuikyData
        ? t("app.data.quikyCacheHint", { size: formatDataSize(state.quikyCacheUsage.bytes) })
        : t("app.data.quikyCacheEmpty");
    }
    if (quikyClear) quikyClear.disabled = !hasQuikyData;
  };

  /**
   * "What's new", written large: the running version's highlights, bundled and
   * translated (src/release-highlights.ts). The version is the host's once it
   * has answered, the build's until then.
   */
  const runningVersion = (): string | null =>
    state.update.currentVersion || (typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : null);

  const renderAboutNews = (): void => {
    const section = root.querySelector<HTMLElement>("#about-news");
    const title = root.querySelector<HTMLElement>("#about-news-title");
    const list = root.querySelector<HTMLElement>("#about-news-list");
    if (!section || !title || !list) return;
    const news = aboutHighlights(RELEASE_HIGHLIGHTS, runningVersion());
    section.hidden = !news;
    if (!news) {
      list.replaceChildren();
      return;
    }
    title.textContent = t("app.about.newsTitle", { version: news.version });
    list.replaceChildren(
      ...news.items.map((item) => {
        const row = document.createElement("li");
        row.className = "about-news__item";
        const tile = document.createElement("span");
        tile.className = "plugin-icon";
        tile.dataset.category = item.tone;
        tile.innerHTML = icon(item.icon);
        const copy = document.createElement("span");
        copy.className = "about-news__copy";
        const heading = document.createElement("strong");
        heading.textContent = t(item.titleKey);
        const line = document.createElement("small");
        line.textContent = t(item.lineKey);
        copy.append(heading, line);
        row.append(tile, copy);
        return row;
      }),
    );
  };

  const renderUpdatePanel = (): void => {
    const button = root.querySelector<HTMLButtonElement>("#check-updates-button");
    const status = root.querySelector<HTMLElement>("#update-status");
    const progress = root.querySelector<HTMLElement>("#update-progress");
    const fill = progress?.querySelector<HTMLElement>(".update-progress__fill") ?? null;
    if (!button || !status || !progress) return;

    // Outside the desktop app there is no installer to run, so the action is
    // disabled and says why instead of failing on the first click.
    const description = isTauriRuntime()
      ? describeUpdateState(state.update)
      : {
          label: t("app.update.desktopLabel"),
          detail: t("app.update.desktopDetail"),
          buttonLabel: t("app.update.check"),
          buttonDisabled: true,
        };

    button.textContent = description.buttonLabel;
    button.disabled = description.buttonDisabled;
    // The hero's one strong action is installing what is waiting; a check is
    // offered too, but quietly.
    const shownStatus = isTauriRuntime() ? state.update.status : "idle";
    button.classList.toggle("is-primary", shownStatus === "available" || shownStatus === "ready");
    status.dataset.updateStatus = shownStatus;

    const label = document.createElement("span");
    label.className = "update-status__label";
    label.textContent = description.label;
    const detail = document.createElement("span");
    detail.className = "update-status__detail";
    detail.textContent = description.detail;
    status.replaceChildren(label, detail);
    // Drawn with the status because the host's version arrives with it.
    renderAboutNews();

    const downloading = isTauriRuntime() && state.update.status === "downloading";
    progress.hidden = !downloading;
    const percent = downloading ? updateProgressPercent(state.update) : null;
    // A server that sends no content length gives no percentage; the bar runs
    // indeterminate rather than sitting at a false 0%.
    progress.classList.toggle("update-progress--indeterminate", downloading && percent === null);
    if (percent === null) {
      progress.removeAttribute("aria-valuenow");
    } else {
      progress.setAttribute("aria-valuenow", String(percent));
    }
    if (fill) fill.style.width = `${percent ?? 100}%`;
  };

  const renderSettingsSearch = (): void => {
    const term = state.settingsSearch.trim().toLocaleLowerCase();
    const activePanel = refs.settingsPanels.find((panel) => !panel.hidden);
    if (!activePanel) return;
    for (const item of activePanel.querySelectorAll<HTMLElement>("[data-settings-searchable]")) {
      item.hidden = Boolean(term) && !item.textContent?.toLocaleLowerCase().includes(term);
    }
    // The topbar search only ever filters the visible plugin card; it must not
    // reveal a plugin detail view the user did not open.
    renderPluginList();
  };

  /**
   * Settings arrives as one soft cascade: the title and the lines of whichever
   * section is on screen rise together, and the tabs beside them move only when
   * the page itself is opened. A section switch repaints the content, never the
   * column beside it, so clicking a tab does not make the whole sidebar jump.
   * The delays are written here rather than in CSS so the order follows what
   * the page is actually showing, and the whole thing is skipped under reduced
   * motion — the animation is the only reason the classes exist.
   */
  const playSettingsEntrance = (enteringPage: boolean): void => {
    const layout = refs.settingsLayout;
    const sidebar = refs.settingsSidebar;
    // Skip forced-reflow stagger on phones so tab switches and swipes paint on frame 0.
    if (!layout || prefersReducedMotion() || isPhoneDeckActive()) {
      return;
    }
    const setDelay = (element: HTMLElement, delayMs: number): void => {
      element.style.setProperty("--enter-delay", `${delayMs}ms`);
    };
    const restart = (element: HTMLElement, timer: number): number => {
      window.clearTimeout(timer);
      element.classList.remove("is-entering");
      void element.offsetWidth; // one reflow, so a second visit starts it again
      element.classList.add("is-entering");
      // Taking the class back once the cascade is over is what keeps the rest
      // of the page honest: a row repainted by a landing sync is a repaint,
      // not a second entrance.
      return window.setTimeout(() => element.classList.remove("is-entering"), 1400);
    };
    if (enteringPage && sidebar) {
      refs.settingsSectionButtons.forEach((button, index) => setDelay(button, index * 22));
      settingsSidebarEntranceTimer = restart(sidebar, settingsSidebarEntranceTimer);
    }
    setDelay(refs.settingsTitle, enteringPage ? 50 : 0);
    const panel = refs.settingsPanels.find((candidate) => !candidate.hidden);
    if (panel) {
      const lines = Array.from(
        panel.querySelectorAll<HTMLElement>(
          // Every kind of block the panel renders: rows and statuses, the
          // labels above them, and the controls that are not rows — the
          // choices, the plugin search, the forms — so a card never half-
          // arrives with its controls already sitting on screen. The
          // stylesheet animates the same list; blocks that land after this
          // runs still take the path because its selectors are classes too.
          ".settings-row, .provider-status-row, .settings-group__label, .settings-hint, .settings-card__header, .settings-choices, .plugins-group__title, .plugin-card, .plugins-detail, .plugins-group__action, .plugins-search, .credentials-form, .settings-attributions",
        ),
      );
      const first = enteringPage ? 120 : 80;
      lines.forEach((line, index) => setDelay(line, first + index * 14));
    }
    settingsEntranceTimer = restart(layout, settingsEntranceTimer);
  };

  const renderSettingsRoute = (
    route: Extract<AppRoute, { page: "settings" }>,
    enteringPage: boolean,
  ): void => {
    const definition = SETTINGS_SECTIONS.find((section) => section.id === route.section)!;
    refs.settingsTitle.textContent = definition.label;
    for (const button of refs.settingsSectionButtons) {
      const active = button.dataset.settingsSection === route.section;
      button.classList.toggle("is-active", active);
      button.setAttribute("aria-selected", String(active));
      // A tablist is one Tab stop: Tab reaches the selected tab, the arrow keys
      // move between them.
      button.tabIndex = active ? 0 : -1;
    }
    for (const panel of refs.settingsPanels) {
      panel.hidden = panel.dataset.settingsPanel !== route.section;
    }
    renderPreferenceControls();
    renderProviderStatuses();
    renderDataUsage();
    renderUpdatePanel();
    renderSettingsSearch();
    playSettingsEntrance(enteringPage);
  };

  /**
   * The markup is built once in one language, so a different choice — made
   * here or on another start — takes effect by reloading. Returns whether it did.
   */
  const applyLanguagePreference = (): boolean => {
    if (!rememberLanguagePreference(state.preferences.language)) return false;
    window.location.reload();
    return true;
  };

  const loadPreferences = async (request = settingsRequest): Promise<void> => {
    if (!isTauriRuntime()) {
      renderPreferenceControls();
      return;
    }
    try {
      const preferences = normalisePreferences(await invoke<unknown>("get_preferences"));
      if (request !== settingsRequest) return;
      state.preferences = preferences;
      renderPreferenceControls();
      applyLanguagePreference();
    } catch (error) {
      if (request === settingsRequest) {
        showToast(messageFromError(error, t("app.prefs.loadFailed")));
      }
    }
  };

  const savePreferences = async (update: PreferencesUpdate): Promise<void> => {
    const previous = state.preferences;
    state.preferences = update.reset
      ? { ...DEFAULT_PREFERENCES }
      : normalisePreferences({ ...previous, ...update });
    renderPreferenceControls();
    if (!isTauriRuntime()) return;
    try {
      state.preferences = normalisePreferences(
        await invoke<unknown>("update_preferences", { update }),
      );
      renderPreferenceControls();
      if (applyLanguagePreference()) return;
      showToast(t(update.reset ? "toast.preferencesReset" : "toast.preferencesSaved"));
    } catch (error) {
      state.preferences = previous;
      renderPreferenceControls();
      showToast(messageFromError(error, t("toast.preferencesFailed")));
    }
  };

  const loadProviderStatuses = async (request = settingsRequest): Promise<void> => {
    if (!isTauriRuntime()) {
      renderProviderStatuses();
      return;
    }
    try {
      const result = await invoke<unknown>("get_store_home");
      if (request !== settingsRequest) return;
      const statuses = normaliseProviderStatuses(result);
      if (statuses.length > 0) state.providerStatuses = statuses;
    } catch {
      // Provider availability remains explicit even when the Store service is
      // offline or has not been integrated yet.
    }
    if (request === settingsRequest) renderProviderStatuses();
  };

  const loadDataUsage = async (request = settingsRequest): Promise<void> => {
    if (!isTauriRuntime()) {
      renderDataUsage();
      return;
    }
    try {
      const usage = normaliseDataUsage(await invoke<unknown>("get_data_usage"));
      if (request !== settingsRequest) return;
      state.dataUsage = usage;
      renderDataUsage();
    } catch (error) {
      if (request === settingsRequest) {
        showToast(messageFromError(error, t("app.data.loadFailed")));
      }
    }
    await platformFeaturesLoaded;
    if (request !== settingsRequest || !supportsQuikyCache(platformFeatures)) return;
    try {
      const quikyUsage = normaliseQuikyCacheUsage(await invoke<unknown>("get_quiky_cache_usage"));
      if (request !== settingsRequest) return;
      state.quikyCacheUsage = quikyUsage;
      renderDataUsage();
    } catch {
      // Builds without the installer plugin host omit this command.
    }
  };

  const renderWallpaperCredentials = (): void => {
    refs.wallpaperIgdbClientId.value = state.wallpaperCredentials.igdbClientId;
    refs.wallpaperIgdbClientSecret.value = state.wallpaperCredentials.igdbClientSecret;
    refs.wallpaperGoogleApiKey.value = state.wallpaperCredentials.googleApiKey;
    refs.wallpaperGoogleCseId.value = state.wallpaperCredentials.googleCseId;
    refs.wallpaperSteamGridDbApiKey.value = state.wallpaperCredentials.steamgriddbApiKey;
    // An empty box is not an unset feature: the placeholder shows the default
    // term the search already uses, so the form reads as "override this".
    refs.wallpaperSearchTermCover.value = state.wallpaperCredentials.searchTermCover;
    refs.wallpaperSearchTermLandscape.value = state.wallpaperCredentials.searchTermLandscape;
    refs.wallpaperSearchTermBackground.value = state.wallpaperCredentials.searchTermBackground;
    refs.wallpaperSearchTermLogo.value = state.wallpaperCredentials.searchTermLogo;
    // Each source says whether it is usable with what is saved.
    const credentials = state.wallpaperCredentials;
    const ready: Record<string, boolean> = {
      steamgriddb: Boolean(credentials.steamgriddbApiKey.trim()),
      igdb: Boolean(credentials.igdbClientId.trim() && credentials.igdbClientSecret.trim()),
      google: Boolean(credentials.googleApiKey.trim() && credentials.googleCseId.trim()),
    };
    for (const pill of refs.wallpaperPluginPanel.querySelectorAll<HTMLElement>("[data-ws-status]")) {
      const on = ready[pill.dataset.wsStatus ?? ""] === true;
      pill.textContent = on ? t("app.common.connectedState") : t("app.wallpaper.needsKey");
      pill.classList.toggle("ws-pill--on", on);
    }
    refs.wallpaperCredentialsSave.disabled = state.wallpaperCredentialsSaving;
    refs.wallpaperCredentialsSave.textContent = state.wallpaperCredentialsSaving
      ? t("app.wallpaper.saving")
      : t("app.wallpaper.save");
  };

  /**
   * `quiet` is for the read at startup, which nobody asked for: the notice
   * about artwork keys has to know whether one is already set before it offers
   * to help. A failure there is worth nothing to the user, so it says nothing.
   */
  const loadWallpaperCredentials = async (
    request = settingsRequest,
    quiet = false,
  ): Promise<void> => {
    if (!isTauriRuntime()) {
      renderWallpaperCredentials();
      return;
    }
    try {
      const credentials = normaliseWallpaperCredentials(
        await invoke<unknown>("get_wallpaper_credentials"),
      );
      if (request !== settingsRequest) return;
      state.wallpaperCredentials = credentials;
      renderWallpaperCredentials();
    } catch (error) {
      if (request === settingsRequest && !quiet) {
        showToast(messageFromError(error, t("app.wallpaper.loadFailed")));
      }
    }
  };

  const saveWallpaperCredentials = async (): Promise<void> => {
    const update: WallpaperCredentialsUpdate = {
      igdbClientId: refs.wallpaperIgdbClientId.value.trim(),
      igdbClientSecret: refs.wallpaperIgdbClientSecret.value.trim(),
      googleApiKey: refs.wallpaperGoogleApiKey.value.trim(),
      googleCseId: refs.wallpaperGoogleCseId.value.trim(),
      steamgriddbApiKey: refs.wallpaperSteamGridDbApiKey.value.trim(),
      searchTermCover: refs.wallpaperSearchTermCover.value.trim(),
      searchTermLandscape: refs.wallpaperSearchTermLandscape.value.trim(),
      searchTermBackground: refs.wallpaperSearchTermBackground.value.trim(),
      searchTermLogo: refs.wallpaperSearchTermLogo.value.trim(),
    };
    if (!isTauriRuntime()) {
      state.wallpaperCredentials = { ...EMPTY_WALLPAPER_CREDENTIALS, ...update };
      renderWallpaperCredentials();
      showToast(t("app.wallpaper.desktopOnly"));
      return;
    }
    const previous = state.wallpaperCredentials;
    state.wallpaperCredentialsSaving = true;
    renderWallpaperCredentials();
    try {
      state.wallpaperCredentials = normaliseWallpaperCredentials(
        await invoke<unknown>("update_wallpaper_credentials", { update }),
      );
      renderWallpaperCredentials();
      showToast(t("app.wallpaper.saved"));
    } catch (error) {
      state.wallpaperCredentials = previous;
      renderWallpaperCredentials();
      showToast(messageFromError(error, t("app.wallpaper.saveFailed")));
    } finally {
      state.wallpaperCredentialsSaving = false;
      renderWallpaperCredentials();
    }
  };

  /** The host holds the addresses; the page only says which one it means. */
  const openOrivoPage = async (page: string): Promise<void> => {
    if (!isTauriRuntime()) {
      showToast(t("app.about.linkDesktop"));
      return;
    }
    try {
      await invoke("open_orivo_page", { page });
    } catch (error) {
      showToast(messageFromError(error, t("app.store.openFailed")));
    }
  };

  const openDataFolder = async (): Promise<void> => {
    if (!isTauriRuntime()) {
      showToast(t("app.data.folderDesktop"));
      return;
    }
    try {
      await invoke("open_data_folder");
    } catch (error) {
      showToast(messageFromError(error, t("app.data.folderFailed")));
    }
  };

  const clearDerivedData = async (): Promise<void> => {
    const clear = root.querySelector<HTMLButtonElement>("#clear-derived-cache");
    if (clear) clear.disabled = true;
    try {
      if (isTauriRuntime()) {
        state.dataUsage = normaliseDataUsage(await invoke<unknown>("clear_derived_cache"));
      } else {
        state.dataUsage = { derivedCacheBytes: 0, derivedCacheEntries: 0, refreshedAt: null };
      }
      renderDataUsage();
      showToast(t("app.data.cleared"));
    } catch (error) {
      showToast(messageFromError(error, t("app.data.clearFailed")));
    } finally {
      if (clear) clear.disabled = false;
    }
  };

  const clearQuikyCache = async (): Promise<void> => {
    const clear = root.querySelector<HTMLButtonElement>("#clear-quiky-cache");
    if (clear) clear.disabled = true;
    const before = state.quikyCacheUsage;
    try {
      const after = isTauriRuntime()
        ? normaliseQuikyCacheUsage(await invoke<unknown>("clear_quiky_cache"))
        : { bytes: 0, entries: 0, activeEntries: 0 };
      state.quikyCacheUsage = after;
      renderDataUsage();
      const freedBytes = Math.max(0, before.bytes - after.bytes);
      const removedEntries = Math.max(0, before.entries - after.entries);
      if (freedBytes > 0 || removedEntries > 0) {
        showToast(
          after.activeEntries > 0
            ? t("app.data.quikyCacheClearedKeepingActive", { size: formatDataSize(freedBytes) })
            : t("app.data.quikyCacheCleared", { size: formatDataSize(freedBytes) }),
        );
      } else if (after.activeEntries > 0) {
        showToast(t("app.data.quikyCacheActiveOnly"));
      } else {
        showToast(t("app.data.quikyCacheAlreadyEmpty"));
      }
    } catch (error) {
      showToast(messageFromError(error, t("app.data.quikyCacheClearFailed")));
      renderDataUsage();
    }
  };

  // The handle is a reference to a resource held by the Rust side, and only
  // `close()` releases it. Dropping the reference instead would leak one entry
  // per check for the lifetime of the process.
  const releasePendingUpdate = (): void => {
    const previous = pendingUpdate;
    pendingUpdate = null;
    void previous?.close().catch(() => {});
  };

  const checkForUpdates = async (): Promise<void> => {
    state.update = startCheck(state.update);
    releasePendingUpdate();
    renderUpdatePanel();
    try {
      // Imported here, not at the top of the module: the plugin talks to the
      // Tauri IPC on load, which does not exist in the browser preview or in
      // jsdom. Keeping it lazy is what makes the whole page survive without it.
      const { check } = await import("@tauri-apps/plugin-updater");
      const update = await check();
      pendingUpdate = update;
      state.update = applyCheckResult(state.update, update);
    } catch (error) {
      // The updater is not an `invoke` of ours, and a player whose check fails
      // stays on the build they have: the one failure that keeps every fix
      // from reaching them.
      reportFailure("updater:check", error);
      state.update = applyError(state.update, error);
    }
    renderUpdatePanel();
  };

  const downloadAndInstallUpdate = async (): Promise<void> => {
    const update = pendingUpdate;
    if (!update) {
      // The handle is gone (a failed check cleared it), so re-check rather than
      // leave the button pointing at nothing.
      await checkForUpdates();
      return;
    }
    state.update = startDownload(state.update);
    renderUpdatePanel();
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") {
          state.update = applyProgress(state.update, 0, event.data.contentLength ?? null);
        } else if (event.event === "Progress") {
          state.update = applyProgress(state.update, event.data.chunkLength);
        } else {
          state.update = markReady(state.update);
        }
        renderUpdatePanel();
      });
      // `Finished` is emitted before the installer returns, so readiness is
      // confirmed here as well: the button must never offer a restart for an
      // install that has not actually completed.
      state.update = markReady(state.update);
      renderUpdatePanel();
      showToast(t("app.update.installed"));
    } catch (error) {
      reportFailure("updater:install", error);
      state.update = applyError(state.update, error);
      renderUpdatePanel();
      showToast(messageFromError(error, t("app.update.installFailed")));
    }
  };

  const restartForUpdate = async (): Promise<void> => {
    try {
      const { relaunch } = await import("@tauri-apps/plugin-process");
      await relaunch();
    } catch (error) {
      // Only the restart failed: the update is installed and still waiting, so
      // the row keeps offering it. Falling into the error state would send the
      // retry back to a fresh check, which would download the same build again.
      showToast(
        messageFromError(error, t("app.update.restartFailed")),
      );
    }
  };

  // One button drives the whole flow, so what it does is read off the state it
  // is currently rendering.
  const runUpdateAction = async (): Promise<void> => {
    if (!isTauriRuntime()) return;
    const status = state.update.status;
    if (status === "checking" || status === "downloading") return;
    if (status === "ready") {
      await restartForUpdate();
      return;
    }
    if (status === "available") {
      await downloadAndInstallUpdate();
      return;
    }
    await checkForUpdates();
  };

  // The keys step the rail through the library's own list: the rail renders a
  // window of it, so the card after the last one on screen is ours to name.
  // Hand scrolling (trackpad, wheel, touch) moves the viewport without moving
  // the selection, so approaching either edge of the rendered window slides it
  // in that direction and compensates `scrollLeft` in the same frame.
  const slideRailWindowForScroll = (): void => {
    const scrollLeft = refs.cards.scrollLeft;
    const delta = scrollLeft - lastRailScrollLeft;
    lastRailScrollLeft = scrollLeft;

    if (currentRoute.page !== "library" || refs.cards.hasAttribute("data-nav-driven")) {
      return;
    }

    const games = visibleGames();
    if (games.length <= MAX_RENDERED_LIBRARY_CARDS) {
      return;
    }

    const viewportWidth = refs.cards.clientWidth;
    if (viewportWidth <= 0) {
      return;
    }

    const cards = Array.from(refs.cards.querySelectorAll<HTMLButtonElement>(".game-card"));
    if (cards.length === 0 || (cards[0].offsetWidth === 0 && cards[cards.length - 1].offsetLeft === 0)) {
      return;
    }

    const viewportRight = scrollLeft + viewportWidth;
    let firstVisible = -1;
    let lastVisible = 0;
    for (let index = 0; index < cards.length; index += 1) {
      const left = cards[index].offsetLeft;
      const right = left + cards[index].offsetWidth;
      if (firstVisible < 0 && right > scrollLeft) firstVisible = index;
      if (left < viewportRight) lastVisible = index;
      else if (firstVisible >= 0) break;
    }
    if (firstVisible < 0) firstVisible = cards.length - 1;

    const lastStart = games.length - MAX_RENDERED_LIBRARY_CARDS;
    const nearLeft = delta <= 0 && railWindowStart > 0 && firstVisible < RAIL_WINDOW_MARGIN;
    const nearRight =
      delta >= 0 && railWindowStart < lastStart && lastVisible >= cards.length - RAIL_WINDOW_MARGIN;
    if (!nearLeft && !nearRight) {
      return;
    }

    const visibleCenter = railWindowStart + Math.floor((firstVisible + lastVisible) / 2);
    const nextStart = Math.min(
      Math.max(0, visibleCenter - Math.floor(MAX_RENDERED_LIBRARY_CARDS / 2)),
      lastStart,
    );
    if (
      nextStart === railWindowStart ||
      (nearLeft && !nearRight && nextStart > railWindowStart) ||
      (nearRight && !nearLeft && nextStart < railWindowStart)
    ) {
      return;
    }

    railFollowsSelection = false;
    const rendered = renderCards(nextStart);
    hydrateLibraryMedia(rendered);
  };

  // Cards leaving on the left fade over the first stretch of the shelf. Each
  // departing card gets its own mask, placed where the shelf's edge crosses
  // it; every other card has none, so the glass ones keep their blur. At rest
  // (not scrolled) nothing is masked, and the first card is fully drawn.
  let shelfFadeFrame = 0;
  const syncShelfFade = (): void => {
    if (isPhoneDeckActive()) return;
    cancelAnimationFrame(shelfFadeFrame);
    shelfFadeFrame = requestAnimationFrame(() => {
      slideRailWindowForScroll();
      const scrolled = refs.cards.scrollLeft > 4;
      const edge = refs.cards.getBoundingClientRect().left;
      for (const card of refs.cards.querySelectorAll<HTMLElement>(".game-card")) {
        const left = scrolled ? card.getBoundingClientRect().left - edge : SHELF_FADE_PX;
        if (left >= SHELF_FADE_PX || card.getBoundingClientRect().right < edge) {
          if (card.style.maskImage) {
            card.style.removeProperty("mask-image");
            card.style.removeProperty("-webkit-mask-image");
          }
          continue;
        }
        const mask = `linear-gradient(to right, transparent ${(-left).toFixed(1)}px, #000 ${(SHELF_FADE_PX - left).toFixed(1)}px)`;
        card.style.setProperty("mask-image", mask);
        card.style.setProperty("-webkit-mask-image", mask);
      }
    });
  };
  refs.cards.addEventListener("scroll", syncShelfFade, { passive: true });
  const syncPhoneDeckLayout = (): void => {
    if (isPhoneDeckActive()) {
      renderCards();
      return;
    }
    const allVisible = visibleGames();
    const globalSelected = Math.max(0, allVisible.findIndex((game) => game.id === state.selectedId));
    phoneDeck.sync({
      windowStart: railWindowStart,
      totalCount: allVisible.length,
      selectedIndex: globalSelected,
    });
  };
  if (typeof MutationObserver !== "undefined") {
    new MutationObserver(syncPhoneDeckLayout).observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-device"],
    });
  }
  if (typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => {
      if (isPhoneDeckActive()) syncPhoneDeckLayout();
    }).observe(refs.cards);
  }

  refs.cards.addEventListener(NAV_STEP_EVENT, (event) => {
    event.preventDefault();
    moveSelection((event as CustomEvent<NavStepDetail>).detail.delta);
  });
  refs.playButton.addEventListener("click", () => {
    // `aria-disabled` leaves the button focusable so the arrow keys can reach
    // it from the rail below; pressing it stays as quiet as the `disabled`
    // attribute used to make it.
    if (refs.playButton.getAttribute("aria-disabled") === "true") return;
    if (!refs.playLaunchMenu.hidden) {
      closeLaunchMenu();
      return;
    }
    const choices = launchChoicesFor(selectedGame());
    // One way to start it is not a question. Two is the player's to answer,
    // and the answer belongs beside the button that asked rather than over the
    // page: a game installed here and streamable from another machine is not
    // the same thing twice, and guessing which one they meant is the one thing
    // that cannot be undone once it has started.
    if (choices.length < 2) {
      // Named even when it is the only one: the card's own way of starting may
      // be a different, unusable one — a Windows-only game you stream has a
      // dead Steam launch first in its list — and saying nothing would pick it.
      void launchGame(undefined, choices[0]?.id);
      return;
    }
    for (const choice of choices) {
      const option = document.createElement("button");
      option.type = "button";
      option.className = "play-launch-option";
      option.role = "menuitem";
      option.dataset.launchOption = choice.id;
      option.textContent = choice.label;
      option.addEventListener("click", () => {
        closeLaunchMenu();
        void launchGame(undefined, choice.id);
      });
      refs.playLaunchMenu.append(option);
    }
    refs.playLaunchMenu.hidden = false;
    refs.playLaunchMenu.querySelector<HTMLButtonElement>("button")?.focus();
  });
  refs.launchFeedback.addEventListener("click", (event) => {
    const retry = (event.target as Element | null)?.closest<HTMLButtonElement>("[data-launch-action='retry']");
    const gameId = retry?.dataset.gameId;
    if (!gameId || state.launchFeedback?.gameId !== gameId) {
      return;
    }
    void retryWineGameInCompatibility(gameId);
  });

  refs.libraryMenuButton.addEventListener("click", () => {
    setLibraryMenuOpen(!state.libraryMenuOpen);
  });

  refs.libraryMenuButton.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setLibraryMenuOpen(true, "first");
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setLibraryMenuOpen(true, "last");
    } else if (event.key === "Escape" && state.libraryMenuOpen) {
      event.preventDefault();
      setLibraryMenuOpen(false, undefined, true);
    }
  });

  refs.libraryMenu.addEventListener("click", (event) => {
    const trigger = (event.target as Element | null)?.closest<HTMLButtonElement>("[data-library-action]");
    const action = trigger?.dataset.libraryAction;
    if (!trigger || !action) {
      return;
    }

    if (action === "add-source") {
      // "Add a new source" opens the existing library connection flow: the
      // Settings › Libraries page auto-expands the Steam account connect card.
      closeLibraryMenu();
      navigate({ page: "settings", section: "libraries", attachGameId: null });
    } else if (action === "plugins") {
      // A shortcut, not a flow: the menu is the hub for extending Orivo, and
      // this is one hop to where the extensions are managed.
      closeLibraryMenu();
      navigate({ page: "settings", section: "plugins", attachGameId: null });
    } else if (action === "local") {
      void importGame();
    } else if (action === "game-folder") {
      void chooseGameFolder();
    } else if (action === "winlator-folder") {
      void connectWinlatorExportFolder();
    } else if (action === "winlator-import") {
      void importWinlatorShortcuts();
    } else if (action === "console-folder") {
      // The slug names a menu row; the host refuses anything outside its own
      // closed set, so nothing here has to be trusted.
      void connectConsoleRomFolder(trigger.dataset.consoleEmulator ?? "");
    } else if (action === "console-import") {
      void importConsoleRoms();
    } else if (action === "console-dismiss") {
      closeLibraryMenu();
      state.consoleReview = null;
    } else if (action === "winlator-dismiss") {
      // Declining is not a refusal to see them again: the shortcuts stay in the
      // folder, and the same entry lists them next time.
      state.winlatorReview = null;
      closeLibraryMenu();
    }
  });

  refs.libraryMenu.addEventListener("keydown", (event) => {
    const target = event.target;
    // The profile card heads the menu but is not one of its items: the shell's
    // own key handling stands aside for anything inside the menu, so the card
    // closes on Escape and hands Down to the first source here.
    if (target instanceof HTMLElement && target.closest(".library-source-menu__profile")) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setLibraryMenuOpen(false, undefined, true);
      } else if (event.key === "ArrowDown") {
        event.preventDefault();
        event.stopPropagation();
        focusLibraryMenuItem("first");
      }
      return;
    }
    if (!(target instanceof HTMLButtonElement)) {
      return;
    }

    const items = libraryMenuItems();
    const currentIndex = items.indexOf(target);
    if (currentIndex < 0) {
      return;
    }

    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setLibraryMenuOpen(false, undefined, true);
      return;
    }

    let nextIndex: number | null = null;
    if (event.key === "ArrowDown") {
      nextIndex = (currentIndex + 1) % items.length;
    } else if (event.key === "ArrowUp") {
      nextIndex = (currentIndex - 1 + items.length) % items.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = items.length - 1;
    } else if (event.key === "Tab") {
      closeLibraryMenu();
      return;
    }

    if (nextIndex !== null) {
      event.preventDefault();
      event.stopPropagation();
      items[nextIndex]?.focus();
    }
  });

  refs.wineSettingsPanel.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const button = target?.closest<HTMLButtonElement>("[data-wine-action]");
    const action = button?.dataset.wineAction;
    if (!action) {
      return;
    }
    if (action === "install-dxvk-macos") {
      const profileId = button?.dataset.profileId;
      if (profileId) {
        void installDxvkMacosForProfile(profileId);
      }
    } else if (action === "use-wine-3d") {
      const profileId = button?.dataset.profileId;
      if (profileId) {
        void useWine3dForProfile(profileId);
      }
    } else if (action === "toggle-wine-profile") {
      const profileId = button?.dataset.profileId;
      const enabled = button?.dataset.enabled === "true";
      if (profileId) {
        void setWineProfileEnabled(profileId, enabled);
      }
    } else if (action === "delete-wine-profile") {
      const profileId = button?.dataset.profileId;
      if (profileId) {
        state.wineSettings.pendingDeleteProfileId = profileId;
        renderWineSettingsPanel();
      }
    } else if (action === "cancel-delete-wine-profile") {
      state.wineSettings.pendingDeleteProfileId = "";
      renderWineSettingsPanel();
    } else if (action === "confirm-delete-wine-profile") {
      const profileId = button?.dataset.profileId;
      if (profileId) {
        void deleteWineProfile(profileId);
      }
    }
  });

  // Steam's row and the panel it expands share one card, so the listener
  // sits on the card rather than on the panel.
  const storeFoldersPanel = document.querySelector<HTMLElement>("#store-folders-panel");
  const loadStoreFolders = async (): Promise<void> => {
    if (!storeFoldersPanel || !isTauriRuntime()) return;
    renderStoreFolders(storeFoldersPanel, await loadStoreFolderAccess());
  };
  root.querySelector<HTMLElement>("#game-folders-card")?.addEventListener("click", (event) => {
    const action = (event.target as Element | null)?.closest<HTMLButtonElement>("[data-game-folder-action]")
      ?.dataset.gameFolderAction;
    if (action === "add") {
      void chooseGameFolder();
    } else if (action === "manage") {
      const inline = root.querySelector<HTMLElement>("#game-folders-inline");
      if (inline) inline.hidden = !inline.hidden;
      renderGameFoldersCard();
    }
  });
  refs.gameFoldersPanel.addEventListener("click", (event) => {
    const button = (event.target as Element | null)?.closest<HTMLButtonElement>("[data-game-folder-action]");
    const action = button?.dataset.gameFolderAction;
    if (!button || !action) return;
    if (action === "add") void chooseGameFolder();
    else if (action === "rescan" && button.dataset.folderId) rescanGameFolder(button.dataset.folderId);
    else if (action === "remove" && button.dataset.folderId) void removeGameFolder(button.dataset.folderId);
  });

  storeFoldersPanel?.addEventListener("click", (event) => {
    const store = (event.target as Element | null)?.closest<HTMLButtonElement>(
      "[data-store-folder-grant]",
    )?.dataset.storeFolderGrant;
    if (store !== "steam" && store !== "epic") return;
    void grantStoreFolder(store).then(
      (access) => {
        renderStoreFolders(storeFoldersPanel, access);
        if (access[store]) void resyncEveryLibrary();
      },
      (error) => showToast(messageFromError(error, t("app.storeFolders.failed"))),
    );
  });

  refs.sourceAccountsPanel.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const action = target?.closest<HTMLButtonElement>("[data-steam-row-action]")?.dataset.steamRowAction;
    if (!action) return;

    if (action === "connect" || action === "manage") {
      setSteamAccountPanelOpen(!(state.steamAccount.open && action === "manage"));
    } else if (action === "sync") {
      void syncSteamAccountLibrary();
    } else if (action === "disconnect") {
      void disconnectSteamAccount();
    }
  });

  refs.steamAccountPanel.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const action = target?.closest<HTMLButtonElement>("[data-steam-account-action]")?.dataset.steamAccountAction;
    if (!action) {
      return;
    }

    if (action === "connect-qr") {
      void startSteamQrLogin();
    } else if (action === "connect") {
      void startSteamWebLogin();
    } else if (action === "cancel-qr") {
      state.steamAccount.qrChallengeUrl = "";
      if (isTauriRuntime()) {
        void invoke("cancel_steam_qr_login").catch(() => {
          state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
          renderSteamAccountPanel();
        });
      }
    } else if (action === "cancel-wait") {
      if (isTauriRuntime()) {
        void invoke("cancel_steam_web_login").catch(() => {
          state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
          renderSteamAccountPanel();
        });
      }
    } else if (action === "complete-login") {
      if (isTauriRuntime()) {
        void invoke("complete_steam_web_login").catch((error) => {
          state.steamAccount.notice = messageFromError(error, t("app.steam.checkFailed"));
          state.steamAccount.noticeTone = "error";
          renderSteamAccountPanel();
        });
      }
    } else if (action === "api-key") {
      state.steamAccount.phase = "api-key";
      state.steamAccount.notice = "";
      renderSteamAccountPanel();
      focusSteamAccountPanel();
    } else if (action === "back") {
      state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
      state.steamAccount.notice = "";
      renderSteamAccountPanel();
    } else if (action === "sync") {
      void syncSteamAccountLibrary();
    } else if (action === "disconnect") {
      void disconnectSteamAccount();
    }
  });

  refs.sourceAccountsPanel.addEventListener("click", (event) => {
    const trigger = (event.target as Element | null)?.closest<HTMLButtonElement>(
      "[data-source-action]",
    );
    const action = trigger?.dataset.sourceAction;
    if (!trigger || !action) {
      return;
    }
    if (action === "refresh") {
      void refreshSourceAccounts();
      return;
    }
    const provider = trigger.dataset.sourceProvider ?? "";
    if (!isConnectedSource(provider)) {
      return;
    }

    if (action === "connect") {
      void connectSourceAccount(provider);
    } else if (action === "sync") {
      void syncSourceLibrary(provider);
    } else if (action === "cancel") {
      void cancelSourceLogin(provider);
    } else if (action === "disconnect") {
      state.sourceAccounts.pendingDisconnect = provider;
      setSourceNotice(provider, "");
      renderSourceAccountsPanel();
    } else if (action === "disconnect-keep") {
      void disconnectSourceAccount(provider, false);
    } else if (action === "disconnect-forget") {
      void disconnectSourceAccount(provider, true);
    } else if (action === "disconnect-cancel") {
      state.sourceAccounts.pendingDisconnect = null;
      renderSourceAccountsPanel();
    }
  });

  refs.steamAccountPanel.addEventListener("submit", (event) => {
    const form = event.target;
    if (!(form instanceof HTMLFormElement) || form.dataset.steamAccountForm !== "api-key") {
      return;
    }
    event.preventDefault();
    const steamId = form.querySelector<HTMLInputElement>("input[name='steam-id']")?.value ?? "";
    const apiKey = form.querySelector<HTMLInputElement>("input[name='steam-api-key']")?.value ?? "";
    state.steamAccount.apiKeySteamId = steamId.trim();
    void connectSteamWithApiKey(steamId, apiKey);
  });

  if (isTauriRuntime()) {
    void listen<SteamQrChallengeEvent>(STEAM_QR_CHALLENGE_EVENT, (event) => {
      if (state.steamAccount.phase !== "qr") {
        return;
      }
      const nextUrl = typeof event.payload?.challengeUrl === "string" ? event.payload.challengeUrl : "";
      if (nextUrl && nextUrl !== state.steamAccount.qrChallengeUrl) {
        state.steamAccount.qrChallengeUrl = nextUrl;
        renderSteamAccountPanel();
      }
    });
    void listen<SteamAccountConnectedEvent>(STEAM_ACCOUNT_CONNECTED_EVENT, (event) => {
      const steamId = typeof event.payload?.steamId === "string" ? event.payload.steamId : "";
      const rawMethod = typeof event.payload?.method === "string" ? event.payload.method : "web";
      const method: SteamAccountStatus["method"] =
        rawMethod === "qr" || rawMethod === "web" || rawMethod === "api_key" ? rawMethod : "web";
      const sessionOnly = event.payload?.persistedInKeychain === false;
      state.steamAccount.open = true;
      state.steamAccount.qrChallengeUrl = "";
      state.steamAccount.status = { connected: true, steamId, method, personaName: "" };
      // Let `syncSteamAccountLibrary` own the in-flight state. Setting this to
      // `syncing` here would make its guard treat the fresh login as an
      // existing sync and leave the panel waiting forever.
      state.steamAccount.phase = "connected";
      state.steamAccount.notice = "";
      renderSteamAccountPanel();
      // The status report carries the persona name the row wants; read it once
      // the sync has released the panel, or a slow status would clear the
      // "Syncing…" state underneath it.
      void syncSteamAccountLibrary()
        .then(() => {
          if (sessionOnly) {
            showToast(t("app.steam.sessionOnlyNotice"));
          }
        })
        .finally(() => void refreshSteamAccountStatus());
    });
    void listen(STEAM_ACCOUNT_LOGIN_CANCELLED_EVENT, () => {
      if (state.steamAccount.phase !== "connecting" && state.steamAccount.phase !== "qr") {
        return;
      }
      state.steamAccount.qrChallengeUrl = "";
      state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
      state.steamAccount.notice = t("app.steam.cancelled");
      state.steamAccount.noticeTone = "info";
      renderSteamAccountPanel();
    });
    void listen<string>(STEAM_ACCOUNT_LOGIN_FAILED_EVENT, (event) => {
      state.steamAccount.qrChallengeUrl = "";
      state.steamAccount.phase = state.steamAccount.status?.connected ? "connected" : "disconnected";
      state.steamAccount.notice = messageFromError(event.payload, t("app.steam.signInSaveFailed"));
      state.steamAccount.noticeTone = "error";
      renderSteamAccountPanel();
    });
    void listen(STEAM_ACCOUNT_LOGIN_PENDING_EVENT, () => {
      if (state.steamAccount.phase !== "connecting") {
        return;
      }
      state.steamAccount.notice = t("app.steam.notComplete");
      state.steamAccount.noticeTone = "info";
      renderSteamAccountPanel();
    });
    // The connected-store commands already resolve with their own outcome, so
    // these listeners exist for the paths the awaiting caller cannot see: a
    // sibling source that the same sign-in connected, and a window the user
    // closed or that failed while the panel was on another settings section.
    void listen<{ provider?: string; accountLabel?: string }>(
      SOURCE_ACCOUNT_CONNECTED_EVENT,
      (event) => {
        const provider = event.payload?.provider ?? "";
        if (!isConnectedSource(provider)) return;
        void refreshSourceAccounts();
      },
    );
    void listen<{ provider?: string }>(SOURCE_ACCOUNT_LOGIN_CANCELLED_EVENT, (event) => {
      const provider = event.payload?.provider ?? "";
      if (!isConnectedSource(provider) || !state.sourceAccounts.busy.has(provider)) return;
      setSourceNotice(
        provider,
        t("app.source.signInCancelled", { name: connectedSourceDescriptor(provider).label }),
        "info",
      );
      renderSourceAccountsPanel();
    });
    void listen<{ provider?: string; message?: string }>(
      SOURCE_ACCOUNT_LOGIN_FAILED_EVENT,
      (event) => {
        const provider = event.payload?.provider ?? "";
        if (!isConnectedSource(provider)) return;
        setSourceNotice(
          provider,
          messageFromError(
            event.payload?.message,
            t("app.source.signInSaveFailed", { name: connectedSourceDescriptor(provider).label }),
          ),
          "error",
        );
        renderSourceAccountsPanel();
      },
    );
    // The host scans the games folder in the background; a scan that found new
    // games says so here, and the library is pulled again to show them.
    // A scan the player asked for is answered even when it found nothing, so
    // choosing a folder never ends in silence.
    void listen<unknown>(GAME_FOLDER_SCANNED_EVENT, (event) => {
      const scan = readGameFolderScan(event.payload);
      if (
        scan.added > 0 ||
        scan.repointed + scan.hidden > 0 ||
        scan.relocated.length > 0 ||
        scan.missingChanged
      ) {
        void refreshLibrary();
      }
      if (scan.added > 0) fetchArtworkFor(scan.addedIds);
      const message = gameFolderScanMessage(scan);
      if (message) showToast(message);
      if (scan.requested) void loadGameFolders();
    });
    void listen<null>(GAME_PLAY_RECORDED_EVENT, () => {
      void refreshLibrary();
    });
    // Artwork for freshly imported cards arrives one game at a time. Each find
    // pulls the library again — batched, since four lookups run at once — so
    // the pictures come in as they are found rather than all at the end.
    void listen<unknown>(GAME_ARTWORK_PROGRESS_EVENT, (event) => {
      const progress = readArtworkProgress(event.payload);
      if (!progress) return;
      // The opening event names the whole batch; later ones only shrink it.
      if (progress.pending.length > artworkBatchSize || artworkPending.size === 0) {
        artworkBatchSize = progress.pending.length;
      }
      artworkPending.clear();
      for (const id of progress.pending) artworkPending.add(id);
      renderArtworkProgress();
      if (progress.found || progress.pending.length === 0) {
        window.clearTimeout(artworkRefreshTimer);
        artworkRefreshTimer = window.setTimeout(() => void refreshLibrary(), 450);
      }
      if (currentRoute.page === "library") renderCards();
      const selected = selectedGame();
      refs.heroGround.classList.toggle("is-art-pending", artworkPending.has(selected.id));
    });
    void listen<unknown>(SOURCE_LIBRARY_SYNCED_EVENT, (event) => {
      const result = normaliseSourceSyncResult(event.payload);
      if (!result) return;
      state.sourceAccounts.lastSync.set(result.provider, result);
      renderSourceAccountsPanel();
    });
    // The background pass runs after the first paint and imports nothing: it
    // says what is waiting, and the user decides. Nothing is refreshed here
    // because nothing changed.
    void listen<unknown>(WINLATOR_SHORTCUTS_WAITING_EVENT, (event) => {
      const waiting = winlatorWaitingToast(event.payload);
      if (waiting) showToast(waiting);
    });
    void listen<WineLaunchStatusEvent>(WINE_LAUNCH_STATUS_EVENT, (event) => {
      const payload = event.payload;
      if (
        !payload ||
        typeof payload.gameId !== "string" ||
        (payload.phase !== "preparing" &&
          payload.phase !== "started" &&
          payload.phase !== "failed" &&
          payload.phase !== "ended") ||
        typeof payload.message !== "string" ||
        !state.games.some((game) => game.id === payload.gameId && game.source === "wine")
      ) {
        return;
      }
      // The game's process ended: the "running" line has nothing left to say.
      if (payload.phase === "ended") {
        if (state.launchFeedback?.gameId === payload.gameId) {
          state.launchFeedback = null;
          renderLaunchFeedback();
        }
        return;
      }
      const title = state.games.find((game) => game.id === payload.gameId)?.title ?? t("app.launch.theGame");
      state.launchFeedback = {
        gameId: payload.gameId,
        phase: payload.phase === "preparing" ? "launching" : payload.phase,
        message: payload.phase === "started" ? t("app.launch.running", { title }) : payload.message,
      };
      renderLaunchFeedback();
      if (payload.phase === "failed") {
        // Wine gave up after the launch was accepted. If the splash is still
        // waiting for the game, it stops, so the failure and its Retry are on
        // screen rather than behind a game that is never coming.
        launchSplash.failed(payload.gameId);
        showToast(payload.message);
      }
    });
    // A phone downloads an Epic game itself, in the background. The card
    // follows the percentage on its own; how the download ended is said once,
    // and the library is re-read so Play appears the moment it can.
    void listen<{ state?: string; message?: string }>(EPIC_INSTALL_STATUS_EVENT, (event) => {
      const payload = event.payload;
      if (!payload || typeof payload.message !== "string" || !payload.message) return;
      if (payload.state === "installing") {
        // A download started from the detail page must immediately show up on
        // the Library and start its background progress watch.
        void refreshLibrary();
        return;
      }
      if (payload.state !== "installed" && payload.state !== "failed" && payload.state !== "cancelled") return;
      showToast(payload.message);
      void refreshLibrary();
    });
    void listen<{ state?: string; message?: string }>(STEAM_INSTALL_STATUS_EVENT, (event) => {
      const payload = event.payload;
      if (!payload || typeof payload.message !== "string" || !payload.message) return;
      if (payload.state === "installing") {
        void refreshLibrary();
        return;
      }
      if (payload.state !== "installed" && payload.state !== "failed" && payload.state !== "cancelled") return;
      showToast(payload.message);
      void refreshLibrary();
    });
    // Quiky installs project into the Library the moment they start and stream
    // live percentages here so the hero bar and card meter stay in step.
    void listen<QuikyProgress>(QUIKY_PROGRESS_EVENT, (event) => {
      const payload = event.payload;
      if (!payload || typeof payload.slug !== "string") return;
      const targetId = payload.gameId || `quiky:${payload.slug}`;
      if (
        payload.phase === "queued" ||
        payload.phase === "downloading" ||
        payload.phase === "extracting"
      ) {
        const existing = state.games.find((game) => game.id === targetId);
        if (!existing) {
          void refreshLibrary();
          return;
        }
        const percent = Number.isFinite(payload.percent)
          ? Math.min(100, Math.max(0, Math.round(payload.percent)))
          : (existing.installPercent ?? 0);
        const nextMeta = payload.message || existing.metadata;
        if (
          existing.installState !== "installing" ||
          existing.installPercent !== percent ||
          existing.metadata !== nextMeta
        ) {
          existing.installState = "installing";
          existing.installPercent = percent;
          existing.metadata = nextMeta;
          renderSelection();
        }
        return;
      }
      if (
        payload.phase === "installed" ||
        payload.phase === "failed" ||
        payload.phase === "cancelled"
      ) {
        if (payload.message) showToast(payload.message);
        void refreshLibrary();
      }
    });
  }

  const loadAboutVersions = async (request = settingsRequest): Promise<void> => {
    const appVersion = root.querySelector<HTMLElement>("#about-app-version");
    if (!isTauriRuntime()) {
      // The preview names the version of the checkout it was built from,
      // which the markup already carries.
      renderUpdatePanel();
      return;
    }
    try {
      const app = await getVersion();
      if (request !== settingsRequest) return;
      if (appVersion) appVersion.textContent = app;
      // The updater copy names the running version, so it is refreshed with the
      // rest of the About metadata rather than read separately.
      state.update = { ...state.update, currentVersion: app };
      renderUpdatePanel();
    } catch {
      // Version metadata is informational. A missing value must never keep the
      // About section from rendering its attributions.
    }
  };

  // ---------------------------------------------------------------------------
  // Shell: one topbar, one router, one host per page.
  // ---------------------------------------------------------------------------

  type NavPage = "library" | "store" | "me" | "settings";

  const navPageForRoute = (route: AppRoute): NavPage => {
    if (route.page === "store") return "store";
    if (route.page === "me") return "me";
    if (route.page === "settings") return "settings";
    if (route.page === "game") return route.from === "store" ? "store" : "library";
    return "library";
  };

  const syncTopbarSearch = (route: AppRoute): void => {
    // The topbar is visually identical on every page — the search is never
    // blanked out, because a 352px hole mid-bar reads as a broken layout. Only
    // what the field searches changes.
    if (route.page === "store") {
      refs.search.placeholder = t("app.search.storePlaceholder");
      refs.search.setAttribute("aria-label", t("app.search.storeAria"));
      if (document.activeElement !== refs.search) refs.search.value = route.query;
      return;
    }
    if (route.page === "settings") {
      refs.search.placeholder = t("app.search.settingsPlaceholder");
      refs.search.setAttribute("aria-label", t("app.search.settingsAria"));
      if (refs.search.value !== state.settingsSearch) refs.search.value = state.settingsSearch;
      return;
    }
    // Library, game detail, and not-found all search the library. From a page
    // that cannot show the results, Enter takes the query to the Library.
    refs.search.placeholder = t("app.search.gamesPlaceholder");
    refs.search.setAttribute("aria-label", t("app.search.gamesAria"));
    if (refs.search.value !== state.query) refs.search.value = state.query;
  };

  /**
   * Beta surfaces are hidden, not disabled: the nav link goes away and the route
   * stops being reachable, but the page and its data are untouched. A user who
   * is on Me when the switch goes off is walked back to the Library rather than
   * left on a page that no longer has a way back to it.
   */
  const applyBetaFeatures = (): void => {
    const beta = state.preferences.betaFeatures;
    // Debug-only controls (plugin logs, rollbacks, install from file) are
    // styled away unless Beta features are on.
    document.documentElement.toggleAttribute("data-beta", beta);
    for (const link of refs.navLinks) {
      if (link.dataset.navPage === "me") link.hidden = !beta;
    }
    if (!beta && currentRoute.page === "me") navigate({ page: "library" }, { replace: true });
    placeNavIndicator();
  };

  /**
   * One plate under the current page's link, slid from link to link rather
   * than switched off on one and on at the next, so changing page reads as
   * moving along the bar. Every link is the same size, so where the plate is
   * going is known when it leaves and a CSS transition carries it
   * (`.nav-indicator.is-moving`). The first placement, a resize, and reduced
   * motion are instant: a plate gliding in from nowhere on launch is noise.
   */
  let navPlacedOnce = false;
  const placeNavIndicator = (animate = true): void => {
    const active = refs.navLinks.find((link) => link.classList.contains("is-active") && !link.hidden);
    const indicator = refs.navIndicator;
    if (!active || active.offsetWidth === 0) {
      navPlacedOnce = false;
      indicator.classList.remove("is-placed", "is-moving");
      refs.primaryNav.classList.remove("has-indicator");
      return;
    }
    indicator.classList.toggle("is-moving", animate && navPlacedOnce);
    indicator.style.setProperty("--nav-x", `${active.offsetLeft}px`);
    indicator.style.setProperty("--nav-y", `${active.offsetTop}px`);
    indicator.style.setProperty("--nav-w", `${active.offsetWidth}px`);
    indicator.style.setProperty("--nav-h", `${active.offsetHeight}px`);
    indicator.classList.add("is-placed");
    refs.primaryNav.classList.add("has-indicator");
    navPlacedOnce = true;
  };
  if (typeof ResizeObserver !== "undefined") {
    // A window resized, or a link shown or hidden: the plate snaps.
    new ResizeObserver(() => placeNavIndicator(false)).observe(refs.primaryNav);
  }

  /**
   * The Store, the game page and Me float the topbar over their own art with
   * no scrim. On a desktop window the Store and the game page fit their frame,
   * so nothing passes under it; the compact layout gives that frame up for a
   * scroll, and their copy then ran straight through the navigation. The bar
   * says when its page has content under it, and the compact block in
   * styles.css brings the scrim back for exactly that; at rest the art still
   * reaches the top edge.
   */
  const scrollHostFor = (page: AppRoute["page"]): HTMLElement | null => {
    if (page === "store") return refs.storePage;
    if (page === "game") return refs.gamePage;
    if (page === "me") return refs.mePage;
    return null;
  };

  const syncTopbarScrolled = (route: AppRoute = currentRoute): void => {
    const host = scrollHostFor(route.page);
    refs.topbar.classList.toggle("topbar--scrolled", host !== null && host.scrollTop > 0);
  };

  for (const host of [refs.storePage, refs.gamePage, refs.mePage]) {
    host.addEventListener("scroll", () => syncTopbarScrolled(), { passive: true });
  }

  const syncTopbar = (route: AppRoute): void => {
    const current = navPageForRoute(route);
    // The Library and the Store are full-bleed heroes with their own top
    // gradient, so the topbar floats over them completely transparent. Every
    // other page scrolls content underneath the bar and needs an opaque,
    // blurred scrim or that content reads straight through it.
    refs.topbar.classList.toggle(
      "topbar--over-content",
      route.page !== "library" &&
        route.page !== "store" &&
        route.page !== "game" &&
        route.page !== "me",
    );
    // The Library shows its wallpaper at full strength with nothing over it, so
    // the navigation there earns its contrast from a text shadow rather than
    // from a band of darkness across the top of the artwork.
    refs.topbar.classList.toggle("topbar--over-art", route.page === "library");
    // Settings paints its own wash edge to edge, up under the bar: a near-black
    // scrim there would draw a line the wash does not have, so that page drops
    // the veil and keeps only the blur.
    refs.topbar.classList.toggle("topbar--over-wash", route.page === "settings");
    // On a phone the Game Detail page hides the topbar so "Back to Library"
    // moves into the top-left corner and the artwork opens up across the frame.
    refs.topbar.classList.toggle("topbar--game-detail", route.page === "game");
    syncTopbarScrolled(route);
    for (const link of refs.navLinks) {
      const active = link.dataset.navPage === current;
      link.classList.toggle("is-active", active);
      // The keys coming up into the bar land on the current page, never on a
      // link they last stood on: standing on a link opens its page.
      link.toggleAttribute("data-nav-selected", active);
      // Exactly one navigation link is ever marked as the current page.
      if (active) {
        link.setAttribute("aria-current", "page");
      } else {
        link.removeAttribute("aria-current");
      }
    }
    placeNavIndicator();
    syncTopbarSearch(route);
  };

  const libraryPage: AppPage = {
    mount() {
      // The Library scene is part of the shell markup, so there is nothing to
      // build here. Mount stays a no-op to keep hero images warm across visits.
    },
    activate(activation) {
      const restore = activation.restoreState;
      // The library query is not restored from page state: the topbar owns it
      // and outlives every navigation, so re-applying a snapshot here would
      // discard a query typed on another page on the way back.
      if (restore?.selectedGameId && state.games.some((game) => game.id === restore.selectedGameId)) {
        if (state.selectedId !== restore.selectedGameId) {
          state.selectedId = restore.selectedGameId;
          railFollowsSelection = true;
        }
      }
      renderSelection(true);
      if (!restore) return;
      // The rail is a horizontal scroller, so the restored offset is its
      // `scrollLeft`; `PageRestoreState` keeps a single scroll field.
      refs.cards.scrollLeft = restore.scrollTop;
      lastRailScrollLeft = refs.cards.scrollLeft;
      const focusKey = restore.focusKey;
      if (!focusKey) return;
      requestAnimationFrame(() => {
        if (!activation.isCurrent()) return;
        Array.from(refs.cards.querySelectorAll<HTMLButtonElement>(".game-card"))
          .find((card) => card.dataset.gameId === focusKey)
          ?.focus({ preventScroll: true });
      });
    },
    deactivate(): PageRestoreState | null {
      closeLibraryMenu();
      const focused = document.activeElement;
      const focusKey =
        focused instanceof HTMLElement && focused.classList.contains("game-card")
          ? focused.dataset.gameId ?? null
          : null;
      return {
        scrollTop: refs.cards.scrollLeft,
        focusKey,
        selectedGameId: state.selectedId,
      };
    },
  };

  const settingsPage: AppPage = {
    mount() {
      // Settings is a normal page rendered from the shell markup: no backdrop,
      // no focus trap, and no Escape-to-close.
    },
    activate(activation) {
      const route = activation.route;
      if (route.page !== "settings") return;
      // The sidebar belongs to the page, not to the section: it animates once,
      // on the way in, and stays still while the sections change beneath it.
      const enteringPage = !settingsPageActive;
      settingsPageActive = true;
      const request = ++settingsRequest;
      // A deep link that names a game (for example the game detail page's
      // "Configure Wine" action) opens the Wine runner detail directly, and a
      // notification can ask for a specific plugin's detail by name;
      // otherwise the Plugins section opens its plugin browser.
      state.pluginView =
        route.section === "plugins"
          ? route.attachGameId
            ? "wine"
            : pendingPluginView ?? "list"
          : "list";
      // Consumed whatever the section was: a request that missed its page is
      // stale, not pending.
      pendingPluginView = null;
      pluginsSectionShown = route.section === "plugins";
      renderSettingsRoute(route, enteringPage);
      if (route.section === "plugins") {
        renderPluginList();
        renderWineSettingsPanel();
      }
      void loadPreferences(request);

      if (route.section === "libraries") {
        void loadMoonlightStream();
        // Seeing the provider list is the whole point of the notice about
        // where prices come from, so arriving here retires it.
        const record = markLibrarySourcesVisited(state.notifications.record);
        if (record !== state.notifications.record) {
          state.notifications.record = record;
          persistNotifications();
        }
        // The connect panel stays collapsed — the row is what the page shows —
        // but its status still has to be read, or the row cannot say whether
        // Steam is connected.
        renderSteamSourceRow();
        renderGameFoldersCard();
        void refreshSteamAccountStatus();
        void refreshSourceAccounts();
        void loadProviderStatuses(request);
        void loadStoreFolders();
      } else if (state.steamAccount.open) {
        setSteamAccountPanelOpen(false);
      }
      if (route.section === "plugins") void refreshWineRunnerSettings();
      // The runners panel sits inline with the browser now, so its data is as
      // much a part of arriving here as the catalogue's: a profile that went
      // stale while Settings was closed must not render that way.
      if (route.section === "plugins") {
        // Cheap and always fresh: a background import or a plugin update can
        // change a profile's status between visits, so every visit re-reads it.
        void runnerManager.load(activation.signal);
      }
      // The catalogue is re-read on every visit: a plugin installed from the
      // file picker in a previous session has to show up without a restart.
      if (route.section === "plugins") {
        // A plugin can turn `degraded` while Settings is closed — during a
        // background import, say — so its health is worth a fresh read on
        // every visit too, not only when the installed id set has changed.
        pluginHealthIdsKey = "";
        void pluginManager.load(activation.signal).then(() => {
          // The panel renders from the cached catalogue; this second step is
          // what notices a newly downloadable plugin on its own — Moonlight /
          // Sunshine the day its version is published — without the user
          // pressing "Check for updates". It never rejects: an unreachable
          // registry keeps the cache it already had.
          void pluginManager.refreshCatalog();
        });
      }
      if (route.section === "data") void loadDataUsage(request);
      if (route.section === "about") void loadAboutVersions(request);
      if (route.section === "plugins") void loadWallpaperCredentials(request);
      if (route.section === "plugins") void loadPluginCardFacts(activation.signal);
      if (activation.restoreState) refs.settingsPage.scrollTop = activation.restoreState.scrollTop;
    },
    deactivate(): PageRestoreState | null {
      settingsPageActive = false;
      settingsRequest += 1;
      const scrollTop = refs.settingsPage.scrollTop;
      state.pluginView = "list";
      pluginsSectionShown = false;
      state.wineSettings.pendingDeleteProfileId = "";
      // Closing through the setter is what cancels an in-flight Steam web
      // login; assigning `open` directly orphans the `steam-auth` window.
      setSteamAccountPanelOpen(false);
      return { scrollTop, focusKey: null };
    },
  };

  const notFoundPage: AppPage = {
    mount() {
      // The not-found page is static shell markup with a single way back.
    },
    activate(activation) {
      const route = activation.route;
      refs.notFoundDetail.textContent =
        route.page === "not-found" ? t("app.notFound.detail", { path: route.path }) : "";
      requestAnimationFrame(() => {
        if (!activation.isCurrent()) return;
        refs.notFoundPage
          .querySelector<HTMLButtonElement>("[data-app-action='go-library']")
          ?.focus();
      });
    },
    deactivate(): PageRestoreState | null {
      return null;
    },
  };

  // The Store, the game page and Me are loaded on demand. Each one carries its
  // own stylesheet and — for the Store — the whole generated catalogue, and the
  // first screen is the Library, which needs none of it.
  const storePage: AppPageSource =
    options.storePage ??
    (async () => {
      const { createStorePage } = await import("./store-page");
      return createStorePage({ navigate: (route) => navigate(route) });
    });
  const gameDetailPage: AppPageSource =
    options.gameDetailPage ??
    (async () => {
      const { createGameDetailPage } = await import("./game-detail-page");
      return createGameDetailPage({
        navigate: (route) => navigate(route),
        autoplayTrailers: () => !state.preferences.trailerAutoplayOff,
        trailerSound: () => !state.preferences.trailerMuted,
        // A deep link opened without history still has somewhere to go back to.
        back: () => router.back({ page: "library" }),
        play: (gameId) => {
          const game = state.games.find((candidate) => candidate.id === gameId);
          const choices = game ? launchChoicesFor(game) : [];
          // Name the only launchable option explicitly: a Windows-only game
          // streamed via an alternate target has a dead store launch first.
          void launchGame(gameId, choices.length === 1 ? choices[0].id : undefined);
        },
        locate: async (gameId) => {
          const game = state.games.find((candidate) => candidate.id === gameId);
          return game ? locateGame(game) : false;
        },
        // Home art, a refetched cover or a removed game changed the catalog; pull
        // the library again so its cards and hero reflect it on the way back.
        onLibraryChanged: () => {
          void refreshLibrary();
        },
        // Artwork saves outlive the page; this reports one that ended after it.
        notify: (message) => showToast(message),
        // Debug overlay: when the Settings toggle is on, the detail page fills in
        // sample achievements, friends and activity for games that ship none.
        sampleSocialEnabled: () => state.preferences.debugSampleSocial,
        // On iOS, Install asks where the game can be got rather than starting a
        // download; the page offers the answer beside its own button.
        storeChoices: () => (platformFeatures.storeChoices ? storeChoices : null),
        // A GOG or Epic game's Install has an answer there only while Playport
        // is installed to take it.
        playportInstalled: () => playportInstalled,
        appStoreVersions: () => platformFeatures.appStoreVersions,
        epicPcInstall: () => (platformFeatures.epicSelfDownload ? epicPcInstall : null),
        steamPcInstall: () => (platformFeatures.steamWindowsMacos ? steamPcInstall : null),
        emulator: isTauriRuntime()
          ? {
              get: (gameId) => invoke("game_emulator", { gameId }),
              set: (gameId, emulator) => invoke("set_game_emulator", { gameId, emulator }),
              chooseRom: (gameId, clear) => invoke("choose_game_rom", { gameId, clear }),
            }
          : undefined,
      });
    });

  const mePage: AppPageSource =
    options.mePage ??
    (async () => {
      const { createMePage } = await import("./me-page");
      return createMePage();
    });

  const pageHosts: Record<AppRoute["page"], PageLifecycleHost> = {
    library: new PageLifecycleHost(refs.libraryPage, libraryPage),
    store: new PageLifecycleHost(refs.storePage, storePage),
    me: new PageLifecycleHost(refs.mePage, mePage),
    game: new PageLifecycleHost(refs.gamePage, gameDetailPage),
    settings: new PageLifecycleHost(refs.settingsPage, settingsPage),
    "not-found": new PageLifecycleHost(refs.notFoundPage, notFoundPage),
  };
  const restoreStates = new Map<AppRoute["page"], PageRestoreState | null>();
  let activePage: AppRoute["page"] | null = null;

  const dispatchRoute = (route: AppRoute): void => {
    currentRoute = route;
    syncTopbar(route);

    const leaving = activePage !== null && activePage !== route.page;
    if (leaving && activePage) {
      restoreStates.set(activePage, pageHosts[activePage].deactivate());
    }
    const returning = activePage !== route.page;
    activePage = route.page;
    const restore = returning ? restoreStates.get(route.page) ?? null : null;
    void pageHosts[route.page].activate(route, restore).catch((error: unknown) => {
      showToast(messageFromError(error, t("app.page.openFailed")));
    });
  };

  for (const link of refs.navLinks) {
    // On a console a tab is open the moment it is reached. The keys and the
    // pad walking the bar change page as they go, with no second press to
    // confirm; the pointer still clicks.
    link.addEventListener("focus", () => {
      const mode = document.body.dataset.inputMode;
      if ((mode === "keyboard" || mode === "gamepad") && !link.classList.contains("is-active")) link.click();
    });
    link.addEventListener("click", () => {
      const page = link.dataset.navPage;
      if (page === "library") {
        closeLibraryMenu();
        navigate({ page: "library" });
        return;
      }
      if (page) navigateTopLevelPage(page);
    });
  }

  refs.browseMode.addEventListener("click", () => cycleSort());
  refs.rageToggle.addEventListener("click", () => setRageMode(!state.browse.rage));

  refs.notFoundPage.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    if (target?.closest("[data-app-action='go-library']")) {
      navigate({ page: "library" }, { replace: true });
    }
  });

  refs.settingsPage.addEventListener("click", (event) => {
    const target = event.target as Element | null;

    const pluginId = target?.closest<HTMLButtonElement>("[data-plugin-open]")?.dataset.pluginOpen;
    if (
      pluginId === "wine" ||
      pluginId === "nxnative" ||
      pluginId === "dlss5" ||
      pluginId === "switch-emulator" ||
      pluginId === "dolphin" ||
      pluginId === "wallpaper-searcher" ||
      pluginId === "game-streaming" ||
      pluginId?.startsWith(MANAGED_PLUGIN_VIEW)
    ) {
      openPluginDetail(pluginId as PluginView);
      return;
    }
    if (pluginId === "winlator") {
      // Winlator's setup is its export folder, which lives with the libraries.
      navigate({ page: "settings", section: "libraries", attachGameId: null });
      return;
    }
    if (target?.closest("[data-plugin-back]")) {
      state.pluginView = "list";
      renderPluginList();
      renderWineSettingsPanel();
      return;
    }
    const installId = target?.closest<HTMLButtonElement>("[data-plugin-install]")?.dataset
      .pluginInstall;
    if (installId) {
      // The controller notifies on every phase, and `onChange` repaints the
      // row: nothing here waits for the install to finish.
      void pluginManager.installFromRegistry(installId).then(() => {
        // Installing the streaming plugin is the first step of using it, so the
        // person lands on its setup instead of a row that now says "Installed"
        // and a question of what comes next. Only if they are still looking at
        // the plugin list: someone who has moved on is not pulled back.
        const installed = pluginManager
          .catalog()
          .installed.some((plugin) => plugin.id === installId);
        if (
          installId === GAMESTREAM_PLUGIN_ID &&
          installed &&
          settingsPageActive &&
          state.pluginView === "list" &&
          platformFeatures.localRunners
        ) {
          openPluginDetail("game-streaming");
        }
      });
      return;
    }
    const uninstallId = target?.closest<HTMLButtonElement>("[data-plugin-uninstall]")?.dataset
      .pluginUninstall;
    if (uninstallId) {
      void uninstallPlugin(uninstallId);
      return;
    }
    if (target?.closest("[data-plugin-install-file]")) {
      void installPluginFromFile();
      return;
    }
    if (target?.closest("[data-plugin-refresh-registry]")) {
      void pluginManager.refreshCatalog();
      return;
    }
    if (target?.closest("[data-plugin-check-tools]")) {
      void refreshQuikyPluginStatus();
      void refreshQuikyLogs();
      return;
    }
    if (target?.closest("[data-plugin-refresh-logs]")) {
      void refreshQuikyLogs();
      return;
    }
    const installTool = target?.closest<HTMLButtonElement>("[data-plugin-install-tool]")?.dataset
      .pluginInstallTool;
    if (installTool === "innoextract" || installTool === "aria2") {
      void installQuikyTool(installTool);
      return;
    }
    const resumeId = target?.closest<HTMLButtonElement>("[data-plugin-resume]")?.dataset.pluginResume;
    if (resumeId) {
      void resumeInstalledPlugin(resumeId);
      return;
    }
    const updateId = target?.closest<HTMLButtonElement>("[data-plugin-update]")?.dataset.pluginUpdate;
    if (updateId) {
      updateInstalledPlugin(updateId);
      return;
    }
    const rollbackId = target?.closest<HTMLButtonElement>("[data-plugin-rollback]")?.dataset
      .pluginRollback;
    if (rollbackId) {
      void rollbackInstalledPlugin(rollbackId);
      return;
    }
    const autoUpdates = target?.closest<HTMLButtonElement>("[data-plugin-auto-updates]")?.dataset
      .pluginAutoUpdates;
    if (autoUpdates) {
      // The controller repaints the menu with the host's own value either way;
      // this only needs to say why it did not stick.
      void pluginManager.setAutomaticUpdates(autoUpdates === "on").catch((error) => {
        showToast(pluginErrorMessage(error));
      });
      return;
    }
    const logId = target?.closest<HTMLButtonElement>("[data-plugin-log]")?.dataset.pluginLog;
    if (logId) {
      void togglePluginLog(logId);
      return;
    }

    const section = target?.closest<HTMLButtonElement>("[data-settings-section]")?.dataset
      .settingsSection;
    if (section) {
      navigate({
        page: "settings",
        section: section as SettingsSection,
        attachGameId: null,
      });
      return;
    }

    // A segment already lit is not a change: pressing it again saves nothing
    // and, for the language, does not reload the page.
    const segment = segmentChoice(target);
    if (segment && target?.closest("[aria-pressed='true']") === null) {
      if (segment.preference === "startPage") {
        void savePreferences({ startPage: segment.value as StartPage });
      } else if (segment.preference === "language") {
        void savePreferences({ language: segment.value as LanguagePreference });
      } else if (segment.preference === "onGameStart") {
        void savePreferences({ onGameStart: segment.value as GameStartAction });
      } else if (segment.preference === "motion") {
        void savePreferences({ motion: segment.value as MotionPreference });
      } else if (segment.preference === "streamAnimation") {
        void savePreferences({ streamAnimation: segment.value as StreamAnimation });
      } else if (segment.preference === "deckSide") {
        void savePreferences({ deckSide: segment.value as DeckSide });
      }
      return;
    }

    const action = target?.closest<HTMLButtonElement>("[data-settings-action]")?.dataset
      .settingsAction;
    if (action === "reset-preferences") {
      void savePreferences({ reset: true });
    } else if (action === "open-data-folder" && platformFeatures.showsDataFolder) {
      void openDataFolder();
    } else if (action === "clear-derived") {
      void clearDerivedData();
    } else if (action === "clear-quiky-cache" && supportsQuikyCache(platformFeatures)) {
      void clearQuikyCache();
    } else if (action === "check-updates" && platformFeatures.selfUpdates) {
      void runUpdateAction();
    }

    const aboutPage = target?.closest<HTMLElement>("[data-about-page]")?.dataset.aboutPage;
    if (aboutPage) void openOrivoPage(aboutPage);

    if (target?.closest("#moonlight-stream-save")) {
      void saveMoonlightStream();
      return;
    }
    if (target?.closest("#wallpaper-credentials-save")) {
      void saveWallpaperCredentials();
    }
  });

  refs.settingsPage.addEventListener("change", (event) => {
    const target = event.target;
    if (target instanceof HTMLSelectElement) {
      if (target.id === "preference-store-region") {
        void savePreferences({ storeRegion: target.value as StoreRegion });
      }
      return;
    }
    if (target instanceof HTMLInputElement && target.id === "preference-show-showcase") {
      // Toggling the debug demo games re-seeds (or clears) the library.
      void savePreferences({ showShowcaseGames: target.checked }).then(() => {
        void refreshLibrary();
      });
    }
    if (target instanceof HTMLInputElement && target.id === "preference-debug-social") {
      // Purely a detail-page overlay: no library reload needed.
      void savePreferences({ debugSampleSocial: target.checked });
    }
    if (target instanceof HTMLInputElement && target.id === "preference-editorial-games") {
      // The shelf is assembled host-side and rebuilt on every activation, so
      // opening the Store again is what picks this up.
      void savePreferences({ showEditorialGames: target.checked });
    }
    if (target instanceof HTMLInputElement && target.id === "preference-beta") {
      void savePreferences({ betaFeatures: target.checked }).then(() => renderDiscoveredPlugins());
    }
    if (target instanceof HTMLInputElement && target.id === "preference-trailer-autoplay") {
      void savePreferences({ trailerAutoplayOff: !target.checked });
    }
    if (target instanceof HTMLInputElement && target.id === "preference-trailer-sound") {
      void savePreferences({ trailerMuted: !target.checked });
    }
  });

  refs.settingsPage.addEventListener("input", (event) => {
    if (event.target === refs.pluginsCatalogSearch) {
      state.pluginCatalogSearch = refs.pluginsCatalogSearch.value;
      renderPluginList();
    }
  });

  /**
   * The section follows focus in the column, whoever moved it: the tablist's
   * own keys below, or a controller walking the column through spatial
   * navigation, which never sends a key. A click opens its section through the
   * click handler, so focus that came with the pointer is left alone.
   */
  const showSettingsSection = (section: string | undefined): void => {
    if (!section) return;
    const shown = router.current;
    if (shown.page === "settings" && shown.section === section) return;
    navigate({ page: "settings", section: section as SettingsSection, attachGameId: null });
  };
  for (const button of refs.settingsSectionButtons) {
    button.addEventListener("focus", () => {
      if (document.body.dataset.inputMode === "pointer") return;
      showSettingsSection(button.dataset.settingsSection);
    });
  }

  refs.settingsPage.addEventListener("keydown", (event) => {
    const target = event.target;
    if (!(target instanceof HTMLButtonElement) || !target.dataset.settingsSection) return;
    const buttons = refs.settingsSectionButtons;
    const index = buttons.indexOf(target);
    if (index < 0) return;

    // Stacked, the column is walked with up and down; on its side on a phone,
    // with left and right. Past either end the key is spatial navigation's:
    // up from the first section climbs to the topbar, and the other axis
    // leaves the column for the section's own controls.
    const [first, second] = buttons.map((button) => button.getBoundingClientRect());
    const stacked =
      !first || !second || Math.abs(second.top - first.top) > Math.abs(second.left - first.left);
    const previousKey = stacked ? "ArrowUp" : "ArrowLeft";
    const nextKey = stacked ? "ArrowDown" : "ArrowRight";

    let nextIndex: number | null = null;
    if (event.key === nextKey && index < buttons.length - 1) {
      nextIndex = index + 1;
    } else if (event.key === previousKey && index > 0) {
      nextIndex = index - 1;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = buttons.length - 1;
    }
    if (nextIndex === null) return;

    event.preventDefault();
    const next = buttons[nextIndex];
    next.focus();
    showSettingsSection(next.dataset.settingsSection);
  });

  let storeSearchTimer: ReturnType<typeof setTimeout> | null = null;

  refs.search.addEventListener("input", () => {
    const route = currentRoute;
    const value = refs.search.value;
    if (route.page === "library") {
      state.query = value;
      railFollowsSelection = true;
      const matches = visibleGames();
      if (matches.length > 0 && !matches.some((game) => game.id === state.selectedId)) {
        state.selectedId = matches[0].id;
      }
      renderSelection();
      return;
    }
    if (route.page === "settings") {
      state.settingsSearch = value;
      renderSettingsSearch();
      return;
    }
    if (route.page === "store") {
      // Typing filters the shelf live. Each keystroke replaces the entry rather
      // than pushing one, so Back still leaves the Store in one step.
      if (storeSearchTimer) clearTimeout(storeSearchTimer);
      storeSearchTimer = setTimeout(() => {
        storeSearchTimer = null;
        const current = currentRoute;
        if (current.page !== "store") return;
        navigate(
          {
            page: "store",
            store: current.store,
            query: refs.search.value.trim(),
          },
          { replace: true },
        );
      }, 240);
      return;
    }
    // Detail and not-found keep the library query warm so Enter can carry it.
    if (route.page === "game" || route.page === "not-found") {
      state.query = value;
    }
  });

  refs.search.addEventListener("keydown", (event) => {
    const route = currentRoute;
    if (event.key !== "Enter") return;
    if (route.page === "store") {
      event.preventDefault();
      navigate({
        page: "store",
        store: route.store,
        query: refs.search.value.trim(),
      });
      return;
    }
    if (route.page === "game" || route.page === "not-found") {
      // The results live in the Library, so Enter goes there with the query.
      event.preventDefault();
      state.query = refs.search.value;
      navigate({ page: "library" });
    }
  });

  refs.onboarding.addEventListener("click", (event) => {
    const trigger = (event.target as Element | null)?.closest<HTMLElement>(
      "[data-onboarding-action]",
    );
    const action = trigger?.dataset.onboardingAction;
    if (!trigger || !action) {
      return;
    }
    const requested = trigger.dataset.onboardingProvider ?? "";
    const provider = isOnboardingSource(requested) ? requested : null;

    switch (action) {
      case "sources":
        setOnboardingView({ step: "sources" });
        void refreshOnboardingStatuses();
        break;
      case "choose-source":
        if (provider) setOnboardingView({ step: "connect", provider });
        break;
      case "back":
        setOnboardingView(onboardingBack(state.onboarding.view));
        break;
      case "local":
        void importGame();
        break;
      case "game-folder":
        void chooseGameFolder();
        break;
      case "connect":
        if (provider) void connectFromOnboarding(provider);
        break;
      case "sync":
        if (provider) void syncFromOnboarding(provider);
        break;
      case "cancel":
        if (provider) void cancelFromOnboarding(provider);
        break;
      case "settings":
        navigate({ page: "settings", section: "libraries", attachGameId: null });
        break;
      default:
        break;
    }
  });

  refs.notificationsButton.addEventListener("click", () => {
    setNotificationsOpen(!state.notifications.open);
  });

  // The profile menu: a name and a picture, saved as they change.
  let profile = loadProfile();
  const renderProfile = (): void => {
    const source = avatarSource(profile);
    refs.profileAvatar.src = source;
    refs.profilePanelAvatar.src = source;
    refs.libraryMenuButton.setAttribute(
      "aria-label",
      profile.name ? t("app.menu.openNamed", { name: profile.name }) : t("app.menu.open"),
    );
    if (document.activeElement !== refs.profileName) refs.profileName.value = profile.name;
    refs.profileAvatarReset.hidden = !profile.avatar;
  };
  renderProfile();
  refs.profileName.addEventListener("input", () => {
    profile = { ...profile, name: cleanName(refs.profileName.value) };
    saveProfile(profile);
    renderProfile();
  });
  refs.profileName.addEventListener("keydown", (event) => {
    if (event.key === "Enter") setLibraryMenuOpen(false, undefined, true);
  });
  refs.profileAvatarInput.addEventListener("change", () => {
    const file = refs.profileAvatarInput.files?.[0];
    refs.profileAvatarInput.value = "";
    if (!file) return;
    void avatarFromFile(file)
      .then((avatar) => {
        profile = { ...profile, avatar };
        saveProfile(profile);
        renderProfile();
      })
      .catch((error: unknown) => showToast(error instanceof Error ? error.message : t("app.profile.pictureFailed")));
  });
  refs.profileAvatarReset.addEventListener("click", () => {
    profile = { ...profile, avatar: "" };
    saveProfile(profile);
    renderProfile();
  });

  refs.notificationsPanel.addEventListener("click", (event) => {
    const trigger = (event.target as Element | null)?.closest<HTMLElement>(
      "[data-notification-action]",
    );
    const action = trigger?.dataset.notificationAction;
    const id = trigger?.dataset.notificationId;
    if (!action || !id) {
      return;
    }
    if (action === "dismiss") {
      state.notifications.record = dismissNotification(
        state.notifications.record,
        id as NotificationId,
      );
      persistNotifications();
      renderNotifications();
      return;
    }
    if (action === "open") {
      setNotificationsOpen(false);
      openNotificationTarget(id as NotificationId);
    }
  });

  /**
   * Everything this shell attaches outside its own root, so that tearing it
   * down actually detaches it.
   *
   * Without this a mounted shell outlived its DOM: its listeners stayed on
   * `window` and `document`, and the router — a module-level singleton — kept
   * the route listener below for ever, so every navigation re-rendered every
   * shell ever mounted. In the app that is invisible, because it mounts once.
   * In `app-shell.test.ts` it is quadratic: one mount per test, and by the
   * fortieth a single navigation costs half a second.
   */
  const attached = new AbortController();

  document.addEventListener("pointerdown", (event) => {
    const target = event.target as Node;
    // The navigation counts as inside the menu: on a phone the pills only
    // show while it is open, so closing it as a finger lands on one would
    // hide the pill before its click. The click closes it instead.
    if (
      state.libraryMenuOpen &&
      !refs.libraryMenu.contains(target) &&
      !refs.libraryMenuButton.contains(target) &&
      !refs.primaryNav.contains(target)
    ) {
      closeLibraryMenu();
    }
    if (state.notifications.open && !refs.notificationsControl.contains(target)) {
      setNotificationsOpen(false);
    }
    if (
      !refs.playLaunchMenu.hidden &&
      !refs.playLaunchMenu.contains(target) &&
      !refs.playButton.contains(target)
    ) {
      closeLaunchMenu();
    }
  }, { signal: attached.signal });

  window.addEventListener("keydown", (event) => {
    // While a game starts, the splash is the whole screen. Escape takes the
    // player back to Orivo; nothing behind it may answer a key, and Enter in
    // particular must not start a second game.
    if (launchSplash.isOpen()) {
      if (event.key === "Escape") {
        event.preventDefault();
        launchSplash.dismiss();
      } else if (!event.metaKey && !event.ctrlKey && !event.altKey) {
        // Claimed, because spatial navigation yields to a handled key and
        // would otherwise walk the shell behind the splash. A shortcut with a
        // modifier is left alone: ⌘Q and its kind belong to the system.
        event.preventDefault();
      }
      return;
    }

    // `composedTarget` rather than `event.target`: a listener on `window` sees
    // the shadow host, not the field inside it, and Sentry's feedback form
    // lives in a shadow root.
    const target = composedTarget(event);
    if (refs.libraryMenu.contains(target)) {
      return;
    }

    if (state.notifications.open && event.key === "Escape") {
      event.preventDefault();
      setNotificationsOpen(false, true);
      return;
    }

    if (state.libraryMenuOpen && event.key === "Escape") {
      event.preventDefault();
      setLibraryMenuOpen(false, undefined, true);
      return;
    }

    if (!refs.playLaunchMenu.hidden && event.key === "Escape") {
      event.preventDefault();
      closeLaunchMenu();
      refs.playButton.focus();
      return;
    }

    const typing = isTypingEvent(event);
    const commandSearch = (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k";

    // Focusing the contextual search is the only shortcut shared by every page.
    if ((commandSearch || (!typing && event.key === "/")) && !refs.search.disabled) {
      event.preventDefault();
      closeLibraryMenu();
      refs.search.focus();
      refs.search.select();
      return;
    }

    if (typing) {
      if (event.key === "Escape" && target === refs.search) {
        refs.search.blur();
      }
      return;
    }

    // Everything below belongs to the Library page and must never fire while
    // the Store, a game detail, Settings, or the not-found page is active.
    if (currentRoute.page !== "library") {
      return;
    }

    // The welcome screen owns the Library page while the catalogue is empty:
    // none of the rail's verbs have anything to act on, and Enter or A would
    // reach for a selection that does not exist. Only the two that still mean
    // something with no games survive here.
    if (libraryIsEmpty()) {
      if (event.key === "Escape") {
        event.preventDefault();
        closeLibraryMenu();
        setOnboardingView(onboardingBack(state.onboarding.view));
      } else if (event.key === "i" || event.key === "I") {
        event.preventDefault();
        if (event.shiftKey) void importGame();
        else navigate({ page: "settings", section: "libraries", attachGameId: null });
      }
      return;
    }

    // The arrow keys are spatial navigation's, focused or not: with nothing
    // focused it starts from the selected card, so left and right still change
    // the game and up climbs to Play. Enter and A keep their shortcuts for the
    // selected game while nothing holds focus.
    const onRail = target?.classList.contains("game-card") === true;
    const adrift = target === null || target === document.body;

    switch (event.key) {
      case "Enter":
        // Enter launches the selected game outright; A opens its page first.
        if (!adrift && !onRail) break;
        event.preventDefault();
        void launchGame(selectedGame().id);
        break;
      case "a":
      case "A":
        if (!adrift) break;
        event.preventDefault();
        openGameDetail(selectedGame().id);
        break;
      case "i":
      case "I":
        event.preventDefault();
        if (event.shiftKey) {
          void importGame();
        } else {
          navigate({ page: "settings", section: "libraries", attachGameId: null });
        }
        break;
      case "Escape":
        closeLibraryMenu();
        break;
      default:
        break;
    }
  }, { signal: attached.signal });

  // Arrow keys, then the same verbs on a controller. The engine reads the live
  // DOM, so pages only have to stay focusable — they never register anything.
  const spatialNav = createSpatialNav({
    openGame: (gameId) => {
      openGameDetail(gameId);
    },
    launchGame: (gameId) => {
      void launchGame(gameId);
    },
    back: () => {
      router.back({ page: "library" });
    },
  });

  // The controller gets the same rule as the keyboard while a game starts:
  // B is Escape, and every other verb waits until the splash has gone.
  const unlessStarting =
    <A extends unknown[]>(action: (...args: A) => void) =>
    (...args: A): void => {
      if (!launchSplash.isOpen()) action(...args);
    };
  createGamepadBridge({
    move: unlessStarting((direction) => spatialNav.move(direction)),
    activate: unlessStarting(() => void spatialNav.activate()),
    back: () => {
      if (launchSplash.isOpen()) launchSplash.dismiss();
      else spatialNav.back();
    },
    launch: unlessStarting(() => {
      if (!spatialNav.launchFocused()) spatialNav.activate();
    }),
    focusSearch: unlessStarting(() => {
      if (refs.search.disabled) return;
      refs.search.focus();
      refs.search.select();
    }),
    cycleNav: unlessStarting((delta: number) => {
      const links = refs.navLinks;
      const index = links.findIndex((link) => link.classList.contains("is-active"));
      links[(index + delta + links.length) % links.length]?.click();
    }),
    scroll: unlessStarting((delta: number) => spatialNav.scrollBy(delta)),
    onActivity: () => spatialNav.setInputMode("gamepad"),
  });

  renderWineSettingsPanel();
  renderPreferenceControls();
  renderNotifications();
  // Nothing is due for minutes, and the answer depends on state that keeps
  // moving, so the shell re-asks on a slow tick and stops once every notice
  // has either been delivered or dismissed for good.
  if (!notificationsSettled(state.notifications.record)) {
    notificationTimer = window.setInterval(deliverDueNotifications, NOTIFICATION_TICK_MS);
  }
  /**
   * Crash reports and the feedback form.
   *
   * Started before the router so an error thrown during the first render is
   * still caught — the SDK arrives a chunk later, and `sentry.ts` holds what
   * happened in between. Without a DSN this does nothing and the button stays
   * hidden, which is the state every test and every source build runs in.
   */
  if (initErrorReporting(isTauriRuntime() ? "desktop" : "browser")) {
    // The page and the game on screen travel with the report: "the covers are
    // wrong" is a shrug, the same sentence tagged with a title is a lead.
    void attachFeedbackTo(refs.feedbackButton, () => ({
      page: currentRoute.page,
      // An empty library has no selection, and naming a fixture here would tag
      // the report with a game the reporter has never seen.
      game: libraryIsEmpty() ? "" : selectedGame().title,
    })).then((attached) => {
      // The button starts hidden in the markup, so it appears when it works
      // rather than sitting there as a control that opens nothing.
      if (root.isConnected) refs.feedbackButton.hidden = !attached;
    });
  }

  const stopRouting = router.start((route) => {
    dispatchRoute(route);
    spatialNav.enterPage();
  });
  // Fetch the on-demand pages once the shell has nothing better to do. The
  // download is the only thing a lazy page pays that a bundled one does not;
  // spending it on an idle machine keeps the first visit as fast as before,
  // and a page the router already opened is not fetched twice.
  const warmDeferredPages = (): void => {
    if (!root.isConnected) return;
    for (const page of ["store", "game", "me"] as const) {
      // A warm-up that fails must stay silent: the navigation that actually
      // needs the page asks again and reports through the toast.
      void pageHosts[page].premount().catch(() => {});
    }
  };
  const idleWarmUp = window.requestIdleCallback;
  if (idleWarmUp) idleWarmUp(warmDeferredPages, { timeout: WARM_UP_DEADLINE_MS });
  else window.setTimeout(warmDeferredPages, WARM_UP_DEADLINE_MS);
  void refreshLibrary().then(() => syncPhoneGames());
  // A game installed while Orivo was in the background appears when Orivo is
  // back: Android has no broadcast an app may still listen for that says so.
  document.addEventListener(
    "visibilitychange",
    () => {
      if (document.visibilityState === "visible") syncPhoneGames();
    },
    { signal: attached.signal },
  );
  /**
   * Ask the host whether Playport is installed, and repaint the Library's
   * button if the answer changed. Asked at start and whenever Orivo comes back
   * to the front, which is when an app can have come or gone.
   */
  const refreshPlayport = async (): Promise<void> => {
    const installed = await loadPlayportInstalled();
    if (installed === playportInstalled) return;
    playportInstalled = installed;
    renderSelection();
  };
  const platformFeaturesLoaded = loadPlatformFeatures().then((features) => {
    platformFeatures = features;
    renderPluginList();
    renderGameStartPreference();
    const gameFolderRow = document.querySelector<HTMLElement>('[data-library-action="game-folder"]');
    if (gameFolderRow) gameFolderRow.hidden = !features.localRunners;
    void loadGameFolders();
    renderOnboardingPanel();
    const updatesRow = document.querySelector<HTMLElement>("#updates-row");
    if (updatesRow) updatesRow.hidden = !features.selfUpdates;
    const updateButton = document.querySelector<HTMLElement>("#check-updates-button");
    if (updateButton) updateButton.hidden = !features.selfUpdates;
    const dataFolderRow = document.querySelector<HTMLElement>("#data-folder-row");
    if (dataFolderRow) dataFolderRow.hidden = !features.showsDataFolder;
    const quikyCacheRow = document.querySelector<HTMLElement>("#quiky-cache-row");
    if (quikyCacheRow) quikyCacheRow.hidden = !supportsQuikyCache(features);
    if (!features.storeChoices) return;
    // On iOS the Library's button reads both: an Epic game has no launcher to
    // ask there, and a GOG or Epic game goes to Playport if anywhere.
    renderSelection();
    void refreshPlayport();
    document.addEventListener(
      "visibilitychange",
      () => {
        if (document.visibilityState === "visible") void refreshPlayport();
      },
      { signal: attached.signal },
    );
  });
  // Read once at startup, only so the notice about artwork keys can tell
  // whether there is already one. Settings re-reads it whenever it opens.
  void loadWallpaperCredentials(settingsRequest, true);
  void (async () => {
    await loadPreferences();
    // Preferences decide which surfaces exist, so the beta gate is applied the
    // moment they land rather than the first time Settings is opened.
    applyBetaFeatures();
    const hash = window.location.hash;
    const isDefaultEntry = hash === "" || hash === "#" || hash === "#/";
    if (isDefaultEntry && state.preferences.startPage === "store") {
      navigate({ page: "store", store: "all", query: "" }, { replace: true });
    }
  })();

  /**
   * Look for a new release once, shortly after the shell settles.
   *
   * Nothing is downloaded and nothing interrupts: the check writes the About
   * panel's status and stops there, so the only way an update installs is
   * still the user pressing the button. Deferred rather than immediate,
   * because a network round trip has no business competing with the first
   * paint of the library.
   */
  if (isTauriRuntime()) {
    // A shell that was torn down while the check was still waiting has no panel
    // left to write into: `renderUpdatePanel` would paint refs that are no
    // longer in the document, and the round trip would be spent on nothing.
    // Both delays are long enough for that to happen, so both are guarded.
    const stillMounted = (): boolean => root.isConnected;

    // `requestIdleCallback` takes an options object, `setTimeout` takes
    // milliseconds. Passing the object to both meant the fallback coerced it to
    // NaN and fired immediately, which is the opposite of waiting for quiet.
    //
    // Where a store delivers new versions there is nothing to check for, and
    // asking anyway would leave an error in Settings: the features are awaited
    // rather than read, so a host slow to answer cannot let the check through.
    window.setTimeout(() => {
      void platformFeaturesLoaded.then(() => {
        if (!stillMounted() || !platformFeatures.selfUpdates) return;
        const idle = window.requestIdleCallback;
        if (idle) {
          idle(
            () => {
              if (stillMounted()) void checkForUpdates();
            },
            { timeout: 2_000 },
          );
        } else void checkForUpdates();
      });
    }, AUTOMATIC_UPDATE_CHECK_DELAY_MS);
  }

  return () => {
    cancelAnimationFrame(shelfFadeFrame);
    phoneDeck.destroy();
    phonePageSwipe.destroy();
    stopRouting();
    attached.abort();
    runnerManager.dispose();
    launchSplash.dispose();
    stopWatchingPluginUpdates();
    stopWatchingPluginStoreTabs();
    stopQuikyProgress();
    stopQuikyLogs?.();
  };
}

/**
 * A browser build still ships the showcase library: the e2e suite and the
 * design preview both run there and need a library to render. `?library=empty`
 * is how the welcome screen is reached without a desktop build.
 */
function browserPreviewsEmptyLibrary(): boolean {
  try {
    return new URLSearchParams(window.location.search).get("library") === "empty";
  } catch {
    return false;
  }
}

async function loadLibrary(): Promise<LibraryLoad | null> {
  if (!isTauriRuntime()) {
    return {
      games: browserPreviewsEmptyLibrary() ? [] : fallbackLibrary.map((game) => ({ ...game })),
      mediaTokens: new Map(),
    };
  }

  try {
    // Learn the media directory alongside the library, so cached artwork is
    // already resolvable when the records are normalised and the first paint
    // shows the real covers rather than a placeholder.
    const [result] = await Promise.all([invoke<unknown>("get_library"), primeMediaDirectory()]);
    // An empty catalogue is an answer, not a gap. It used to be filled in with
    // the bundled showcase games, which made a fresh install look like a
    // library of ten titles nobody owns and left the one screen that should be
    // asking for a connection with nothing to ask for.
    const records = recordsFromResult(result);
    const normalised = records
      .map(normaliseGame)
      .filter((game): game is NormalisedLibraryGame => game !== null);
    return {
      games: normalised.map(({ game }) => game),
      mediaTokens: new Map(normalised.map(({ game, mediaTokens }) => [game.id, mediaTokens])),
    };
  } catch {
    return null;
  }
}

function recordsFromResult(result: unknown): BackendRecord[] {
  if (Array.isArray(result)) {
    return result.filter(isRecord);
  }

  if (isRecord(result) && Array.isArray(result.games)) {
    return result.games.filter(isRecord);
  }

  return [];
}

function normaliseGame(record: BackendRecord): NormalisedLibraryGame | null {
  const id = readString(record, "id");
  const title = readString(record, "title");
  if (!id || !title) {
    return null;
  }

  // Copy (description, genre, play state) may borrow from a matching fixture,
  // and only from one that matches by title.
  //
  // Artwork never does. Falling back to `lastUsedFallback` here is what put
  // Elden Ring's cover on every game whose art lives in the media cache: a
  // `cache:` token is not resolvable synchronously, so the fallback won, and
  // only the first handful of cards were ever hydrated back to the truth.
  //
  // History never does either. Borrowing `lastUsedFallback` for every game
  // with no match gave the whole library Elden Ring's "2 days ago", play time
  // and genre, so Recently Played, Most Played and Never Played sorted a
  // library of identical twins. Only a fixture of the same title lends copy.
  const fixture = fallbackLibrary.find((game) => game.title === title) ?? null;
  const fallback = fixture ?? lastUsedFallback;
  const artworkFallback = fixture;
  const rawSource = readString(record, "source");
  const source: LibraryGame["source"] =
    rawSource === "steam" || rawSource === "local" || rawSource === "android"
      ? rawSource
      : isConnectedSource(rawSource)
        ? rawSource
        : rawSource === "wine" || rawSource === "runner"
          ? "wine"
          : rawSource === "wine_staging" || rawSource === "wine-staging"
            ? "wine"
            : id.startsWith("runner:")
              ? "wine"
              : id.startsWith("showcase-")
                ? "showcase"
                : fallback.source ?? "local";
  const heroToken = readString(record, "heroUrl", "hero_url");
  // The wordmark travels the same road as the artwork: a logo a reset wrote to
  // the cache arrives as a `cache:` token, which an <img> cannot load until the
  // media directory has turned it into a real URL.
  const logoToken = readString(record, "logoUrl", "logo_url");
  const coverToken = readString(record, "coverUrl", "cover_url");
  const landscapeToken = readString(record, "landscapeUrl", "landscape_url");
  const rawHostPlatform = readString(record, "hostPlatform", "host_platform");
  const hostPlatform =
    rawHostPlatform === "windows" || rawHostPlatform === "macos" || rawHostPlatform === "linux" || rawHostPlatform === "other"
      ? rawHostPlatform
      : undefined;
  const supportedPlatforms = readStringArray(record, "supportedPlatforms", "supported_platforms")
    .filter((platform): platform is "windows" | "macos" | "linux" =>
      platform === "windows" || platform === "macos" || platform === "linux",
    );
  return {
    game: {
      id,
      // How a source spelled it (`the-perfect-pencil`, `Kena - Bridge of
      // Spirits`) is not how a title should read on screen; game-title.ts.
      title: displayTitle(title),
      source,
      description: readString(record, "description") || fixture?.description || "",
      metadata: readString(record, "metadata") || fixture?.metadata || "",
      developer: readString(record, "developer"),
      genre: readString(record, "genre") || fixture?.genre || "",
      heroUrl: immediateMediaUrl(heroToken) || artworkFallback?.heroUrl || "",
      coverUrl: immediateMediaUrl(coverToken) || artworkFallback?.coverUrl || "",
      landscapeUrl:
        immediateMediaUrl(landscapeToken) ||
        immediateMediaUrl(heroToken) ||
        artworkFallback?.landscapeUrl ||
        "",
      // An empty value is meaningful for a newly synced Steam game: it has
      // never been launched locally. Do not borrow a fixture's last-played
      // date merely because the backend intentionally returned an empty one.
      lastPlayedAt: readOptionalString(record, "lastPlayedAt", "last_played_at") ?? fixture?.lastPlayedAt ?? "",
      logoUrl: immediateMediaUrl(logoToken),
      playTimeSeconds: readNumber(record, "playTimeSeconds", "play_time_seconds") ?? fixture?.playTimeSeconds ?? 0,
      launchable: readBoolean(record, "launchable") ?? fixture?.launchable ?? false,
      launchOptions: readLaunchOptions(record),
      // Opaque tokens from the host, compared against closed tables in
      // library-browse.ts and never shown as they are.
      runner: readString(record, "runner") || undefined,
      systems: readStringArray(record, "systems"),
      hostPlatform,
      supportedPlatforms,
      installState: readInstallState(record),
      installPercent: readNumber(record, "installPercent", "install_percent") ?? null,
      macCompatibility: readMacCompatibility(record),
      missing: readBoolean(record, "missing") ?? fixture?.missing ?? false,
    },
    mediaTokens: {
      heroUrl: heroToken,
      coverUrl: coverToken,
      landscapeUrl: landscapeToken,
      logoUrl: logoToken,
    },
  };
}


/**
 * Resolve an artwork token without awaiting. Remote and bundled URLs are usable
 * as-is; a `cache:` token resolves once the media directory has been learned,
 * which `primeMediaDirectory` does before the first library load.
 */
/** The host's `game-artwork-progress` payload, or null when it is not one. */
function readArtworkProgress(value: unknown): { pending: string[]; found: boolean } | null {
  if (!isRecord(value) || !Array.isArray(value.pending)) return null;
  return {
    pending: value.pending.filter((id): id is string => typeof id === "string"),
    found: value.found === true,
  };
}

function immediateMediaUrl(value: string): string {
  if (value.startsWith("https://") || value.startsWith("/media/")) {
    return value;
  }
  return resolveMediaUrlSync(value);
}

function nestedRecord(record: BackendRecord, ...keys: string[]): BackendRecord | null {
  for (const key of keys) {
    const value = record[key];
    if (isRecord(value)) {
      return value;
    }
  }
  return null;
}

function normaliseWineRunnerStatus(value: unknown): WineRunnerStatus {
  const record = isRecord(value) ? nestedRecord(value, "runner", "runnerStatus", "runner_status") ?? value : {};
  const rawState = readString(record, "state", "status", "phase").toLocaleLowerCase();
  const reportedAvailable = readBoolean(record, "available", "installed", "isAvailable", "is_available");
  let state: WineRunnerState;
  if (rawState === "ready" || rawState === "available" || rawState === "installed") {
    state = "ready";
  } else if (rawState === "checking" || rawState === "loading") {
    state = "checking";
  } else if (rawState === "invalid" || rawState === "incompatible") {
    state = "invalid";
  } else if (rawState === "error" || rawState === "failed") {
    state = "error";
  } else if (rawState === "unavailable" || rawState === "missing" || rawState === "not_found") {
    state = "unavailable";
  } else {
    state = reportedAvailable === true ? "ready" : "unavailable";
  }

  return {
    state,
    available: reportedAvailable ?? state === "ready",
    version: readString(record, "version", "wineVersion", "wine_version", "label"),
    message: readString(record, "message"),
  };
}

function normaliseWineDirectory(value: unknown): WineDirectory | null {
  const record = isRecord(value) ? nestedRecord(value, "directory", "gameDirectory", "game_directory") ?? value : null;
  if (!record) {
    return null;
  }
  const id = readString(record, "directoryId", "directory_id", "id");
  if (!id) {
    return null;
  }
  return {
    id,
    label: readString(record, "directoryLabel", "directory_label", "label", "name") || t("app.wine.gameFolder"),
  };
}

function normaliseWineDirectories(value: unknown): WineDirectory[] {
  if (!Array.isArray(value)) {
    return [];
  }
  const directories: WineDirectory[] = [];
  const seenIds = new Set<string>();
  for (const candidate of value) {
    const directory = normaliseWineDirectory(candidate);
    if (!directory || seenIds.has(directory.id)) {
      continue;
    }
    seenIds.add(directory.id);
    directories.push(directory);
  }
  return directories;
}

function normaliseWineLastImport(record: BackendRecord, fallback = ""): string {
  const supplied = readString(record, "lastImport", "last_import", "lastImportAt", "last_import_at");
  if (supplied) {
    return supplied;
  }
  const rawTimestamp = readNumber(record, "lastImportAt", "last_import_at");
  if (rawTimestamp === undefined || rawTimestamp <= 0) {
    return fallback;
  }
  const timestamp = rawTimestamp < 10_000_000_000 ? rawTimestamp * 1_000 : rawTimestamp;
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) {
    return fallback;
  }
  return date.toLocaleString();
}

function normaliseWineProfile(value: unknown, fallback?: WineProfile): WineProfile | null {
  const record = isRecord(value) ? nestedRecord(value, "profile", "wineProfile", "wine_profile") ?? value : null;
  if (!record) {
    return fallback ?? null;
  }
  const id = readString(record, "profileId", "profile_id", "id") || fallback?.id || "";
  if (!id) {
    return null;
  }
  const rawDirectories =
    record.directories ??
    record.gameDirectories ??
    record.game_directories;
  return {
    id,
    displayName: readString(record, "displayName", "display_name", "name") || fallback?.displayName || t("app.wine.profileFallback"),
    enabled: readBoolean(record, "enabled") ?? fallback?.enabled ?? true,
    wineLabel:
      readString(record, "wineLabel", "wine_label", "wineVersion", "wine_version", "version") ||
      fallback?.wineLabel ||
      "Wine-Staging",
    directories: Array.isArray(rawDirectories)
      ? normaliseWineDirectories(rawDirectories)
      : [...(fallback?.directories ?? [])],
    lastImport: normaliseWineLastImport(record, fallback?.lastImport),
    lastImportSummary:
      readString(record, "lastImportSummary", "last_import_summary") ||
      fallback?.lastImportSummary ||
      "",
    graphicsBackend:
      readString(record, "graphicsBackend", "graphics_backend") === "dxvk_macos"
        ? "dxvk_macos"
        : "wine_d3d",
    graphicsSummary:
      readString(record, "graphicsSummary", "graphics_summary") ||
      fallback?.graphicsSummary ||
      t("app.wine.graphicsDefault"),
  };
}

function normaliseWineRunnerSettings(value: unknown): { runner: WineRunnerStatus; profiles: WineProfile[] } {
  const record = isRecord(value) ? value : {};
  const runnerValue = record.runner ?? record.runnerStatus ?? record.runner_status ?? record;
  const rawProfiles = Array.isArray(record.profiles)
    ? record.profiles
    : Array.isArray(record.wineProfiles)
      ? record.wineProfiles
      : [];
  const profiles: WineProfile[] = [];
  const seenIds = new Set<string>();
  for (const candidate of rawProfiles) {
    const profile = normaliseWineProfile(candidate);
    if (!profile || seenIds.has(profile.id)) {
      continue;
    }
    seenIds.add(profile.id);
    profiles.push(profile);
  }
  return {
    runner: normaliseWineRunnerStatus(runnerValue),
    profiles,
  };
}

function normaliseSteamAccountStatus(result: unknown): SteamAccountStatus | null {
  if (!isRecord(result)) {
    return null;
  }
  const connected = readBoolean(result, "connected") ?? false;
  const steamId = readString(result, "steamId", "steam_id");
  const personaName = readString(result, "personaName", "persona_name");
  const rawMethod = readString(result, "method");
  const method = rawMethod === "qr" || rawMethod === "web" || rawMethod === "api_key" ? rawMethod : "";
  if (connected && (!steamId || !method)) {
    return null;
  }
  return { connected, steamId, method, personaName };
}

function normaliseSteamAccountSyncResult(result: unknown): SteamAccountSyncResult | null {
  if (!isRecord(result)) {
    return null;
  }
  const totalGames = readNumber(result, "totalGames", "total_games");
  const importedGames = readNumber(result, "importedGames", "imported_games");
  const updatedGames = readNumber(result, "updatedGames", "updated_games");
  const installedGames = readNumber(result, "installedGames", "installed_games");
  if (
    totalGames === undefined ||
    importedGames === undefined ||
    updatedGames === undefined ||
    installedGames === undefined
  ) {
    return null;
  }
  return {
    totalGames: Math.max(0, Math.floor(totalGames)),
    importedGames: Math.max(0, Math.floor(importedGames)),
    updatedGames: Math.max(0, Math.floor(updatedGames)),
    installedGames: Math.max(0, Math.floor(installedGames)),
  };
}

function steamAccountSyncSummary(result: SteamAccountSyncResult): string {
  const changes = result.importedGames + result.updatedGames;
  if (result.totalGames === 0) {
    return t("app.steam.noGames");
  }
  if (changes === 0) {
    return t("app.steam.upToDate", { total: result.totalGames.toLocaleString() });
  }
  return t("app.steam.synced", {
    total: result.totalGames.toLocaleString(),
    installed: result.installedGames.toLocaleString(),
    device: hostDeviceLabel(),
  });
}

/** Every card an import added; an older host named only the one to select. */
function readImportedIds(result: unknown, importedId: string | undefined): string[] {
  const ids = isRecord(result) && Array.isArray(result.importedIds)
    ? result.importedIds.filter((id): id is string => typeof id === "string" && id.length > 0)
    : [];
  return ids.length > 0 ? ids : importedId ? [importedId] : [];
}

function readFailedImports(result: unknown): number {
  const failed = isRecord(result) ? result.failed : 0;
  return typeof failed === "number" && failed > 0 ? Math.floor(failed) : 0;
}

function readImportedId(result: unknown): string | undefined {
  if (typeof result === "string") {
    return result;
  }

  return isRecord(result)
    ? readString(result, "importedId", "imported_id", "id", "gameId", "game_id") || undefined
    : undefined;
}

function readString(record: BackendRecord, ...keys: string[]): string {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string") {
      return value;
    }
  }
  return "";
}

function readOptionalString(record: BackendRecord, ...keys: string[]): string | undefined {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string") {
      return value;
    }
  }
  return undefined;
}

function readNumber(record: BackendRecord, ...keys: string[]): number | undefined {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "number" && Number.isFinite(value)) {
      return value;
    }
  }
  return undefined;
}

function readBoolean(record: BackendRecord, ...keys: string[]): boolean | undefined {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "boolean") {
      return value;
    }
  }
  return undefined;
}

/**
 * The ways this game can be started, as the host listed them. An entry with no
 * usable handle is dropped rather than offered: a choice that cannot be sent
 * back is a button that does nothing.
 */
function readLaunchOptions(record: BackendRecord): LaunchOption[] | undefined {
  const raw = (record as Record<string, unknown>)["launchOptions"] ?? (record as Record<string, unknown>)["launch_options"];
  if (!Array.isArray(raw)) return undefined;
  const options: LaunchOption[] = [];
  for (const entry of raw) {
    if (!entry || typeof entry !== "object") continue;
    const option = entry as Partial<LaunchOption>;
    if (typeof option.id !== "string" || !option.id) continue;
    options.push({
      id: option.id,
      label: typeof option.label === "string" && option.label ? option.label : t("app.playButton.play"),
      launchable: option.launchable === true,
      remote: option.remote === true,
    });
  }
  return options;
}

function readInstallState(record: BackendRecord): LibraryGame["installState"] {
  const value = readString(record, "installState", "install_state");
  return value === "installed" ||
    value === "installing" ||
    value === "not-installed"
    ? value
    : "unknown";
}

function readMacCompatibility(
  record: BackendRecord,
): LibraryGame["macCompatibility"] {
  const value = readString(record, "macCompatibility", "mac_compatibility");
  return value === "native" || value === "not-native" ? value : "unknown";
}

function readStringArray(record: BackendRecord, ...keys: string[]): string[] {
  for (const key of keys) {
    const value = record[key];
    if (Array.isArray(value)) {
      return value.filter((item): item is string => typeof item === "string" && item.length > 0);
    }
  }
  return [];
}

function isRecord(value: unknown): value is BackendRecord {
  return typeof value === "object" && value !== null;
}

function messageFromError(error: unknown, fallback: string): string {
  if (typeof error === "string" && error.trim()) {
    return error;
  }

  if (error instanceof Error && error.message) {
    return error.message;
  }

  return fallback;
}

function shell(): string {
  return `
      <!-- A hairline across the top of the window while artwork is being
           looked for: present, never in the way. -->
      <div id="artwork-progress" class="artwork-progress" role="progressbar" aria-label="${t("app.card.findingArtwork")}" aria-valuemin="0" aria-valuemax="100" hidden><span></span></div>
      <!-- The topbar is the document banner, so it sits outside the page
           wrapper: a <header> nested in <main> is not a banner, and each page
           owns the only <main> on screen. -->
      <header class="topbar" aria-label="${t("app.nav.primary")}" data-tauri-drag-region data-nav-row>
        <!-- One floating capsule holds the whole bar, so the scene keeps
             everything around it. Its parts change width — only the current
             page names itself, the search opens out of its magnifier, the bell
             is there only with something in it — and the capsule, set on the
             left edge, grows to the right around whatever it holds. -->
        <div class="topbar-capsule">
          <div class="library-menu-control">
            <!-- The mark and the player are one control, a coin: the picture
                 on its face, the Orivo ring on its back. The menu it opens
                 starts with the profile. -->
            <button id="library-menu-button" class="brand-mark-button" type="button" aria-label="${t("app.menu.open")}" aria-expanded="false" aria-controls="library-source-menu">
              <span class="brand-coin" aria-hidden="true">
                <span class="brand-coin__face brand-coin__face--front"><img id="profile-avatar" class="brand-avatar" src="/media/steam-avatar.png" alt="" /></span>
                <span class="brand-coin__face brand-coin__face--back">
                  <img id="brand-mark-ring" class="brand-mark" src="/media/orivo-ring-icon.png" alt="" />
                  <!-- Rage mode wears the spiral instead of the ring. Both marks
                       live in the markup so the swap is a class, not a fetch. -->
                  <img id="brand-mark-spiral" class="brand-mark" src="/media/orivo-spiral-icon.png" alt="" hidden />
                </span>
              </span>
            </button>
            <div id="library-source-menu" class="library-source-menu" hidden>
              <!-- The player first: the picture on the mark is theirs, so the
                   card that changes it is the first thing the mark opens. -->
              <div class="library-source-menu__profile" role="group" aria-label="${t("app.profile.label")}">
                <label class="profile-panel__picture" title="${t("app.profile.changePicture")}">
                  <img id="profile-panel-avatar" src="/media/steam-avatar.png" alt="" />
                  <span class="profile-panel__picture-hint">${icon("cover")}</span>
                  <input id="profile-avatar-input" type="file" accept="image/*" aria-label="${t("app.profile.changePicture")}" hidden />
                </label>
                <div class="profile-panel__fields">
                  <input id="profile-name" class="profile-panel__name" type="text" maxlength="32" placeholder="${t("app.profile.yourName")}" aria-label="${t("app.profile.yourName")}" autocomplete="off" spellcheck="false" />
                  <button id="profile-avatar-reset" class="profile-panel__reset" type="button">${t("app.profile.reset")}</button>
                </div>
              </div>
              <div class="library-source-menu__items" role="menu" aria-label="${t("app.menu.sourcesAria")}">
              <p class="library-source-menu__label" id="library-sources-label">${t("app.menu.sources")}</p>
              <!-- The connected sources are rendered on open, so the list always
                   reflects the current library rather than a hardcoded set. -->
              <div id="library-source-list" role="group" aria-labelledby="library-sources-label"></div>
              <button type="button" class="library-source-action" role="menuitem" data-library-action="add-source">
                <span class="library-source-action__icon" aria-hidden="true">${icon("collections")}</span>
                <span class="library-source-action__copy"><strong>${t("app.menu.addSource")}</strong><small>${t("app.menu.addSourceHint")}</small></span>
                ${icon("chevron-right", "library-source-action__chevron")}
              </button>
              <p class="library-source-menu__label">${hostDeviceLabel().replace(/^./, (first) => first.toLocaleUpperCase())}</p>
              <button type="button" class="library-source-action" role="menuitem" data-library-action="local">
                <span class="library-source-action__icon" aria-hidden="true">${icon("folder")}</span>
                <span class="library-source-action__copy"><strong>${t("app.onboarding.localTitle")}</strong><small>${t("app.onboarding.localDetail", { device: hostDeviceLabel() })}</small></span>
              </button>
              <!-- Desktop only, for the same reason as the Wine rows: the folder is
                   read by the host, and every game inside it is added on its own.
                   Hidden until the platform features say the host can read it. -->
              <button type="button" class="library-source-action" role="menuitem" data-library-action="game-folder" hidden>
                <span class="library-source-action__icon" aria-hidden="true">${icon("folder")}</span>
                <span class="library-source-action__copy"><strong>${t("app.menu.gamesFolder")}</strong><small>${t("app.menu.gamesFolderHint")}</small></span>
              </button>
              <!-- Android only, and deliberately not a desktop no-op: Winlator is
                   an Android application, and the folder chooser this opens does
                   not exist anywhere else. -->
              ${
                isWinlatorHost(typeof navigator === "undefined" ? "" : navigator.userAgent)
                  ? `<button type="button" class="library-source-action" role="menuitem" data-library-action="winlator-folder">
                <span class="library-source-action__icon" aria-hidden="true">${icon("folder")}</span>
                <span class="library-source-action__copy"><strong>${t("app.menu.winlator")}</strong><small>${t("app.menu.winlatorHint")}</small></span>
              </button>`
                  : ""
              }
              <!-- One row per emulator, Android only and for the same reason: the
                   emulator is an Android application and so is the chooser. The
                   slug is the host's own token for it. -->
              ${
                isConsoleEmulatorHost(typeof navigator === "undefined" ? "" : navigator.userAgent)
                  ? CONSOLE_EMULATORS.map(
                      (emulator) => `<button type="button" class="library-source-action" role="menuitem" data-library-action="console-folder" data-console-emulator="${emulator.slug}">
                <span class="library-source-action__icon" aria-hidden="true">${icon("folder")}</span>
                <span class="library-source-action__copy"><strong>${t("app.menu.emulatorGames", { name: emulator.label })}</strong><small>${emulator.description}</small></span>
              </button>`,
                    ).join("")
                  : ""
              }
              <!-- Not a source: the menu is where Orivo gets extended, and
                   Settings › Plugins is where the extensions live. -->
              <button type="button" class="library-source-action" role="menuitem" data-library-action="plugins">
                <span class="library-source-action__icon" aria-hidden="true">${icon("puzzle")}</span>
                <span class="library-source-action__copy"><strong>${t("app.menu.plugins")}</strong><small>${t("app.menu.pluginsHint")}</small></span>
                ${icon("chevron-right", "library-source-action__chevron")}
              </button>
              </div>
            </div>
          </div>
          <nav class="primary-nav" aria-label="${t("app.nav.orivo")}">
            <span class="nav-indicator" aria-hidden="true"></span>
            <!-- Glyphs only. Each button carries its page's name as its label,
                 for a screen reader. The filled glyph is the current page's. -->
            <button type="button" class="nav-link is-active" data-nav-page="library" aria-current="page" aria-label="${t("app.nav.library")}" data-nav-selected>${navGlyph("library")}<span class="nav-link__label" aria-hidden="true">${t("app.nav.library")}</span></button>
            <button type="button" class="nav-link" data-nav-page="store" aria-label="${t("app.nav.store")}">${navGlyph("store")}<span class="nav-link__label" aria-hidden="true">${t("app.nav.store")}</span></button>
            <button type="button" class="nav-link" data-nav-page="me" aria-label="${t("app.nav.me")}">${navGlyph("me")}<span class="nav-link__label" aria-hidden="true">${t("app.nav.me")}</span></button>
            <button type="button" class="nav-link" data-nav-page="settings" aria-label="${t("app.nav.settings")}">${navGlyph("settings")}<span class="nav-link__label" aria-hidden="true">${t("app.nav.settings")}</span></button>
          </nav>
          <span class="topbar-capsule__divider" aria-hidden="true"></span>
          <label class="search-control" id="topbar-search-control">
            ${barGlyph("search")}
            <input id="topbar-search" type="search" autocomplete="off" spellcheck="false" placeholder="${t("app.search.gamesPlaceholder")}" aria-label="${t("app.search.gamesShort")}" data-nav-reveal />
            <span class="search-shortcut" aria-hidden="true"><kbd>⌘</kbd><kbd>K</kbd></span>
          </label>
          <!-- Reporting a problem stays in the bar rather than buried in
               Settings: the moment someone wants to complain is the moment they
               are looking at the thing that went wrong. Hidden until Sentry is
               configured, so a source build shows no dead control. -->
          <button id="feedback-button" class="feedback-button" type="button" aria-label="${t("app.feedback.send")}" title="${t("app.feedback.send")}" hidden>${icon("feedback")}</button>
          <!-- The bell. Everything it carries is advice the user can ignore
               forever, so it never interrupts: a notice lands as a dot here and
               waits to be opened. With nothing in it there is no bell at all —
               an empty bell is one more thing on the scene saying nothing. -->
          <div class="notifications-control" hidden>
            <button id="notifications-button" class="notifications-button" type="button" aria-label="${t("app.notifications.title")}" aria-expanded="false" aria-controls="notifications-panel">
              ${barGlyph("bell")}
              <span id="notifications-dot" class="notifications-button__dot" aria-hidden="true" hidden></span>
            </button>
            <!-- A disclosure, not a dialog. Nothing in Orivo is modal: the
                 shell carries no dialog role anywhere, and a bell that opened
                 one would be the loudest thing on the page for the quietest
                 content in the app. The button's aria-expanded and a named
                 group here say everything a dialog role would. -->
            <div id="notifications-panel" class="notifications-panel" role="group" aria-label="${t("app.notifications.title")}" hidden>
              <p class="notifications-panel__title">${t("app.notifications.title")}</p>
              <div id="notifications-list"></div>
            </div>
          </div>
        </div>
      </header>

      <div class="selector">
      <main id="app-page-library" class="app-page app-page--library">
      <div class="hero-media" aria-hidden="true">
        <div id="hero-ground" class="hero-ground art-ground"></div>
        <img id="hero-a" class="hero-image" alt="" />
        <img id="hero-b" class="hero-image" alt="" />
      </div>
      <!-- Two scrims and no blur: a floor under the rail and the browse bar,
           and a light shading down the left that gives the text block a little
           ground of its own. Both stay far below the wash the scene used to
           carry — the artwork is still the point of the page, and the text
           leans on its shadow in styles.css for the rest. -->
      <div class="scene-overlay scene-overlay--left" aria-hidden="true"></div>
      <div class="scene-overlay scene-overlay--bottom" aria-hidden="true"></div>

      <section class="hero-content" aria-live="polite">
        <!-- The wordmark when a store published one, the title text when it did
             not. Both live in the markup: the logo is a swap, not a rebuild,
             and the title keeps the accessible name either way. -->
        <!-- Both start empty. A fixture's title baked into the shell is text
             the app has not earned yet: an empty library would carry it until
             a render replaced it, and on the welcome screen nothing ever does. -->
        <!-- Everything that changes size between two games lives in here, and
             it is anchored to its own bottom edge. A wordmark is three times
             the height of a one-line title and a two-line title is twice a
             one-line one, so a stack that grew downwards moved Play 64px or
             more on every selection — the one control the whole scene exists
             for, never twice in the same place. It grows upwards instead. -->
        <div class="hero-identity">
          <img id="hero-logo" class="hero-logo" alt="" hidden />
          <h1 id="hero-title" class="hero-title"></h1>
          <!-- One line, two facts: what kind of game it is, and who made it.
               Everything else the hero used to stack here now lives where it
               belongs — the store badge and the session numbers on the game's
               own page, runnability in the Play button. Three rows under the
               wordmark turned the one screen built around artwork into a
               form. -->
          <div class="hero-meta" aria-label="${t("app.hero.metadata")}">
            <span id="hero-missing" class="genre-chip genre-chip--missing" hidden>${t("app.card.notInstalled")}</span>
            <span id="hero-genre" class="genre-chip"></span>
          </div>
        </div>
        <!-- The launch status sits above the button, not below it. Below, it
             either shoved Play down the moment it appeared — the button moving
             out from under the cursor that just pressed it — or, floated out of
             flow, painted straight over the rail heading and the first row of
             cards. Above, it takes its room from the identity block, which has
             room to give, and Play does not move either way. -->
        <div id="launch-feedback" class="launch-feedback" role="status" aria-live="polite" hidden></div>
        <!-- Play stands alone. A card opens its own page on a second click and
             the detail route is a link away, so a chevron beside Play was one
             affordance too many for the one thing this scene is for. -->
        <!-- Left and right on Play change the game it would start, and focus
             stays on Play: the rail below is the same choice, one row down. -->
        <!-- Nothing in Orivo is modal, so a game that can be started more than
             one way answers where it was asked: a short list anchored to Play,
             not a dialog over the page. -->
        <div class="hero-actions" data-nav-steps>
          <div class="play-control">
            <button id="play-button" class="play-button" type="button" data-kind="play"><span class="play-button__aura" aria-hidden="true"><i></i><i></i><i></i></span><span class="play-button__fill" hidden></span><span class="play-button__icon" aria-hidden="true">${icon("play")}</span><span class="play-button__label">${t("app.playButton.play")}</span></button>
            <div id="play-launch-menu" class="play-launch-menu" role="menu" aria-label="${t("app.play.menuAria")}" hidden></div>
          </div>
        </div>
      </section>

      <section class="recently-played" aria-label="${t("app.rail.sectionAria")}">
        <div class="rail-header">
          <!-- The heading is the active segment: the rail and its title can
               never disagree about what is on screen. -->
          <h2 id="recently-played-title">${t("store.browse.allGames")}</h2>
        </div>
        <div id="game-cards" class="game-cards" role="list" aria-label="${t("store.browse.allGames")}" data-nav-rail></div>
      </section>

      <!-- The browse bar. The row holds All Games and every source the
           library holds, each a mark and a name; the button on the right
           cycles the order the rail is in. The mark on the left is the app's
           own mood. -->
      <footer class="browse-bar" aria-label="${t("app.browse.barAria")}" data-nav-row>
        <!-- A switch, not a button that happens to remember a state: the role
             says so, and the track says so. -->
        <button id="rage-toggle" class="browse-bar__mood" type="button" role="switch" aria-checked="false">
          <span class="browse-bar__switch" aria-hidden="true"><i></i></span>
          <span id="rage-label">Orivo</span>
        </button>
        <div id="browse-segments" class="browse-bar__segments" role="group" aria-label="${t("app.browse.segmentsAria")}"></div>
        <button id="browse-mode" class="browse-bar__mode" type="button">
          <span id="browse-mode-icon" class="browse-bar__mode-icon" aria-hidden="true"></span>
          <span id="browse-mode-label">${t("store.browse.sort.recent")}</span>
        </button>
      </footer>

      <!-- The first-run screen. It stands in front of the same wallpaper the
           Library uses rather than on a page of its own, so connecting a store
           dissolves into the library instead of navigating away from it. The
           scene behind it is taken out of the layout entirely while it shows,
           so nothing under it can be tabbed into. -->
      <section id="library-onboarding" class="onboarding" aria-label="${t("app.welcome.aria")}" hidden>
        <div class="onboarding__intro">
          <!-- The wordmark is the brand's own artwork, not type Orivo sets
               itself: a logo redrawn in the app's font drifts from the logo
               everywhere else the moment either one changes. Its alt text is
               what finishes the heading, so the accessible name stays
               "Welcome to Orivo" whether or not the image ever decodes, and
               the intrinsic size on the tag holds the box open before it
               does. -->
          <h1 class="onboarding__title">
            <span>${t("app.welcome.to")}</span>
            <img class="onboarding__wordmark" src="/media/orivo-logo.png" width="1396" height="310" alt="Orivo" />
          </h1>
          <p class="onboarding__tagline">${t("app.welcome.tagline1")} <em>${t("app.welcome.tagline2")}</em></p>
          <p class="onboarding__lead">${t("app.welcome.lead")}</p>

          <div class="onboarding__steps">
            <p class="onboarding__steps-label">${t("app.welcome.steps")}</p>
            <ol class="onboarding__steps-list">
              ${ONBOARDING_STEPS.map(
                (step, index) => `
              <li class="onboarding__step">
                <span class="onboarding__step-mark" aria-hidden="true">
                  ${icon(step.icon)}
                  <span class="onboarding__step-number">${index + 1}</span>
                </span>
                <strong>${step.title}</strong>
                <small>${step.detail}</small>
              </li>`,
              ).join("")}
            </ol>
          </div>
        </div>

        <!-- The wizard. Rendered from state, because it is three views deep and
             every one of them can be waiting on a sign-in window. -->
        <div id="onboarding-panel" class="onboarding__panel"></div>
      </section>
      </main>

      <div id="app-page-store" class="app-page app-page--store"></div>
      <div id="app-page-me" class="app-page app-page--scroll app-page--overlay"></div>

      <div id="app-page-game" class="app-page app-page--fit app-page--overlay"></div>

      <div id="app-page-settings" class="app-page app-page--scroll app-page--settings">
        <main class="settings-layout">
          <!-- One word and one glyph per section. The sidebar carries the
               section's name and nothing else: its description is already the
               line under the page title, so saying it twice cost a second line
               on every tab. -->
          <nav class="settings-sidebar" aria-label="${t("settings.sections")}">
            <div class="settings-sidebar__list" role="tablist" aria-orientation="vertical" aria-label="${t("settings.sections")}">
              ${SETTINGS_SECTIONS.map(
                (section) => `
              <button type="button" role="tab" class="settings-section-link" id="settings-tab-${section.id}" data-settings-section="${section.id}" aria-controls="settings-panel-${section.id}" aria-selected="false" tabindex="-1">
                ${icon(section.icon, "settings-section-link__icon")}
                <strong>${section.tab}</strong>
              </button>`,
              ).join("")}
            </div>
          </nav>

          <div class="settings-content">
            <header class="settings-header">
              <h1 id="settings-page-title">${t("settings.general.label")}</h1>
            </header>

            <section class="settings-panel" role="tabpanel" id="settings-panel-general" data-settings-panel="general" aria-labelledby="settings-tab-general" tabindex="0">
              <!-- Plates of one-line rows: a choice of two or three words is
                   a segmented pill, on/off is a switch, a longer list is its
                   value and a chevron. What each does is in the row's title,
                   not under it. -->
              <div class="settings-card settings-card--plate" data-settings-searchable>
                <div class="settings-row">
                  <span class="settings-row__copy" title="${t("language.hint")}"><strong id="preference-language-label">${t("language.label")}</strong></span>
                  ${segmentedControl("language", "preference-language-label", [
                    { value: "system", label: t("language.system") },
                    ...LANGUAGES.map((code) => ({ value: code, label: LANGUAGE_NAMES[code], lang: code })),
                  ])}
                </div>
                <div class="settings-row">
                  <span class="settings-row__copy" title="${t("settings.startPage.hint")}"><strong id="preference-start-page-label">${t("settings.startPage.label")}</strong></span>
                  ${segmentedControl("startPage", "preference-start-page-label", [
                    { value: "library", label: t("settings.startPage.library") },
                    { value: "store", label: t("settings.startPage.store") },
                  ])}
                </div>
                <div class="settings-row">
                  <label class="settings-row__copy" for="preference-store-region" title="${t("settings.storeRegion.hint")}">
                    <strong>${t("settings.storeRegion.label")}</strong>
                  </label>
                  <select id="preference-store-region" class="settings-select settings-select--value">
                    <option value="automatic">${t("settings.storeRegion.automatic")}</option>
                    <option value="us">${t("app.region.us")}</option>
                    <option value="ca">${t("app.region.ca")}</option>
                    <option value="gb">${t("app.region.gb")}</option>
                    <option value="fr">${t("app.region.fr")}</option>
                    <option value="de">${t("app.region.de")}</option>
                    <option value="jp">${t("app.region.jp")}</option>
                    <option value="au">${t("app.region.au")}</option>
                  </select>
                </div>
                <!-- Desktop only: a phone switches to the game's app by itself, so
                     there is nothing to choose. Shown once the host says it can. -->
                <div class="settings-row" id="preference-game-start-row" hidden>
                  <span class="settings-row__copy" title="${stepAsideCopy().hint}"><strong id="preference-game-start-label">${t("settings.gameStart.label")}</strong></span>
                  ${segmentedControl("onGameStart", "preference-game-start-label", [
                    { value: "step-aside", label: stepAsideCopy().action },
                    { value: "stay", label: t("settings.gameStart.stay") },
                  ])}
                </div>
              </div>

              <p class="settings-group__label settings-group__label--plain">${t("settings.general.display")}</p>
              <div class="settings-card settings-card--plate" data-settings-searchable>
                <div class="settings-row">
                  <span class="settings-row__copy"><strong id="motion-preference-title">${t("app.motion.title")}</strong></span>
                  ${segmentedControl("motion", "motion-preference-title", [
                    { value: "full", label: t("app.motion.full"), title: t("app.motion.fullHint") },
                    { value: "system", label: t("app.motion.system"), title: t("app.motion.systemHint") },
                    { value: "reduced", label: t("app.motion.reduced"), title: t("app.motion.reducedHint") },
                  ])}
                </div>
                <div class="settings-row">
                  <span class="settings-row__copy"><strong id="stream-animation-title">${t("app.streamAnimation.title")}</strong></span>
                  ${segmentedControl("streamAnimation", "stream-animation-title", [
                    { value: "water", label: t("app.streamAnimation.water"), title: t("app.streamAnimation.waterHint") },
                    { value: "wormhole", label: t("app.streamAnimation.wormhole"), title: t("app.streamAnimation.wormholeHint") },
                    { value: "weave", label: t("app.streamAnimation.weave"), title: t("app.streamAnimation.weaveHint") },
                  ])}
                </div>
                <div class="settings-row" id="preference-deck-side-row">
                  <span class="settings-row__copy"><strong id="deck-side-title">${t("app.deckSide.title")}</strong></span>
                  ${segmentedControl("deckSide", "deck-side-title", [
                    { value: "left", label: t("app.deckSide.left"), title: t("app.deckSide.leftHint") },
                    { value: "right", label: t("app.deckSide.right"), title: t("app.deckSide.rightHint") },
                  ])}
                </div>
                <label class="settings-row settings-choice settings-choice--toggle" title="${t("app.appearance.autoplayHint")}">
                  <input type="checkbox" id="preference-trailer-autoplay" />
                  <span><strong>${t("app.appearance.autoplay")}</strong></span>
                </label>
                <label class="settings-row settings-choice settings-choice--toggle" title="${t("app.appearance.soundHint")}">
                  <input type="checkbox" id="preference-trailer-sound" />
                  <span><strong>${t("app.appearance.sound")}</strong></span>
                </label>
              </div>

              <!-- Debug and unfinished surfaces: one closed row until asked for. -->
              <details class="settings-card settings-card--plate settings-disclosure" data-settings-searchable>
                <summary class="settings-row" data-nav-focusable>
                  <span class="settings-row__copy"><strong>${t("settings.experimental.label")}</strong></span>
                  <span class="settings-row__value">${t("settings.experimental.count", { count: EXPERIMENTAL_TOGGLES.length })}</span>
                  ${icon("chevron-right", "settings-disclosure__chevron")}
                </summary>
                ${EXPERIMENTAL_TOGGLES.map(
                  ([id, label, hint]) => `
                <label class="settings-row settings-choice settings-choice--toggle" title="${t(hint)}">
                  <input type="checkbox" id="${id}" />
                  <span><strong>${t(label)}</strong></span>
                </label>`,
                ).join("")}
              </details>

            </section>

            <section class="settings-panel" role="tabpanel" id="settings-panel-libraries" data-settings-panel="libraries" aria-labelledby="settings-tab-libraries" tabindex="0" hidden>
              <!-- Connecting a library and reading that store's prices were two
                   cards saying different things about the same shops. They are
                   one list now: each store shows its connection and, on the same
                   row, whether its price data is reachable. Steam is in that
                   list too — it used to own two cards above it, which made the
                   one store that needs no introduction the loudest thing on the
                   page. Its one extra affordance, signing in, expands under its
                   row. -->
              <section id="source-accounts-panel" class="settings-card" data-settings-searchable aria-label="${t("app.libraries.panelAria")}">
                <!-- No title, no pitch and no "Refresh all": the cards are their
                     own heading, and a connected card carries its own sync glyph,
                     which is the same wish aimed at one store. -->

                <!-- Steam and every other store share one grid of cards: to the
                     reader they are all the same kind of thing. The games
                     folders end it, as the one source that is not a store. -->
                <div class="source-grid">
                <div class="steam-source-block">
                  <div id="steam-source-row"></div>
                  <div id="steam-account-panel" class="steam-inline-panel" aria-label="${t("app.libraries.steamTitle")}" hidden>
                    <div id="steam-account-body" class="steam-account-body"></div>
                  </div>
                </div>

                <div id="source-accounts-body" class="source-accounts-body"></div>
                <div id="provider-status-list" class="provider-status-list"></div>
                <div id="game-folders-card" class="game-folders-card"></div>
                <!-- Desktop: the watched games folders (game-folders.ts), opened
                     from the Folders card. The library's menu keeps one "Games
                     folders" entry; the list, rescans and removals live here. -->
                <div id="game-folders-inline" class="steam-inline-panel game-folders-inline" hidden>
                  <section id="game-folders-panel" class="settings-card" data-settings-searchable aria-label="${t("app.menu.gamesFolder")}" hidden></section>
                </div>
                </div>
                <!-- The stores with nothing to connect yet: one quiet line of
                     logos, not a card each. -->
                <div id="provider-soon-row" class="source-soon" hidden></div>
              </section>
              <!-- Mac App Store edition only (store-folders.ts): the sandbox
                   reads Steam's and Epic's folders once the player allows it. -->
              <section id="store-folders-panel" class="settings-card" data-settings-searchable aria-label="${t("app.libraries.panelAria")}" hidden></section>
              <!-- Android only: a phone streams PC games through Moonlight's own
                   app, which takes the PC by the name it shows for it. Named
                   once, every PC game in the library offers the stream beside
                   Play (moonlight_android.rs). -->
              ${
                isWinlatorHost(typeof navigator === "undefined" ? "" : navigator.userAgent)
                  ? `<section id="moonlight-stream-panel" class="settings-card" data-settings-searchable aria-label="${t("app.moonlight.title")}">
                <div class="credentials-form">
                  <div class="credentials-form__field">
                    <label for="moonlight-pc-name">${t("app.moonlight.title")}</label>
                    <input id="moonlight-pc-name" class="credentials-form__input" type="text" autocomplete="off" spellcheck="false" maxlength="64" placeholder="${t("app.moonlight.placeholder")}" />
                    <small>${t("app.moonlight.body")}</small>
                  </div>
                  <div class="credentials-form__actions">
                    <button id="moonlight-stream-save" type="button" class="settings-button">${t("app.common.save")}</button>
                    <small id="moonlight-stream-status" role="status"></small>
                  </div>
                </div>
              </section>`
                  : ""
              }
            </section>

            <section class="settings-panel" role="tabpanel" id="settings-panel-plugins" data-settings-panel="plugins" aria-labelledby="settings-tab-plugins" tabindex="0" hidden>
              <!-- No card header: the page title already says "Plugins". The
                   plugins Orivo has sit on the left and open their detail on
                   the right (the first one when none was picked); the
                   catalogue runs underneath. -->
              <section id="plugins-catalog-panel" class="plugins-page" data-settings-searchable>
                <div class="plugins-split">
                  <div id="plugins-installed-list" class="plugins-mine plugins-mine--scrollable" aria-label="${t("app.plugin.installed")}"></div>
                  <div id="plugins-detail" class="plugins-detail">
                    <section id="wallpaper-plugin-panel" class="plugin-detail" aria-labelledby="wallpaper-plugin-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon" data-category="visuals" aria-hidden="true">${icon("landscape")}</span>
                        <div class="plugin-detail__title">
                          <strong id="wallpaper-plugin-title">Wallpaper Searcher</strong>
                          <span class="plugin-pill" data-category="visuals">${t("app.pluginCategory.visuals")}</span>
                        </div>
                        <div class="plugin-detail__actions">
                          <button id="wallpaper-credentials-save" type="button" class="plugin-install-button">${t("app.common.save")}</button>
                        </div>
                      </header>
                      <!-- One line per source: its name, whether it is ready,
                           and the key it needs. What each one brings is in
                           the tooltip, not in a paragraph. -->
                      <div class="plugin-fields ws-sources">
                        <div class="plugin-field ws-source" title="${t("app.wallpaper.freeSources")}">
                          <span class="plugin-field__label">Steam · Wikimedia · Openverse</span>
                          <span class="ws-pill ws-pill--on">${t("app.wallpaper.ready")}</span>
                        </div>
                        <div class="plugin-field ws-source ws-source--recommended" title="${t("app.wallpaper.sgdbBody")}">
                          <span class="plugin-field__label">SteamGridDB</span>
                          <span class="ws-pill" data-ws-status="steamgriddb"></span>
                          <div class="plugin-field__inputs">
                            <input id="wallpaper-steamgriddb-api-key" class="plugin-input" type="password" autocomplete="off" spellcheck="false" placeholder="${t("app.wallpaper.apiKey")}" aria-label="${t("app.wallpaper.sgdbKeyAria")}" />
                          </div>
                        </div>
                        <div class="plugin-field ws-source" title="${t("app.wallpaper.igdbBody")}">
                          <span class="plugin-field__label">IGDB</span>
                          <span class="ws-pill" data-ws-status="igdb"></span>
                          <div class="plugin-field__inputs">
                            <input id="wallpaper-igdb-client-id" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder="${t("app.wallpaper.clientId")}" aria-label="${t("app.wallpaper.igdbIdAria")}" />
                            <input id="wallpaper-igdb-client-secret" class="plugin-input" type="password" autocomplete="off" spellcheck="false" placeholder="${t("app.wallpaper.clientSecret")}" aria-label="${t("app.wallpaper.igdbSecretAria")}" />
                          </div>
                        </div>
                        <div class="plugin-field ws-source" title="${t("app.wallpaper.googleBody")}">
                          <span class="plugin-field__label">Google Images</span>
                          <span class="ws-pill" data-ws-status="google"></span>
                          <div class="plugin-field__inputs">
                            <input id="wallpaper-google-api-key" class="plugin-input" type="password" autocomplete="off" spellcheck="false" placeholder="${t("app.wallpaper.apiKey")}" aria-label="${t("app.wallpaper.googleKeyAria")}" />
                            <input id="wallpaper-google-cse-id" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder="${t("app.wallpaper.engineId")}" aria-label="${t("app.wallpaper.googleEngineAria")}" />
                          </div>
                        </div>
                      </div>
                      <details class="plugin-more ws-advanced">
                        <summary>${t("app.wallpaper.advancedShort")}</summary>
                        <div class="plugin-more__grid ws-advanced__grid">
                          <label>${t("app.wallpaper.termCover")}<input id="wallpaper-search-term-cover" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder='"{name}" box art cover' /></label>
                          <label>${t("app.wallpaper.termKeyArt")}<input id="wallpaper-search-term-landscape" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder='"{name}" key art' /></label>
                          <label>${t("app.wallpaper.termBackground")}<input id="wallpaper-search-term-background" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder='"{name}" wallpaper' /></label>
                          <label>${t("app.wallpaper.termLogo")}<input id="wallpaper-search-term-logo" class="plugin-input" type="text" autocomplete="off" spellcheck="false" placeholder='"{name}" logo transparent' /></label>
                        </div>
                      </details>
                    </section>

                    <section id="wine-settings-panel" class="plugin-detail" aria-labelledby="wine-settings-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon plugin-icon--logo" data-category="compatibility" aria-hidden="true"><img src="/media/plugins/wine.png" alt="" decoding="async" draggable="false" /></span>
                        <div class="plugin-detail__title">
                          <strong id="wine-settings-title">Wine</strong>
                          <span class="plugin-pill" data-category="compatibility">${t("app.pluginCategory.compatibility")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="wine-settings-body" class="wine-settings-body"></div>
                    </section>

                    <section id="nxnative-panel" class="plugin-detail" aria-labelledby="nxnative-panel-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon" data-category="emulation" aria-hidden="true">${icon("gamepad")}</span>
                        <div class="plugin-detail__title">
                          <strong id="nxnative-panel-title">${t("nxnative.name")}</strong>
                          <span class="plugin-pill" data-category="emulation">${t("app.pluginCategory.emulation")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="nxnative-body"></div>
                    </section>

                    <section id="dlss5-panel" class="plugin-detail" aria-labelledby="dlss5-panel-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon plugin-icon--logo" data-category="visuals" aria-hidden="true"><img src="/media/plugins/dlss5.png" alt="" decoding="async" draggable="false" /></span>
                        <div class="plugin-detail__title">
                          <strong id="dlss5-panel-title">${t("dlss5.name")}</strong>
                          <span class="plugin-pill" data-category="visuals">${t("app.pluginCategory.visuals")}</span>
                          <span class="plugin-pill" data-tone="warn">${t("dlss5.experimental")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="dlss5-body"></div>
                    </section>

                    <section id="switch-emulator-panel" class="plugin-detail" aria-labelledby="switch-emulator-panel-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon" data-category="emulation" aria-hidden="true">${icon("gamepad")}</span>
                        <div class="plugin-detail__title">
                          <strong id="switch-emulator-panel-title">${t("emulators.switch.name")}</strong>
                          <span class="plugin-pill" data-category="emulation">${t("app.pluginCategory.emulation")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="switch-emulator-body"></div>
                    </section>

                    <section id="dolphin-panel" class="plugin-detail" aria-labelledby="dolphin-panel-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon" data-category="emulation" aria-hidden="true">${icon("gamepad")}</span>
                        <div class="plugin-detail__title">
                          <strong id="dolphin-panel-title">${t("emulators.dolphin.name")}</strong>
                          <span class="plugin-pill" data-category="emulation">${t("app.pluginCategory.emulation")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="dolphin-body"></div>
                    </section>

                    <section id="custom-emulator-panel" class="plugin-detail" aria-labelledby="custom-emulator-panel-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon" data-category="emulation" aria-hidden="true">${icon("gamepad")}</span>
                        <div class="plugin-detail__title">
                          <strong id="custom-emulator-panel-title">${t("emulators.custom.name")}</strong>
                          <span class="plugin-pill" data-category="emulation">${t("app.pluginCategory.emulation")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="custom-emulator-body"></div>
                    </section>

                    <!-- A registry plugin's detail (plugin-managed): version,
                         source, status, Update and Uninstall. Game streaming
                         adds its guided setup right under it. -->
                    <section id="plugin-managed-panel" class="plugin-detail" hidden></section>

                    <section id="gamestream-setup-panel" class="plugin-detail plugin-detail--setup" aria-labelledby="gamestream-setup-title" hidden>
                      <header class="plugin-detail__header">
                        <button type="button" class="plugin-back-button" data-plugin-back aria-label="${t("app.plugins.backAria")}">${icon("chevron-left")}</button>
                        <span class="plugin-icon plugin-icon--logo" data-category="streaming" aria-hidden="true"><img src="/media/plugins/moonlight.png" alt="" decoding="async" draggable="false" /></span>
                        <div class="plugin-detail__title">
                          <strong id="gamestream-setup-title">${t("app.purpose.streaming")}</strong>
                          <span class="plugin-pill" data-category="streaming">${t("app.pluginCategory.streaming")}</span>
                        </div>
                        <div class="plugin-detail__actions"></div>
                      </header>
                      <div id="gamestream-setup-body"></div>
                    </section>

                    <!-- Runner profiles ("Add an emulator") open inside the
                         detail of the plugin that provides the runner. -->
                    <section id="runners-panel" class="plugin-detail plugin-detail--runners" aria-labelledby="runners-panel-title" hidden>
                      <p id="runners-panel-title" class="plugin-detail__section">${t("app.plugins.profiles")}</p>
                      <div id="runners-panel-body"></div>
                    </section>
                  </div>
                </div>

                <div id="plugins-catalog-group" class="plugins-group plugins-group--catalog">
                  <div class="plugins-group__header">
                    <h2 class="plugins-group__title">${t("app.plugins.catalogue")}</h2>
                    <div class="plugins-group__controls">
                      <label class="plugins-search">
                        ${icon("search")}
                        <input id="plugins-catalog-search" type="search" class="plugins-search__input" placeholder="${t("app.plugins.searchPlaceholder")}" aria-label="${t("app.plugins.searchAria")}" />
                      </label>
                    </div>
                    <div class="plugins-group__header-actions">
                      <button type="button" class="plugin-install-button plugins-group__add" data-plugin-install-file title="${t("app.plugins.installFile")}" aria-label="${t("app.plugins.installFile")}">${icon("folder")}<span>${t("app.plugins.addPlugin")}</span></button>
                      <button type="button" class="settings-button settings-button--quiet plugins-group__action" data-plugin-refresh-registry title="${t("app.plugins.refresh")}" aria-label="${t("app.plugins.refresh")}">${icon("refresh")}</button>
                    </div>
                  </div>
                  <div id="plugins-catalog-filters" class="plugins-filters" hidden></div>
                  <div id="plugins-catalog-list" class="plugins-catalog"></div>
                  <p id="plugins-catalog-empty" class="settings-hint" hidden>${t("app.plugins.noMatch")}</p>
                </div>
              </section>
            </section>

            <section class="settings-panel" role="tabpanel" id="settings-panel-data" data-settings-panel="data" aria-labelledby="settings-tab-data" tabindex="0" hidden>
              <!-- The host measures only what it can rebuild (the derived
                   cache), so the total is that and one bar, not a breakdown. -->
              <div class="settings-card storage-total" data-settings-searchable>
                <p class="storage-total__figure"><strong id="derived-cache-size">${formatDataSize(0)}</strong><span>${t("app.data.inCache")}</span></p>
                <span class="storage-bar" aria-hidden="true"><span id="derived-cache-bar" class="storage-bar__fill"></span></span>
              </div>
              <div class="settings-card storage-actions" data-settings-searchable>
                <div class="settings-row">
                  <div class="settings-row__copy">
                    <strong>${t("app.data.cacheTitle")}</strong>
                    <small>${t("app.data.cacheHint")}</small>
                  </div>
                  <button id="clear-derived-cache" type="button" class="plugin-install-button" data-settings-action="clear-derived">${t("app.data.clear")}</button>
                </div>
                <div id="quiky-cache-row" class="settings-row">
                  <div class="settings-row__copy">
                    <strong>${t("app.data.quikyCacheTitle")}</strong>
                    <small id="quiky-cache-hint">${t("app.data.quikyCacheEmpty")}</small>
                  </div>
                  <button id="clear-quiky-cache" type="button" class="plugin-install-button" data-settings-action="clear-quiky-cache" disabled>${t("app.data.clear")}</button>
                </div>
                <div id="data-folder-row" class="settings-row">
                  <div class="settings-row__copy">
                    <strong>${t("app.data.folder")}</strong>
                  </div>
                  <button id="open-data-folder" type="button" class="plugin-install-button" data-settings-action="open-data-folder">${t("app.data.open")}</button>
                </div>
              </div>
              <p class="storage-safe"><span class="storage-pill">${t("app.data.safe")}</span></p>
            </section>

            <section class="settings-panel" role="tabpanel" id="settings-panel-about" data-settings-panel="about" aria-labelledby="settings-tab-about" tabindex="0" hidden>
              <div class="settings-card about-hero" data-settings-searchable>
                <img class="about-hero__mark" src="/media/orivo-ring-icon.png" alt="" />
                <div class="about-hero__copy">
                  <strong class="about-hero__title">Orivo <span id="about-app-version">${typeof __APP_VERSION__ === "string" ? __APP_VERSION__ : ""}</span></strong>
                  <div id="updates-row" class="about-hero__update">
                    <small id="update-status" class="update-status"></small>
                    <div id="update-progress" class="update-progress" role="progressbar" aria-label="${t("app.about.updateProgress")}" aria-valuemin="0" aria-valuemax="100" hidden>
                      <span class="update-progress__fill"></span>
                    </div>
                  </div>
                </div>
                <button id="check-updates-button" type="button" class="plugin-install-button about-hero__action" data-settings-action="check-updates">${t("app.update.check")}</button>
              </div>
              <div id="about-news" class="settings-card about-news" data-settings-searchable hidden>
                <p id="about-news-title" class="about-news__title"></p>
                <ul id="about-news-list" class="about-news__list"></ul>
              </div>
              <div class="settings-card about-links" data-settings-searchable>
                <button type="button" class="about-link" data-about-page="releases">
                  <span>${t("app.about.allNews")}</span>${icon("chevron-right")}
                </button>
                <details class="about-licences">
                  <summary class="about-link" data-nav-focusable>
                    <span>${t("app.about.licences")}</span>${icon("chevron-right")}
                  </summary>
                  <ul class="settings-attributions">
                    <li>${t("app.about.steamTrademark")}</li>
                    <li>${t("app.about.wine")}</li>
                    <li>${t("app.about.dxvk")}</li>
                    <li>${t("app.about.listings")}</li>
                  </ul>
                </details>
                <button type="button" class="about-link" data-about-page="new-issue">
                  <span>${t("app.about.report")}</span>${icon("chevron-right")}
                </button>
              </div>
              <p class="about-reset">
                <button type="button" class="settings-button about-reset__button" data-settings-action="reset-preferences">${t("app.about.reset")}</button>
              </p>
            </section>
          </div>
        </main>
      </div>

      <div id="app-page-not-found" class="app-page app-page--scroll app-page--not-found">
        <main class="not-found">
          <p class="not-found__code">404</p>
          <h1 class="not-found__title">${t("app.notFound.title")}</h1>
          <p id="not-found-detail" class="not-found__detail"></p>
          <button type="button" class="settings-button settings-button--primary" data-app-action="go-library">${t("app.notFound.back")}</button>
        </main>
      </div>

      <p id="toast" class="toast" role="status" aria-live="polite"></p>
      </div>

      <!-- Starting a game. A task, not a page: it stands over the whole shell,
           topbar included, while a game starts, and the shell behind it is
           inert until it has gone. Built from the game on each launch
           (src/launch-splash.ts). -->
      <div id="launch-splash" class="launch-splash" role="status" aria-live="polite" hidden></div>
  `;
}
