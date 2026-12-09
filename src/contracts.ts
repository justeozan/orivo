export type GameId = string;

/**
 * A store Orivo can sign into and read an owned library from. These tokens are
 * the single vocabulary shared by the backend's launch targets, the Sources
 * list and the source badge, so a game can never be labelled by one name and
 * launched by another.
 */
export type ConnectedSource =
  "epic" | "gog" | "ubisoft" | "xbox" | "microsoft-store" | "instant-gaming";

export type GameSource =
  "steam" | "wine" | "local" | "showcase" | "store" | "android" | ConnectedSource;

/**
 * How a store proves who you are. `token` stores an OAuth credential in the
 * system keychain and syncs in the background afterwards; `session` has no
 * account API at all, so its sign-in window stays signed in and each sync runs
 * inside it. The UI says which, because the two feel different to use.
 */
export type SourceConnectStyle = "token" | "session";

export interface SourceAccountStatus {
  provider: ConnectedSource;
  label: string;
  description: string;
  connected: boolean;
  accountLabel: string;
  style: SourceConnectStyle;
  /** Other sources that share this one's sign-in (Xbox and Microsoft Store). */
  sharesSignInWith: ConnectedSource[];
  launchable: boolean;
}

export interface SourceSyncResult {
  provider: ConnectedSource;
  label: string;
  totalGames: number;
  importedGames: number;
  updatedGames: number;
  /** Entries the store returned that Orivo could not read. Never hidden. */
  skippedGames: number;
}
export type StoreProvider =
  | "steam"
  | "instant-gaming"
  | "epic"
  | "gog"
  | "humble"
  | "fanatical"
  | "green-man-gaming"
  | "ubisoft"
  | "microsoft"
  | "playstation"
  | "nintendo"
  | "apple"
  | "google-play";

/**
 * What the shopper filters on. A provider is a shop; a platform is the machine
 * the game runs on. One platform is served by several providers, so the two
 * stay separate: the filter bar speaks platforms, the price logic speaks
 * providers.
 */
export type StorePlatform =
  "pc" | "playstation" | "xbox" | "switch" | "emulators";

/**
 * A storefront the Store has a tab for, and the one a game can be exclusive
 * to. Consoles are named by their maker's store (Nintendo, not Switch): the
 * tab sells for every machine that store serves.
 */
export type StoreBrand = "playstation" | "xbox" | "nintendo" | "steam" | "epic";

/**
 * A Store tab, as `?store=` carries it: every exclusive (`all`), one brand, or
 * a tab a plugin added (`plugin:<plugin id>` or `plugin:<plugin id>:<key>`).
 */
export type StoreTabId = "all" | StoreBrand | `plugin:${string}`;

export type ProviderHealth =
  "available" | "degraded" | "unavailable" | "not-configured";
export type StoreCategory =
  | "for-you"
  | "good-for-brain"
  | "short-sessions"
  | "strong-stories"
  | "relaxing"
  | "all-games";

export type SettingsSection =
  "general" | "libraries" | "plugins" | "data" | "about";

export type GameMediaKind = "wallpaper" | "video" | "icon" | "cover";

export interface GameMediaView {
  id: string;
  kind: GameMediaKind;
  title: string;
  previewUrl: string;
  posterUrl?: string;
  origin: "bundled" | "provider" | "imported" | "downloaded";
  selected: boolean;
  availableOffline: boolean;
  /**
   * The card slot this image was picked for. Every picked image is stored with
   * the `wallpaper` kind, so this is what tells a logo from a background.
   * Absent on records saved before it existed; see `inferMediaRole`.
   */
  role?: WallpaperCategory;
  /** Pixel size, only when the search that found the image reported it. */
  width?: number;
  height?: number;
}

export type WallpaperSearchPhase = "ready" | "error";

/**
 * The shape of artwork a row asks for. A search is scoped to exactly one:
 * the picker fills each row from its own request, so a wide screenshot can
 * never land in the portrait cover row.
 *
 * - `cover`     portrait box art, ~2:3
 * - `landscape` wide key art
 * - `background` atmospheric backgrounds
 * - `logo`      the game's wordmark on transparency, drawn over the hero —
 *               having it as its own row is what lets the other three prefer
 *               artwork with no title burned into it
 */
export type WallpaperCategory = "cover" | "landscape" | "background" | "logo";

export const WALLPAPER_CATEGORIES: readonly WallpaperCategory[] = [
  "cover",
  "landscape",
  "background",
  "logo",
];

/** One result in a wallpaper search, addressable only by its opaque id. */
export interface WallpaperCandidateView {
  id: string;
  title: string;
  thumbnailUrl: string;
  category: WallpaperCategory;
  /** Reported pixel size of the full image; absent when nothing measured it. */
  width?: number;
  height?: number;
}

/**
 * One row's answer. There is no source on it: a row is filled from every
 * provider at once and merged, so naming one would be a lie about where its
 * tiles came from.
 */
export interface WallpaperSearchView {
  phase: WallpaperSearchPhase;
  category: WallpaperCategory;
  query: string;
  message: string;
  candidates: WallpaperCandidateView[];
}

/** API keys for the optional wallpaper sources, stored by Orivo on disk. */
export interface WallpaperCredentials {
  igdbClientId: string;
  igdbClientSecret: string;
  googleApiKey: string;
  googleCseId: string;
  /**
   * Optional. SteamGridDB is the one source with 4K-class art for all three
   * library roles, so "Reset the covers" prefers it when a key is present and
   * falls back to Steam's official artwork when it is not.
   */
  steamgriddbApiKey: string;
  /**
   * Per-row search term templates for the keyword-driven sources, the way
   * Playnite exposes one search term per media field. `{name}` expands to the
   * game; empty means "use Orivo's default", so a user who never opens this
   * form still gets the tuned query rather than a blank one.
   */
  searchTermCover: string;
  searchTermLandscape: string;
  searchTermBackground: string;
  searchTermLogo: string;
}

/** What each term box shows when the user has not overridden it. */
export const DEFAULT_WALLPAPER_SEARCH_TERMS: Readonly<
  Record<WallpaperCategory, string>
> = {
  cover: '"{name}" box art cover',
  landscape: '"{name}" key art',
  background: '"{name}" wallpaper',
  logo: '"{name}" logo transparent',
};

export type WallpaperCredentialsUpdate = Partial<WallpaperCredentials>;

export interface StoreOffer {
  id: string;
  gameId: GameId;
  provider: StoreProvider;
  providerLabel: string;
  priceMinor: number | null;
  currency: string | null;
  region: string;
  verifiedAt: string | null;
  availability: "available" | "unavailable" | "unknown";
  stale: boolean;
}

export interface ProviderStatus {
  provider: StoreProvider;
  label: string;
  health: ProviderHealth;
  message: string;
  refreshedAt: string | null;
}

/** One "fit" read-out row on a Store card: a French label and a 1-5 strength. */
export interface StoreFitStat {
  label: string;
  value: number;
}

/** One row of the hero's right-hand panel. */
export interface StoreHighlight {
  icon: string;
  title: string;
  text: string;
}

/**
 * Editorial copy Orivo writes about a game, keyed by game id and merged onto
 * whatever the catalog returns. It is presentation only: it never influences
 * ranking, and a game without an entry still renders from its own facts.
 */
export interface StoreCuration {
  genres: string[];
  duration: string;
  mode: string;
  stats: StoreFitStat[];
  tagline: string;
  heroTitle: string;
  heroLead: string;
  highlights: StoreHighlight[];
  categories: StoreCategory[];
  platforms: StorePlatform[];
}

export type CompatibilityRating = "perfect" | "playable" | "runs" | "unplayable";

export type CompatibilityMethod =
  | "native"
  | "rosetta-2"
  | "wine"
  | "crossover"
  | "parallels"
  | "ios-app"
  | "proton"
  | "nxnative"
  | "ryujinx"
  | "citron";

export type CompatibilitySource =
  | "apple-gaming-wiki"
  | "protondb"
  | "switch-emulators"
  | "platform";

export interface HostMachineProfile {
  os: "macos" | "windows" | "linux" | "ios" | "android" | "other";
  arch: string;
  appleSilicon: boolean;
  chip?: string | null;
  chipFamily?: string | null;
  memoryGb?: number | null;
  osVersion?: string | null;
  model?: string | null;
  label: string;
}

export interface CompatibilityMethodEntry {
  method: CompatibilityMethod;
  rating: CompatibilityRating;
}

export interface CompatibilityDeviceReport {
  device: string;
  method?: string | null;
  framerate?: string | null;
  resolution?: string | null;
  settings?: string | null;
}

/**
 * Compatibility verdict evaluated against the user's remembered machine from
 * AppleGamingWiki (macOS), ProtonDB (Linux), or declared platform support.
 */
export interface GameCompatibility {
  rating: CompatibilityRating;
  method: CompatibilityMethod;
  source: CompatibilitySource;
  sourceLabel: string;
  machineLabel: string;
  methods?: CompatibilityMethodEntry[];
  matchedReport?: CompatibilityDeviceReport | null;
  wikiPage?: string | null;
}

export interface GameSummary {
  id: GameId;
  title: string;
  source: GameSource;
  shortDescription: string;
  coverUrl: string;
  heroUrl: string;
  landscapeUrl: string;
  /** Transparent wordmark; when empty or broken the title text stands. */
  logoUrl?: string;
  genres: string[];
  tags: string[];
  supportedPlatforms: Array<"windows" | "macos" | "linux" | "ios" | "android">;
  /**
   * Every Store platform the game is available on, as the shell merged it from
   * offers, declared builds, the curator and the IGDB platform lookup. Absent
   * when nothing is known.
   */
  availablePlatforms?: StorePlatform[];
  owned: boolean;
  launchable: boolean;
  wishlisted: boolean;
  playTimeSeconds: number;
  lastPlayedAt: string | null;
  recommendationReasons: string[];
  offers: StoreOffer[];
  /** Present only for Store games Orivo has written editorial copy for. */
  curation?: StoreCuration;
  /**
   * The one brand this game is exclusive to. A console brand: sold on that
   * maker's consoles and no other maker's (a PC version allowed). Steam or
   * Epic: on PC, sold through that storefront and no other (console versions
   * allowed). Absent for everything else, and for any game nobody has checked:
   * an exclusive is a curated, sourced fact, never inferred
   * (`docs/store-exclusives.md`).
   */
  exclusiveTo?: StoreBrand;
  /**
   * Screenshots for the Store's detail view, landscape, best first. Absent
   * when the catalogue has none; the detail then cycles the art it has.
   */
  gallery?: string[];
  /**
   * The critics' aggregate (Metacritic or OpenCritic, 0–100), as published.
   * Absent when there is none: the Store ranks on it and never invents one.
   */
  criticScore?: number;
  /**
   * Compatibility verdict for the user's remembered computer, when known.
   * Absent when no source has answered yet or the game is untested.
   */
  compatibility?: GameCompatibility | null;
}

export interface GameDetailView extends GameSummary {
  about: string;
  developer: string | null;
  publisher: string | null;
  releaseDate: string | null;
  features: string[];
  achievements: {
    unlocked: number;
    total: number;
    /** Badge art is optional: no store Orivo talks to publishes it yet, and
     *  the panel names an achievement rather than picturing it. */
    items: Array<{ id: string; title: string; iconUrl?: string }>;
  } | null;
  media: GameMediaView[];
  relatedGames: GameSummary[];
  /**
   * Whether the store's own client has this game on this machine. `unknown` is
   * distinct from `not-installed`: a store with no local client to ask cannot
   * tell us, and the UI must not claim otherwise.
   */
  installState: "installed" | "installing" | "not-installed" | "unknown";
  /** 0-100, present only while a download is running. */
  installPercent: number | null;
  /** Whether the game ships a build that runs natively on macOS. */
  macCompatibility: "native" | "not-native" | "unknown";
  /** The OS this copy of Orivo runs on, stamped by the backend so fit is
   *  judged against this machine rather than against macOS. */
  hostPlatform: "windows" | "macos" | "linux" | "other";
  primaryAction:
    | "play"
    | "install-steam"
    | "install-epic"
    | "configure-wine"
    | "locate"
    | "view-offer"
    | "open-plugin-page"
    | "unavailable";
  /**
   * Set only for a game a plugin's Store tab lists, which the library does not
   * own: the tab's name and the plugin's own quote. Absent for every other game.
   */
  pluginOffer?: PluginOffer | null;
}

/** A plugin's game as its Store tab presents it. The page opens in the browser. */
export interface PluginOffer {
  /** The plugin's Store tab name: the only shop name Orivo has for it. */
  label: string;
  price: {
    currency: string;
    amountMinor: number;
    regularAmountMinor: number | null;
  } | null;
}

/**
 * What the local Epic Games Launcher reports for one owned entitlement. Epic
 * publishes no download-progress API, so `percent` is measured from the bytes
 * on disk against the size the launcher recorded, and never reaches 100 until
 * the launcher itself marks the install complete.
 */
export interface EpicInstallStatus {
  appName: string;
  state: "not-installed" | "installing" | "installed";
  percent: number;
  installedBytes: number;
  totalBytes: number;
  installPath: string | null;
}

export type AppRoute =
  | { page: "library" }
  | {
      page: "store";
      /** `?store=`: every exclusive, one brand, or a plugin's tab. */
      store: StoreTabId;
      query: string;
    }
  | { page: "game"; gameId: GameId; from: "library" | "store" | null }
  | { page: "settings"; section: SettingsSection; attachGameId: GameId | null }
  | { page: "me" }
  | { page: "not-found"; path: string };

export interface PageRestoreState {
  scrollTop: number;
  focusKey: string | null;
  selectedGameId?: GameId;
  query?: string;
  filters?: string[];
}
