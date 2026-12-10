import type {
  AppRoute,
  GameDetailView,
  GameId,
  GameMediaKind,
  GameMediaView,
  GameSummary,
  PageRestoreState,
  PluginOffer,
  StoreOffer,
  StoreProvider,
  WallpaperCandidateView,
  WallpaperCategory,
  WallpaperSearchPhase,
  WallpaperSearchView,
} from "./contracts";
import { currentLanguage, t } from "./i18n";
import { normalizeGameCompatibility } from "./compatibility";
import { WALLPAPER_CATEGORIES } from "./contracts";
import { displayTitle } from "./game-title";
import { backgroundMedia } from "./media-role";
import type { IconName } from "./icons";
import { playportTakes } from "./playport";
import { formatMinorPrice, formatPrice, isOfferStale, offerCaption } from "./store-model";

/* -------------------------------------------------------------------------- */
/* Types                                                                       */
/* -------------------------------------------------------------------------- */

export type GameDetailPhase =
  "idle" | "loading" | "ready" | "not-found" | "offline" | "error";

export type GameDetailPrimaryAction = GameDetailView["primaryAction"];

/**
 * Friends and activity are not part of the shipped backend DTO yet. They are
 * modelled as optional extras so the page can render them the day the backend
 * sends them, and render nothing at all until then.
 */
export interface GameDetailFriend {
  id: string;
  name: string;
  avatarUrl: string;
  status: string;
}

export interface GameDetailActivityEntry {
  id: string;
  actorName: string;
  summary: string;
  detail: string;
  avatarUrl: string;
  occurredAt: string | null;
}

export interface GameDetailSocialExtras {
  friends?: GameDetailFriend[];
  activity?: GameDetailActivityEntry[];
  /** Editorial star rating out of 5, shown in the hero meta row. */
  rating?: number;
  /** Aggregate positive-review percentage, shown in the hero meta row. */
  reviewPercent?: number;
}

/**
 * One category row's own results. `phase` is `"idle"` until that row's first
 * search runs, then it mirrors the backend's `ready | error` phases. Each row
 * searches, pages and fails independently, so an empty Cover row never blanks
 * the Background row beside it.
 */
export interface WallpaperCategoryState {
  phase: "idle" | WallpaperSearchPhase;
  message: string;
  candidates: WallpaperCandidateView[];
  busy: boolean;
  /** Offset the last search started from; also the next "search more" offset. */
  offset: number;
  /** Whether another "search more" could still yield new candidates. */
  hasMore: boolean;
}

/**
 * Wallpaper search, split by the shape of artwork each row wants. The dialog
 * shows one row per category and fills each from its own scoped request, which
 * is what keeps a 16:9 screenshot out of the portrait Cover row.
 */
export interface WallpaperSearchState {
  open: boolean;
  query: string;
  /**
   * The row the user has narrowed to via the chips, or `null` for every row.
   * There is no source alongside it: each row is filled from every provider at
   * once, so there is nothing left to choose between.
   */
  focus: WallpaperCategory | null;
  /**
   * The Background row's "4K only" toggle. Off by default (the row then takes
   * anything from 1920 wide, 4K first). It lives here, and survives switching
   * games, so the choice holds for the whole session instead of resetting every
   * time the picker opens.
   */
  backgroundOnly4k: boolean;
  categories: Record<WallpaperCategory, WallpaperCategoryState>;
  /** The slide currently shown in the dialog: a candidate id or a media id. */
  activeId: string | null;
}

export function createWallpaperCategoryState(): WallpaperCategoryState {
  return {
    phase: "idle",
    message: "",
    candidates: [],
    busy: false,
    offset: 0,
    hasMore: false,
  };
}

function createWallpaperCategories(): Record<
  WallpaperCategory,
  WallpaperCategoryState
> {
  return {
    cover: createWallpaperCategoryState(),
    landscape: createWallpaperCategoryState(),
    background: createWallpaperCategoryState(),
    logo: createWallpaperCategoryState(),
  };
}

/** Replaces one row, leaving the other two identical by reference. */
function updateWallpaperCategory(
  search: WallpaperSearchState,
  category: WallpaperCategory,
  row: WallpaperCategoryState,
): WallpaperSearchState {
  return { ...search, categories: { ...search.categories, [category]: row } };
}

/** Every candidate the dialog currently holds, in row order. */
export function allWallpaperCandidates(
  search: WallpaperSearchState,
): WallpaperCandidateView[] {
  return WALLPAPER_CATEGORIES.flatMap(
    (category) => search.categories[category].candidates,
  );
}

export type GameDetailViewModel = GameDetailView & GameDetailSocialExtras;

export interface GameDetailPageState {
  phase: GameDetailPhase;
  gameId: GameId | null;
  from: "library" | "store" | null;
  detail: GameDetailViewModel | null;
  media: GameMediaView[];
  activeMediaKind: GameMediaKind;
  /** Preview-only selection. Never persisted until `Apply` succeeds. */
  previewMediaId: string | null;
  /** Last selection known to be persisted by the backend. */
  appliedMediaId: string | null;
  mediaBusy: boolean;
  mediaError: string;
  wallpaperSearch: WallpaperSearchState;
  aboutExpanded: boolean;
  statusMessage: string;
  errorMessage: string;
  activeRequestId: number;
  pendingRestore: PageRestoreState | null;
}

export type GameDetailPageAction =
  | {
      type: "activate";
      gameId: GameId;
      from: "library" | "store" | null;
      online: boolean;
      restore: PageRestoreState | null;
    }
  | { type: "request-started"; requestId: number }
  | {
      type: "detail-loaded";
      requestId: number;
      detail: GameDetailViewModel | null;
    }
  | {
      type: "request-failed";
      requestId: number;
      message: string;
      offline: boolean;
    }
  | { type: "media-kind-changed"; kind: GameMediaKind }
  | { type: "media-previewed"; mediaId: string }
  | { type: "media-busy-changed"; busy: boolean }
  | { type: "media-committed"; media: GameMediaView[] }
  | { type: "media-imported"; media: GameMediaView[] }
  | { type: "media-failed"; message: string }
  | { type: "wallpaper-search-opened" }
  | { type: "wallpaper-search-closed" }
  | { type: "wallpaper-search-query-changed"; query: string }
  | { type: "wallpaper-search-focus-changed"; focus: WallpaperCategory | null }
  | { type: "wallpaper-background-4k-changed"; only4k: boolean }
  | {
      type: "wallpaper-search-started";
      category: WallpaperCategory;
      more?: boolean;
    }
  | {
      type: "wallpaper-search-results";
      category: WallpaperCategory;
      results: WallpaperSearchView;
    }
  | {
      type: "wallpaper-search-failed";
      category: WallpaperCategory;
      message: string;
    }
  | { type: "wallpaper-slide-changed"; slideId: string | null }
  | { type: "wishlist-changed"; wishlisted: boolean }
  | { type: "about-toggled" }
  | { type: "status-changed"; message: string }
  | { type: "connectivity-changed"; online: boolean };

export interface GameDetailMediaKindOption {
  id: GameMediaKind;
  label: string;
}

export interface GameDetailFact {
  id: string;
  icon: IconName | null;
  text: string;
  /** `accent` tints the icon and value with the lavender accent (rating, score). */
  tone?: "default" | "accent";
}

export interface PrimaryActionDescriptor {
  /**
   * The host's action, or `store-choices` where the page makes one the host
   * left unavailable: a GOG or Epic game on iOS, while Playport is installed.
   */
  kind: GameDetailPrimaryAction | "store-choices";
  label: string;
  /** What the shop asks, printed inside the button beside its label. */
  price?: string;
  /**
   * 0-100 while a download runs. The button fills to this, which is why the
   * status row no longer repeats the number as a chip.
   */
  progress?: number | null;
  icon: IconName;
  intent:
    | "play"
    | "navigate"
    | "open-offer"
    | "open-plugin-page"
    | "install-epic"
    | "install-epic-pc-menu"
    | "store-choices"
    | "locate"
    | "none";
  route: AppRoute | null;
  offerId: string | null;
  disabled: boolean;
  hint: string;
}

export type GameDetailSection =
  | "gallery"
  | "about"
  | "info"
  | "features"
  | "achievements"
  | "friends"
  | "activity"
  | "related";

/* -------------------------------------------------------------------------- */
/* Constants                                                                   */
/* -------------------------------------------------------------------------- */

export const GAME_MEDIA_KINDS: readonly GameDetailMediaKindOption[] = [
  { id: "wallpaper", label: t("detail.media.wallpaper") },
  { id: "video", label: t("detail.media.video") },
  { id: "icon", label: t("detail.media.icon") },
  { id: "cover", label: t("detail.media.cover") },
];

const MEDIA_KIND_IDS: readonly GameMediaKind[] = GAME_MEDIA_KINDS.map(
  (option) => option.id,
);
const MEDIA_ORIGINS: readonly GameMediaView["origin"][] = [
  "bundled",
  "provider",
  "imported",
  "downloaded",
];
const INSTALL_STATES: readonly GameDetailView["installState"][] = [
  "installed",
  "installing",
  "not-installed",
  "unknown",
];
const MAC_COMPATIBILITIES: readonly GameDetailView["macCompatibility"][] = [
  "native",
  "not-native",
  "unknown",
];
const PRIMARY_ACTIONS: readonly GameDetailPrimaryAction[] = [
  "play",
  "install-steam",
  "install-epic",
  "configure-wine",
  "locate",
  "view-offer",
  "open-plugin-page",
  "unavailable",
];
/**
 * Every shop the Store names, so a game's page names a shop as its card does.
 * A provider missing here would be shown as Steam, which is a lie.
 */
const STORE_PROVIDERS: readonly StoreProvider[] = [
  "steam",
  "instant-gaming",
  "epic",
  "gog",
  "humble",
  "fanatical",
  "green-man-gaming",
  "ubisoft",
  "microsoft",
  "playstation",
  "nintendo",
  "apple",
  "google-play",
];
const HOST_PLATFORMS: readonly GameDetailView["hostPlatform"][] = [
  "windows",
  "macos",
  "linux",
  "other",
];

/** The desktop OSes, named the way a sentence says them. */
export const HOST_NAMES: Record<string, string> = {
  windows: "Windows",
  macos: "macOS",
  linux: "Linux",
};

/** Restore-state encoding. `PageRestoreState.filters` is a plain string list. */
export const RESTORE_KIND_PREFIX = "kind:";
export const RESTORE_MEDIA_PREFIX = "media:";

/** About copy longer than this gets a "Read more" disclosure. */
export const ABOUT_CLAMP_THRESHOLD = 260;

/* -------------------------------------------------------------------------- */
/* Defensive normalisation                                                     */
/* -------------------------------------------------------------------------- */

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function text(value: unknown, fallback = ""): string {
  return typeof value === "string" && value.trim() ? value : fallback;
}

function optionalText(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value : null;
}

function stringList(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter(
    (entry): entry is string =>
      typeof entry === "string" && entry.trim() !== "",
  );
}

/**
 * Runtime/install-state mentions ("wine-staging", "incompatible for macos",
 * "installed") that the primary Play button already conveys. They are stripped
 * during normalisation so no badge or feature row ever repeats them.
 */
const RUNTIME_STATE_LABEL = /wine[\s_-]?staging|incompatible|installed/i;

function visibleLabels(values: string[]): string[] {
  return values.filter((value) => !RUNTIME_STATE_LABEL.test(value));
}

function wholeNumber(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) && value > 0
    ? Math.floor(value)
    : 0;
}

function oneOf<T extends string>(
  value: unknown,
  allowed: readonly T[],
  fallback: T,
): T {
  return typeof value === "string" &&
    (allowed as readonly string[]).includes(value)
    ? (value as T)
    : fallback;
}

/** A screenshot from the game's store page. */
export interface StoreScreenshotView {
  thumbUrl: string;
  fullUrl: string;
}

/**
 * A store-page trailer. Any of the three files may be missing: Steam does not
 * publish the same formats for every title, so playback picks what exists.
 */
export interface StoreMovieView {
  title: string;
  thumbUrl: string;
  mp4Url?: string;
  webmUrl?: string;
  hlsUrl?: string;
}

/** What the game's store page shows: trailers and screenshots, in store order. */
export interface StoreMediaView {
  screenshots: StoreScreenshotView[];
  movies: StoreMovieView[];
}

/** A store answer is optional decoration, so anything unreadable is dropped. */
export function normaliseStoreMedia(value: unknown): StoreMediaView {
  if (!isRecord(value)) return { screenshots: [], movies: [] };
  const screenshots: StoreScreenshotView[] = [];
  if (Array.isArray(value.screenshots)) {
    for (const entry of value.screenshots) {
      if (!isRecord(entry)) continue;
      const fullUrl = text(entry.fullUrl);
      if (!fullUrl) continue;
      screenshots.push({ fullUrl, thumbUrl: text(entry.thumbUrl, fullUrl) });
    }
  }
  const movies: StoreMovieView[] = [];
  if (Array.isArray(value.movies)) {
    for (const entry of value.movies) {
      if (!isRecord(entry)) continue;
      const movie: StoreMovieView = {
        title: text(entry.title, t("detail.fallback.trailer")),
        thumbUrl: text(entry.thumbUrl),
      };
      const mp4Url = optionalText(entry.mp4Url);
      const webmUrl = optionalText(entry.webmUrl);
      const hlsUrl = optionalText(entry.hlsUrl);
      if (mp4Url) movie.mp4Url = mp4Url;
      if (webmUrl) movie.webmUrl = webmUrl;
      if (hlsUrl) movie.hlsUrl = hlsUrl;
      if (!storeMovieSource(movie)) continue;
      movies.push(movie);
    }
  }
  return { screenshots, movies };
}

/**
 * The file a trailer plays. MP4 first: every WebView plays it. WebM next, and
 * HLS last because only WebKit plays it natively.
 */
export function storeMovieSource(movie: StoreMovieView): string | null {
  return movie.mp4Url ?? movie.webmUrl ?? movie.hlsUrl ?? null;
}

export function normaliseGameMedia(value: unknown): GameMediaView[] {
  if (!Array.isArray(value)) return [];
  const seen = new Set<string>();
  const media: GameMediaView[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) continue;
    const id = text(entry.id);
    const previewUrl = text(entry.previewUrl);
    if (!id || !previewUrl || seen.has(id)) continue;
    if (
      typeof entry.kind !== "string" ||
      !(MEDIA_KIND_IDS as readonly string[]).includes(entry.kind)
    ) {
      continue;
    }
    seen.add(id);
    const item: GameMediaView = {
      id,
      kind: entry.kind as GameMediaKind,
      title: text(entry.title, t("detail.fallback.untitledMedia")),
      previewUrl,
      origin: oneOf(entry.origin, MEDIA_ORIGINS, "provider"),
      selected: entry.selected === true,
      availableOffline: entry.availableOffline === true,
    };
    const posterUrl = optionalText(entry.posterUrl);
    if (posterUrl) item.posterUrl = posterUrl;
    // Absent on records saved before the role and size were stored; an unknown
    // value is dropped rather than guessed at.
    if (
      typeof entry.role === "string" &&
      (WALLPAPER_CATEGORIES as readonly string[]).includes(entry.role)
    ) {
      item.role = entry.role as WallpaperCategory;
    }
    const mediaWidth = wholeNumber(entry.width);
    const mediaHeight = wholeNumber(entry.height);
    if (mediaWidth > 0 && mediaHeight > 0) {
      item.width = mediaWidth;
      item.height = mediaHeight;
    }
    media.push(item);
  }
  return media;
}

function normaliseWallpaperCategory(
  value: unknown,
  fallback: WallpaperCategory,
): WallpaperCategory {
  return oneOf(value, WALLPAPER_CATEGORIES, fallback);
}

function normaliseWallpaperCandidates(
  value: unknown,
  category: WallpaperCategory,
): WallpaperCandidateView[] {
  if (!Array.isArray(value)) return [];
  const seen = new Set<string>();
  const candidates: WallpaperCandidateView[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) continue;
    const id = text(entry.id);
    const thumbnailUrl = text(entry.thumbnailUrl);
    if (!id || !thumbnailUrl || seen.has(id)) continue;
    seen.add(id);
    const candidate: WallpaperCandidateView = {
      id,
      title: text(entry.title, t("detail.media.wallpaper")),
      thumbnailUrl,
      // A candidate inherits the row it was fetched for unless it says
      // otherwise, so a backend that omits the field still lands correctly.
      category: normaliseWallpaperCategory(entry.category, category),
    };
    // Both or neither: half a size cannot name a quality.
    const width = wholeNumber(entry.width);
    const height = wholeNumber(entry.height);
    if (width > 0 && height > 0) {
      candidate.width = width;
      candidate.height = height;
    }
    candidates.push(candidate);
  }
  return candidates;
}

export function normaliseWallpaperSearch(
  value: unknown,
  category: WallpaperCategory = "background",
): WallpaperSearchView {
  if (!isRecord(value)) {
    return {
      phase: "error",
      category,
      query: "",
      message: "",
      candidates: [],
    };
  }
  const resolved = normaliseWallpaperCategory(value.category, category);
  return {
    phase: oneOf(value.phase, ["ready", "error"] as const, "error"),
    category: resolved,
    query: text(value.query),
    message: text(value.message),
    candidates: normaliseWallpaperCandidates(value.candidates, resolved),
  };
}

function normaliseSummary(value: unknown): GameSummary | null {
  if (!isRecord(value)) return null;
  const id = text(value.id);
  if (!id) return null;
  const platforms = stringList(value.supportedPlatforms).filter(
    (platform): platform is GameSummary["supportedPlatforms"][number] =>
      ["windows", "macos", "linux", "ios", "android"].includes(platform),
  );
  const availablePlatforms = stringList(value.availablePlatforms).filter(
    (platform): platform is NonNullable<GameSummary["availablePlatforms"]>[number] =>
      ["pc", "playstation", "xbox", "switch", "emulators"].includes(platform),
  );
  return {
    id,
    title: displayTitle(text(value.title, t("detail.fallback.untitledGame"))),
    source: oneOf(
      value.source,
      [
        "steam",
        "wine",
        "local",
        "showcase",
        "store",
        "epic",
        "gog",
        "ubisoft",
        "xbox",
        "microsoft-store",
        "instant-gaming",
        "android",
      ] as const,
      "local",
    ),
    shortDescription: text(value.shortDescription),
    coverUrl: text(value.coverUrl),
    heroUrl: text(value.heroUrl),
    landscapeUrl: text(value.landscapeUrl),
    logoUrl: text(value.logoUrl),
    genres: visibleLabels(stringList(value.genres)),
    tags: visibleLabels(stringList(value.tags)),
    supportedPlatforms: platforms,
    ...(availablePlatforms.length > 0 ? { availablePlatforms } : {}),
    owned: value.owned === true,
    launchable: value.launchable === true,
    wishlisted: value.wishlisted === true,
    playTimeSeconds: wholeNumber(value.playTimeSeconds),
    lastPlayedAt: optionalText(value.lastPlayedAt),
    recommendationReasons: stringList(value.recommendationReasons),
    offers: normaliseOffers(value.offers),
    compatibility: normalizeGameCompatibility(value.compatibility),
  };
}

function normaliseOffers(value: unknown): StoreOffer[] {
  if (!Array.isArray(value)) return [];
  const offers: StoreOffer[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) continue;
    const id = text(entry.id);
    if (!id) continue;
    offers.push({
      id,
      gameId: text(entry.gameId),
      provider: oneOf(entry.provider, STORE_PROVIDERS, "steam"),
      providerLabel: text(entry.providerLabel, t("detail.fallback.store")),
      priceMinor:
        typeof entry.priceMinor === "number" &&
        Number.isFinite(entry.priceMinor)
          ? entry.priceMinor
          : null,
      currency: optionalText(entry.currency),
      region: text(entry.region),
      verifiedAt: optionalText(entry.verifiedAt),
      availability: oneOf(
        entry.availability,
        ["available", "unavailable", "unknown"] as const,
        "unknown",
      ),
      stale: entry.stale === true,
    });
  }
  return offers;
}

function normaliseAchievements(value: unknown): GameDetailView["achievements"] {
  if (!isRecord(value)) return null;
  const total = wholeNumber(value.total);
  if (total === 0) return null;
  const unlocked = Math.min(wholeNumber(value.unlocked), total);
  const items = Array.isArray(value.items)
    ? value.items
        .filter(isRecord)
        .map((item) => ({
          id: text(item.id),
          title: text(item.title, t("detail.fallback.achievement")),
          iconUrl: text(item.iconUrl),
        }))
        .filter((item) => item.id !== "")
    : [];
  return { unlocked, total, items };
}

function normaliseFriends(value: unknown): GameDetailFriend[] {
  if (!Array.isArray(value)) return [];
  return value
    .filter(isRecord)
    .map((entry) => ({
      id: text(entry.id),
      name: text(entry.name),
      avatarUrl: text(entry.avatarUrl),
      status: text(entry.status),
    }))
    .filter((entry) => entry.id !== "" && entry.name !== "");
}

function normaliseActivity(value: unknown): GameDetailActivityEntry[] {
  if (!Array.isArray(value)) return [];
  return value
    .filter(isRecord)
    .map((entry) => ({
      id: text(entry.id),
      actorName: text(entry.actorName),
      summary: text(entry.summary),
      detail: text(entry.detail),
      avatarUrl: text(entry.avatarUrl),
      occurredAt: optionalText(entry.occurredAt),
    }))
    .filter((entry) => entry.id !== "" && entry.actorName !== "");
}

/**
 * Turns an unknown IPC payload into a renderable view model. Missing sections
 * become empty rather than throwing, which is what "partial sections" means
 * for this page.
 */
function normalisePluginOffer(value: unknown): PluginOffer | null {
  if (!isRecord(value)) return null;
  const label = text(value.label);
  if (!label) return null;
  const price = isRecord(value.price) ? value.price : null;
  const currency = price ? optionalText(price.currency) : null;
  // A missing amount stays missing: 0 would read as "Free".
  const amountMinor =
    price &&
    typeof price.amountMinor === "number" &&
    Number.isFinite(price.amountMinor) &&
    price.amountMinor >= 0
      ? Math.floor(price.amountMinor)
      : null;
  return {
    label,
    price:
      amountMinor !== null && currency
        ? {
            currency,
            amountMinor,
            regularAmountMinor:
              price &&
              typeof price.regularAmountMinor === "number" &&
              Number.isFinite(price.regularAmountMinor)
                ? price.regularAmountMinor
                : null,
          }
        : null,
  };
}

export function normaliseGameDetail(
  value: unknown,
): GameDetailViewModel | null {
  if (!isRecord(value)) return null;
  const summary = normaliseSummary(value);
  if (!summary) return null;
  const detail: GameDetailViewModel = {
    ...summary,
    about: text(value.about),
    developer: optionalText(value.developer),
    publisher: optionalText(value.publisher),
    releaseDate: optionalText(value.releaseDate),
    features: visibleLabels(stringList(value.features)),
    achievements: normaliseAchievements(value.achievements),
    media: normaliseGameMedia(value.media),
    relatedGames: Array.isArray(value.relatedGames)
      ? value.relatedGames
          .map(normaliseSummary)
          .filter((game): game is GameSummary => game !== null)
      : [],
    installState: oneOf(value.installState, INSTALL_STATES, "unknown"),
    installPercent:
      typeof value.installPercent === "number" &&
      Number.isFinite(value.installPercent)
        ? Math.min(100, Math.max(0, Math.round(value.installPercent)))
        : null,
    macCompatibility: oneOf(
      value.macCompatibility,
      MAC_COMPATIBILITIES,
      "unknown",
    ),
    hostPlatform: oneOf(value.hostPlatform, HOST_PLATFORMS, "other"),
    primaryAction: oneOf(value.primaryAction, PRIMARY_ACTIONS, "unavailable"),
    pluginOffer: normalisePluginOffer(value.pluginOffer),
  };
  const friends = normaliseFriends(value.friends);
  if (friends.length > 0) detail.friends = friends;
  const activity = normaliseActivity(value.activity);
  if (activity.length > 0) detail.activity = activity;
  if (
    typeof value.rating === "number" &&
    Number.isFinite(value.rating) &&
    value.rating > 0
  ) {
    detail.rating = value.rating;
  }
  if (
    typeof value.reviewPercent === "number" &&
    Number.isFinite(value.reviewPercent) &&
    value.reviewPercent > 0
  ) {
    detail.reviewPercent = value.reviewPercent;
  }
  return detail;
}

/* -------------------------------------------------------------------------- */
/* Media grouping and selection                                                */
/* -------------------------------------------------------------------------- */

export function groupMediaByKind(
  media: GameMediaView[],
): Record<GameMediaKind, GameMediaView[]> {
  const groups: Record<GameMediaKind, GameMediaView[]> = {
    wallpaper: [],
    video: [],
    icon: [],
    cover: [],
  };
  for (const item of media) groups[item.kind].push(item);
  return groups;
}

export function mediaForKind(
  media: GameMediaView[],
  kind: GameMediaKind,
): GameMediaView[] {
  return media.filter((item) => item.kind === kind);
}

export function availableMediaKinds(media: GameMediaView[]): GameMediaKind[] {
  const groups = groupMediaByKind(media);
  return MEDIA_KIND_IDS.filter((kind) => groups[kind].length > 0);
}

/** The kind the page should open on: the first kind that actually has media. */
export function defaultMediaKind(media: GameMediaView[]): GameMediaKind {
  return availableMediaKinds(media)[0] ?? "wallpaper";
}

export function selectedMediaId(
  media: GameMediaView[],
  kind: GameMediaKind,
): string | null {
  const group = mediaForKind(media, kind);
  return group.find((item) => item.selected)?.id ?? group[0]?.id ?? null;
}

export function findMedia(
  media: GameMediaView[],
  mediaId: string | null,
): GameMediaView | null {
  if (!mediaId) return null;
  return media.find((item) => item.id === mediaId) ?? null;
}

export function previewedMedia(
  state: GameDetailPageState,
): GameMediaView | null {
  return findMedia(state.media, state.previewMediaId);
}

/** `Apply` only makes sense when the preview differs from what is persisted. */
export function canApplyMedia(state: GameDetailPageState): boolean {
  if (state.mediaBusy || !state.previewMediaId) return false;
  return state.previewMediaId !== state.appliedMediaId;
}

export function canExportMedia(state: GameDetailPageState): boolean {
  return !state.mediaBusy && previewedMedia(state) !== null;
}

/** The image the hero should paint: previewed wallpaper first, then fallbacks. */
export function heroImageUrl(state: GameDetailPageState): string {
  const preview = previewedMedia(state);
  if (preview) {
    if (preview.kind === "video")
      return preview.posterUrl ?? state.detail?.heroUrl ?? "";
    if (preview.kind === "wallpaper" || preview.kind === "cover")
      return preview.previewUrl;
  }
  // A selected wallpaper that was really picked as a logo or a cover must not
  // be painted full-bleed behind the page.
  const wallpaper = backgroundMedia(state.media).find((item) => item.selected);
  return (
    wallpaper?.previewUrl ??
    state.detail?.heroUrl ??
    state.detail?.landscapeUrl ??
    ""
  );
}

/* -------------------------------------------------------------------------- */
/* Offers and primary action                                                   */
/* -------------------------------------------------------------------------- */

export function isOfferUsable(offer: StoreOffer): boolean {
  return offer.availability !== "unavailable";
}

/**
 * Picks the offer a primary action should open. Deliberately independent from
 * the Store page so this page keeps working when Store internals change.
 */
/**
 * The offers in the order a shopper should weigh them: the preferred shop first,
 * then the ones still on sale, the freshest, the cheapest. A price nobody could
 * verify sorts after every price that was.
 */
function rankOffers(
  offers: readonly StoreOffer[],
  preferred?: StoreOffer["provider"],
): StoreOffer[] {
  return [...offers].sort((left, right) => {
    if (preferred) {
      const preference =
        Number(right.provider === preferred) -
        Number(left.provider === preferred);
      if (preference !== 0) return preference;
    }
    const usable = Number(isOfferUsable(right)) - Number(isOfferUsable(left));
    if (usable !== 0) return usable;
    const fresh = Number(left.stale) - Number(right.stale);
    if (fresh !== 0) return fresh;
    if (left.priceMinor === null) return 1;
    if (right.priceMinor === null) return -1;
    return left.priceMinor - right.priceMinor;
  });
}

export function selectActionOffer(
  detail: GameDetailView | null,
  preferred?: StoreOffer["provider"],
): StoreOffer | null {
  if (!detail || detail.offers.length === 0) return null;
  return rankOffers(detail.offers, preferred)[0] ?? null;
}

/** One shop's offer as a purchase the shopper can make on its own. */
export interface OfferRow {
  offerId: string;
  /** The shop's name, printed on its button. */
  label: string;
  /** Which shop it is: the button takes that shop's colour. */
  provider: StoreOffer["provider"];
  /** The price; "—" when no price was verified, "Unavailable" for a shop that no longer sells. */
  price: string;
  /** Where the price came from and how fresh it is: the tooltip and the accessible description. */
  hint: string;
  /** A price read some time ago: printed dimmed, never as if it were fresh. */
  stale: boolean;
  disabled: boolean;
  /** The first usable row in ranking order: where the keys land. */
  best: boolean;
}

/** What a price slot shows when no price was verified. The hint says so in words. */
const NO_PRICE = "—";

/**
 * The name a shop's button prints. The store's own labels are legal names
 * ("Microsoft/Xbox", "PlayStation Store") that do not fit a pill; these are the
 * names people say. Brand names are not translated, so they live here.
 */
const SHOP_BUTTON_NAMES: Partial<Record<StoreOffer["provider"], string>> = {
  microsoft: "Xbox",
  playstation: "PlayStation",
  nintendo: "Switch",
  epic: "Epic Games",
  humble: "Humble",
};

/**
 * Every shop that sells a store game, one row each. Nothing is left out or
 * folded away: a shopper who wants GOG over the cheaper Steam gets GOG.
 */
export function offerRows(detail: GameDetailView | null): OfferRow[] {
  if (!detail || detail.offers.length === 0) return [];
  return rankOffers(detail.offers).map((offer, index) => {
    const usable = isOfferUsable(offer);
    return {
      offerId: offer.id,
      label: SHOP_BUTTON_NAMES[offer.provider] ?? offer.providerLabel,
      provider: offer.provider,
      price: !usable
        ? t("detail.action.unavailable")
        : formatPrice(offer) || NO_PRICE,
      hint: offerCaption(offer),
      // A missing price is not stale: there is no reading to have gone old.
      stale: usable && offer.priceMinor !== null && isOfferStale(offer),
      disabled: !usable,
      best: index === 0 && usable,
    };
  });
}

function desktopPlatformsOf(
  platforms: readonly string[],
): Array<"windows" | "macos" | "linux"> {
  return platforms.filter(
    (platform): platform is "windows" | "macos" | "linux" =>
      platform === "windows" || platform === "macos" || platform === "linux",
  );
}

/** The shape both the hero and the detail page judge host fit against. */
interface HostFitInput {
  source?: string;
  hostPlatform?: string;
  supportedPlatforms?: readonly string[];
  macCompatibility?: "native" | "not-native" | "unknown";
  installState?: string;
  /**
   * The ways to start this game, as the host listed them. Only the ones that
   * run somewhere else have any say here — see below.
   */
  launchOptions?: readonly { launchable: boolean; remote?: boolean }[];
}

/**
 * Whether an owned Epic game with no native macOS build can be downloaded as
 * its Windows build directly by Orivo on this Mac (for Whisky / D3DMetal).
 */
export function isEpicMacPcInstallable(
  game: HostFitInput,
  epicSelfDownload: boolean,
): boolean {
  if (!epicSelfDownload) return false;
  if (game.source !== "epic" || game.hostPlatform !== "macos") return false;
  if (game.installState === "installed") return false;
  const platforms = desktopPlatformsOf(game.supportedPlatforms ?? []);
  if (platforms.includes("macos")) return false;
  return platforms.includes("windows") || game.macCompatibility === "not-native";
}

/**
 * Whether the store has said this game ships no build for the machine the
 * question is about. The platform matrix decides when one exists; the
 * macOS-specific answer only speaks when there is none, and only for a Mac.
 * An unknown host, an empty answer, and a Wine entry never block: absence of
 * an answer is not an answer, and running Windows builds is exactly what
 * Wine is for.
 *
 * A game that can be started on *another* machine is never blocked either,
 * whatever the matrix says: the build runs where it is supported and this
 * machine is only the screen. Deliberately not "launchable": a store game is
 * launchable when its client is installed, which says nothing about whether a
 * build exists for this platform, so that would unblock games this machine
 * really cannot run.
 */
export function isBlockedForHost(
  game: HostFitInput,
  options: { epicSelfDownload?: boolean } = {},
): boolean {
  if (game.source === "wine") return false;
  if (game.launchOptions?.some((option) => option.remote && option.launchable)) return false;
  if (
    options.epicSelfDownload &&
    game.source === "epic" &&
    game.hostPlatform === "macos" &&
    (isEpicMacPcInstallable(game, true) ||
      game.installState === "installed" ||
      game.installState === "installing")
  ) {
    return false;
  }
  const host = game.hostPlatform;
  if (host !== "windows" && host !== "macos" && host !== "linux") return false;
  const platforms = desktopPlatformsOf(game.supportedPlatforms ?? []);
  if (platforms.length > 0) return !platforms.includes(host);
  return host === "macos" && game.macCompatibility === "not-native";
}

/**
 * What a blocked control says instead of Play or Install: where the game
 * *does* run, never assuming Windows — GOG sells Linux-only titles, and those
 * have no macOS build either, so "Windows only" would be a confident lie.
 */
export function blockedRunsOnLabel(game: HostFitInput): string {
  const host = game.hostPlatform;
  const elsewhere = desktopPlatformsOf(game.supportedPlatforms ?? []).filter(
    (platform) => platform !== host,
  );
  if (elsewhere.length > 0) {
    return t("detail.platform.only", {
      platforms: elsewhere.map((platform) => HOST_NAMES[platform]).join(" / "),
    });
  }
  // No matrix: the macOS answer's shadow. Epic's non-Mac entitlements are
  // Windows builds, which is what has always made this label safe.
  if (game.macCompatibility === "not-native") return t("detail.platform.only", { platforms: HOST_NAMES.windows });
  return t("detail.action.unavailable");
}

export function resolvePrimaryAction(
  detail: GameDetailView | null,
  gameId: GameId | null,
  liveInstallPercent: number | null = null,
  options: {
    /**
     * Whether this device asks where a game can be got instead of installing
     * it (`platform-features.ts`): iOS and Android, where no Steam client
     * takes a download request.
     */
    storeChoices?: boolean;
    /** Whether Playport is installed on this device (`playport.ts`). */
    playport?: boolean;
    /** Whether the App Store may sell a GOG or Epic game's iOS version. */
    appStoreVersions?: boolean;
    /** Whether direct macOS Epic Windows downloads (Whisky / D3DMetal) are allowed. */
    epicSelfDownload?: boolean;
  } = {},
): PrimaryActionDescriptor {
  const base: PrimaryActionDescriptor = {
    kind: "unavailable",
    label: t("detail.action.unavailable"),
    icon: "alert",
    intent: "none",
    route: null,
    offerId: null,
    disabled: true,
    hint: t("detail.action.unavailableHint"),
  };
  if (!detail || !gameId) return base;
  // No build for this machine's OS: the button states where the game does
  // run and goes quiet rather than offering a launch or download this
  // machine could never use.
  if (isBlockedForHost(detail, { epicSelfDownload: options.epicSelfDownload })) {
    return {
      ...base,
      label: blockedRunsOnLabel(detail),
      hint: t("detail.action.noBuildHint", { title: detail.title }),
    };
  }
  switch (detail.primaryAction) {
    case "play":
      return {
        ...base,
        kind: "play",
        label: t("detail.action.play"),
        icon: "play",
        intent: "play",
        disabled: false,
        hint: t("detail.action.playHint", { title: detail.title }),
      };
    case "install-steam": {
      // Steam cannot install anything on a phone. The same word the Library
      // hero uses opens where this device can get the game instead.
      if (options.storeChoices) {
        return {
          ...base,
          kind: "install-steam",
          label: t("detail.action.install"),
          icon: "download",
          intent: "store-choices",
          disabled: false,
          hint: t("detail.action.storeChoicesHint", { title: detail.title }),
        };
      }
      const offer = selectActionOffer(detail, "steam");
      return {
        ...base,
        kind: "install-steam",
        label: t("detail.action.installSteam"),
        icon: "steam",
        intent: offer ? "open-offer" : "none",
        offerId: offer?.id ?? null,
        disabled: !offer,
        hint: offer
          ? t("detail.action.steamOfferHint")
          : t("detail.action.steamNoOffer"),
      };
    }
    case "install-epic": {
      // A download already running is not a second install to offer. The button
      // becomes the progress bar instead — which is why the status row no
      // longer carries a "Downloading 42%" chip. A live measurement counts as
      // proof on its own: the detail was loaded before the download began.
      if (detail.installState === "installing" || liveInstallPercent !== null) {
        const percent = liveInstallPercent ?? detail.installPercent;
        return {
          ...base,
          kind: "install-epic",
          label:
            typeof percent === "number"
              ? t("detail.action.downloadingPercent", { percent })
              : t("detail.action.downloading"),
          progress: percent ?? 0,
          icon: "download",
          intent: "none",
          disabled: true,
          hint: t("detail.action.epicDownloadingHint", { title: detail.title }),
        };
      }
      if (isEpicMacPcInstallable(detail, options.epicSelfDownload === true)) {
        return {
          ...base,
          kind: "install-epic",
          label: t("detail.action.install"),
          progress: null,
          icon: "download",
          intent: "install-epic-pc-menu",
          disabled: false,
          hint: t("detail.action.epicPcInstallHint", { title: detail.title }),
        };
      }
      return {
        ...base,
        kind: "install-epic",
        label: t("detail.action.install"),
        progress: null,
        icon: "download",
        // Epic owns the download: Orivo asks its launcher to start one and
        // then reports the progress it can measure, rather than pretending to
        // run the transfer itself.
        intent: "install-epic",
        disabled: false,
        hint: t("detail.action.epicInstallHint", { title: detail.title }),
      };
    }
    // Its files moved where no search found them: the way back is to say
    // where they are now.
    case "locate":
      return {
        ...base,
        kind: "locate",
        label: t("detail.action.locate"),
        icon: "folder",
        intent: "locate",
        disabled: false,
        hint: t("detail.action.locateHint", { title: detail.title }),
      };
    case "configure-wine":
      return {
        ...base,
        kind: "configure-wine",
        label: t("detail.action.configureWine"),
        icon: "settings",
        intent: "navigate",
        route: { page: "settings", section: "plugins", attachGameId: gameId },
        disabled: false,
        hint: t("detail.action.wineHint"),
      };
    case "view-offer": {
      // The purchase: the shop it opens, what it asks there, and how fresh that
      // price is. A price Orivo could not verify is said so, never implied.
      const offer = selectActionOffer(detail);
      const usable = offer !== null && isOfferUsable(offer);
      return {
        ...base,
        kind: "view-offer",
        label: offer
          ? t("store.detail.buy", { provider: offer.providerLabel })
          : t("detail.action.viewOffer"),
        price: formatPrice(offer) || undefined,
        icon: "store",
        intent: usable ? "open-offer" : "none",
        offerId: usable && offer ? offer.id : null,
        disabled: !usable,
        hint: offer ? offerCaption(offer) : t("detail.action.noOffer"),
      };
    }
    case "open-plugin-page": {
      // A plugin's Store tab sells the game on its own page. The plugin quotes
      // the price, and Orivo cannot verify it, so the hint says where it came from.
      const plugin = detail.pluginOffer ?? null;
      const price = plugin?.price ?? null;
      return {
        ...base,
        kind: "open-plugin-page",
        label: t("store.detail.buy", { provider: plugin?.label ?? t("detail.fallback.store") }),
        price: price ? formatMinorPrice(price.amountMinor, price.currency) || undefined : undefined,
        icon: "store",
        intent: "open-plugin-page",
        disabled: false,
        hint: price
          ? t("detail.action.pluginPriceHint", { provider: plugin?.label ?? "" })
          : t("detail.action.pluginOpenHint", { provider: plugin?.label ?? "" }),
      };
    }
    case "unavailable":
      // A GOG or Epic game cannot run on an iPhone, but its iOS version may be
      // on the App Store (Fortnite) and Playport may take the PC one: the
      // host's menu says which. Anywhere else it has nowhere to go.
      const onAppStore =
        options.appStoreVersions === true && (detail.source === "epic" || detail.source === "gog");
      if (options.storeChoices && (onAppStore || (options.playport && playportTakes(detail)))) {
        return {
          ...base,
          kind: "store-choices",
          label: t("detail.action.install"),
          icon: "download",
          intent: "store-choices",
          disabled: false,
          hint: t("detail.action.storeChoicesHint", { title: detail.title }),
        };
      }
      return base;
  }
}

/* -------------------------------------------------------------------------- */
/* Section predicates                                                          */
/* -------------------------------------------------------------------------- */

export function hasGalleryContent(detail: GameDetailViewModel | null): boolean {
  return Boolean(detail && detail.media.length > 0);
}

export function hasAboutContent(detail: GameDetailViewModel | null): boolean {
  return Boolean(detail && detail.about.trim().length > 0);
}

/**
 * A loaded game always has something to say here: at the very least where it
 * came from. The panel used to disappear for any title whose provider published
 * no developer, publisher, date, genre or platform — which is most of a
 * Microsoft Store or local library, and left a hole in the page.
 */
export function hasGameInfoContent(
  detail: GameDetailViewModel | null,
): boolean {
  return detail !== null;
}

export function hasFeaturesContent(
  detail: GameDetailViewModel | null,
): boolean {
  return Boolean(detail && detail.features.length > 0);
}

/**
 * Achievements and the activity feed record what the account has done with a
 * game it owns. A store game has no such record, so its page leaves both out.
 */
export function showsLibrarySections(
  detail: GameDetailViewModel | null,
): boolean {
  return detail?.owned === true;
}

export function hasAchievementsContent(
  detail: GameDetailViewModel | null,
): boolean {
  return Boolean(
    showsLibrarySections(detail) &&
      detail?.achievements &&
      detail.achievements.total > 0,
  );
}

export function hasFriendsContent(detail: GameDetailViewModel | null): boolean {
  return Array.isArray(detail?.friends) && detail.friends.length > 0;
}

export function hasActivityContent(
  detail: GameDetailViewModel | null,
): boolean {
  return (
    showsLibrarySections(detail) &&
    Array.isArray(detail?.activity) &&
    detail.activity.length > 0
  );
}

export function hasRelatedContent(detail: GameDetailViewModel | null): boolean {
  return Boolean(detail && detail.relatedGames.length > 0);
}

const SECTION_PREDICATES: ReadonlyArray<
  [GameDetailSection, (detail: GameDetailViewModel | null) => boolean]
> = [
  ["gallery", hasGalleryContent],
  ["about", hasAboutContent],
  ["info", hasGameInfoContent],
  ["features", hasFeaturesContent],
  ["achievements", hasAchievementsContent],
  ["friends", hasFriendsContent],
  ["activity", hasActivityContent],
  ["related", hasRelatedContent],
];

export function shouldRenderSection(
  detail: GameDetailViewModel | null,
  section: GameDetailSection,
): boolean {
  return (
    SECTION_PREDICATES.find(([id]) => id === section)?.[1](detail) ?? false
  );
}

export function visibleSections(
  detail: GameDetailViewModel | null,
): GameDetailSection[] {
  return SECTION_PREDICATES.filter(([, predicate]) => predicate(detail)).map(
    ([id]) => id,
  );
}

export function shouldOfferAboutToggle(about: string): boolean {
  return (
    about.trim().length > ABOUT_CLAMP_THRESHOLD ||
    about.trim().split(/\n/).length > 3
  );
}

/* -------------------------------------------------------------------------- */
/* Formatting                                                                  */
/* -------------------------------------------------------------------------- */

export function formatPlayTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds <= 0) return t("detail.played.never");
  if (seconds < 3_600)
    return t("detail.played.minutes", {
      minutes: Math.max(1, Math.round(seconds / 60)),
    });
  return t("detail.played.hours", { hours: Math.round(seconds / 3_600) });
}

export function formatLastPlayed(
  value: string | null,
  now = Date.now(),
): string {
  if (!value) return t("detail.last.never");
  const timestamp = Date.parse(value);
  if (!Number.isFinite(timestamp)) return t("detail.last.recently");
  const elapsed = Math.max(0, now - timestamp);
  const minutes = Math.round(elapsed / 60_000);
  if (minutes < 2) return t("detail.last.justNow");
  if (minutes < 60) return t("detail.last.minutes", { minutes });
  const hours = Math.round(minutes / 60);
  if (hours < 24) return t("detail.last.hours", { hours });
  const days = Math.round(hours / 24);
  if (days === 1) return t("detail.last.yesterday");
  if (days < 30) return t("detail.last.days", { days });
  return t("detail.last.date", { date: formatReleaseDate(value) });
}

export function formatReleaseDate(value: string | null): string {
  if (!value) return t("detail.release.unknown");
  const timestamp = Date.parse(value);
  if (!Number.isFinite(timestamp)) return value;
  try {
    return new Intl.DateTimeFormat(currentLanguage(), {
      year: "numeric",
      month: "long",
      day: "numeric",
      timeZone: "UTC",
    }).format(new Date(timestamp));
  } catch {
    return value;
  }
}

export function releaseYear(value: string | null): string | null {
  if (!value) return null;
  const timestamp = Date.parse(value);
  if (Number.isFinite(timestamp))
    return String(new Date(timestamp).getUTCFullYear());
  const match = /\b(\d{4})\b/.exec(value);
  return match ? match[1] : null;
}

export function formatAchievementProgress(
  achievements: GameDetailView["achievements"],
): { label: string; percent: number } | null {
  if (!achievements || achievements.total <= 0) return null;
  const percent = Math.round(
    (achievements.unlocked / achievements.total) * 100,
  );
  return {
    label: t("detail.achievements.unlockedOf", {
      unlocked: achievements.unlocked,
      total: achievements.total,
    }),
    percent: Math.min(100, Math.max(0, percent)),
  };
}

/**
 * The hero's status chips: whether the game is on this machine, and whether it
 * ships a build for *this* machine's OS. Both are stated outright rather than
 * implied by the Play button, because "owned but not downloaded" and "runs
 * here" are the two things a player most needs to know before clicking.
 *
 * A chip is omitted only when the answer is genuinely unknown. Saying nothing
 * is honest; guessing is not.
 */
export interface GameStatusChip {
  id: "install" | "mac";
  label: string;
  icon: IconName;
  tone: "ready" | "warn";
}

export function statusChips(
  detail: GameDetailView | null,
): GameStatusChip[] {
  if (!detail) return [];
  const chips: GameStatusChip[] = [];

  // Only "installed" earns a chip. "Not installed" and "downloading" are
  // already what the primary action says — the first as its Install label, the
  // second as the bar filling behind it — and a second place to read the same
  // thing is noise, not emphasis.
  if (detail.installState === "installed") {
    chips.push({ id: "install", label: t("detail.chip.installed"), icon: "check", tone: "ready" });
  }

  const host = detail.hostPlatform;
  const isDesktopHost =
    host === "windows" || host === "macos" || host === "linux";
  const platforms = desktopPlatformsOf(detail.supportedPlatforms);

  if (isDesktopHost && platforms.length > 0) {
    // The store published a matrix: answer against this machine directly.
    if (platforms.includes(host)) {
      chips.push({
        id: "mac",
        label: t("detail.platform.native", { platform: HOST_NAMES[host] }),
        icon: "check",
        tone: "ready",
      });
    } else {
      chips.push({
        id: "mac",
        label: t("detail.platform.only", {
          platforms: platforms.map((platform) => HOST_NAMES[platform]).join(" / "),
        }),
        icon: platforms.includes("windows") ? "windows" : "check",
        tone: "warn",
      });
    }
    return chips;
  }

  // No matrix: only the macOS answer can still speak, and it never travels —
  // a Windows or Linux host stays silent rather than inherit a judgement
  // about a different OS. An unknown host keeps the legacy answer, which is
  // the only fact a record without a host ever carried.
  if (host === "windows" || host === "linux") return chips;
  switch (detail.macCompatibility) {
    case "native":
      chips.push({
        id: "mac",
        label: t("detail.chip.macNative"),
        icon: "check",
        tone: "ready",
      });
      break;
    case "not-native":
      // Named for what it means to the player on this machine, not for what
      // Epic's entitlement list happens to be missing.
      chips.push({
        id: "mac",
        label: t("detail.platform.only", { platforms: HOST_NAMES.windows }),
        icon: "windows",
        tone: "warn",
      });
      break;
    case "unknown":
      break;
  }

  return chips;
}

export function platformLabels(detail: GameDetailView | null): string[] {
  if (!detail) return [];
  const names: Record<GameSummary["supportedPlatforms"][number], string> = {
    windows: "Windows",
    macos: "macOS",
    linux: "Linux",
    ios: "iOS",
    android: "Android",
  };
  return detail.supportedPlatforms.map((platform) => names[platform]);
}

/**
 * The dot-separated metadata row directly under the title, matching the design
 * reference: studio · year · ★ rating · 👍 review score.
 */
export function buildMetaFacts(
  detail: GameDetailViewModel | null,
): GameDetailFact[] {
  if (!detail) return [];
  const facts: GameDetailFact[] = [];
  if (detail.developer)
    facts.push({ id: "developer", icon: null, text: detail.developer });
  const year = releaseYear(detail.releaseDate);
  if (year) facts.push({ id: "year", icon: "clock", text: year });
  if (typeof detail.rating === "number" && detail.rating > 0) {
    facts.push({
      id: "rating",
      icon: "star",
      text: detail.rating.toFixed(1),
      tone: "accent",
    });
  }
  if (typeof detail.reviewPercent === "number" && detail.reviewPercent > 0) {
    facts.push({
      id: "review",
      icon: "thumbs-up",
      text: `${Math.round(detail.reviewPercent)}%`,
      tone: "accent",
    });
  }
  return facts;
}

/** Maps a feature label to the outline glyph shown beside it in the reference. */
export function featureIcon(feature: string): IconName {
  const label = feature.toLowerCase();
  if (
    label.includes("co-op") ||
    label.includes("coop") ||
    label.includes("multiplayer")
  ) {
    return "users";
  }
  if (label.includes("controller") || label.includes("gamepad"))
    return "gamepad";
  if (label.includes("cloud")) return "cloud";
  if (label.includes("achievement")) return "trophy";
  if (
    label.includes("single") ||
    label.includes("player") ||
    label.includes("pvp")
  )
    return "user";
  return "navigate";
}

/**
 * The stats row under the primary action. Each fact appears only when it has
 * real data: a never-played game shows neither a playtime nor a last-played
 * entry rather than "Not played yet" placeholders.
 */
export function buildStatFacts(
  detail: GameDetailViewModel | null,
  now = Date.now(),
): GameDetailFact[] {
  if (!detail) return [];
  const facts: GameDetailFact[] = [];
  if (detail.playTimeSeconds > 0) {
    facts.push({
      id: "playtime",
      icon: "clock",
      text: formatPlayTime(detail.playTimeSeconds),
    });
  }
  if (detail.lastPlayedAt) {
    facts.push({
      id: "last-played",
      icon: "clock",
      text: formatLastPlayed(detail.lastPlayedAt, now),
    });
  }
  const progress = formatAchievementProgress(detail.achievements);
  const counts = detail.achievements;
  if (progress && counts && showsLibrarySections(detail)) {
    facts.push({
      id: "achievements",
      icon: "trophy",
      text: t("detail.achievements.stat", {
        progress: `${counts.unlocked}/${counts.total}`,
      }),
    });
  }
  return facts;
}

export function formatRelativeTime(
  value: string | null,
  now = Date.now(),
): string {
  if (!value) return "";
  const timestamp = Date.parse(value);
  if (!Number.isFinite(timestamp)) return "";
  const elapsed = Math.max(0, now - timestamp);
  const minutes = Math.round(elapsed / 60_000);
  if (minutes < 60) return t("detail.ago.minutes", { minutes: Math.max(1, minutes) });
  const hours = Math.round(minutes / 60);
  if (hours < 24) return t("detail.ago.hours", { hours });
  return t("detail.ago.days", { days: Math.round(hours / 24) });
}

/* -------------------------------------------------------------------------- */
/* Restore state                                                               */
/* -------------------------------------------------------------------------- */

export interface GameDetailRestoreSelection {
  scrollTop: number;
  focusKey: string | null;
  selectedGameId: GameId | null;
  activeMediaKind: GameMediaKind | null;
  previewMediaId: string | null;
}

export function toGameDetailRestoreState(
  state: GameDetailPageState,
  scrollTop: number,
  focusKey: string | null,
): PageRestoreState {
  const filters = [`${RESTORE_KIND_PREFIX}${state.activeMediaKind}`];
  if (state.previewMediaId)
    filters.push(`${RESTORE_MEDIA_PREFIX}${state.previewMediaId}`);
  const restore: PageRestoreState = {
    scrollTop: Number.isFinite(scrollTop)
      ? Math.max(0, Math.round(scrollTop))
      : 0,
    focusKey,
    filters,
  };
  if (state.gameId) restore.selectedGameId = state.gameId;
  return restore;
}

export function readGameDetailRestoreState(
  restore: PageRestoreState | null,
): GameDetailRestoreSelection {
  const empty: GameDetailRestoreSelection = {
    scrollTop: 0,
    focusKey: null,
    selectedGameId: null,
    activeMediaKind: null,
    previewMediaId: null,
  };
  if (!restore) return empty;
  const filters = Array.isArray(restore.filters) ? restore.filters : [];
  const kindEntry = filters.find((entry) =>
    entry.startsWith(RESTORE_KIND_PREFIX),
  );
  const mediaEntry = filters.find((entry) =>
    entry.startsWith(RESTORE_MEDIA_PREFIX),
  );
  const kind = kindEntry?.slice(RESTORE_KIND_PREFIX.length) ?? "";
  return {
    scrollTop: Number.isFinite(restore.scrollTop)
      ? Math.max(0, restore.scrollTop)
      : 0,
    focusKey: restore.focusKey ?? null,
    selectedGameId: restore.selectedGameId ?? null,
    activeMediaKind: (MEDIA_KIND_IDS as readonly string[]).includes(kind)
      ? (kind as GameMediaKind)
      : null,
    previewMediaId: mediaEntry
      ? mediaEntry.slice(RESTORE_MEDIA_PREFIX.length) || null
      : null,
  };
}

/* -------------------------------------------------------------------------- */
/* Reducer                                                                     */
/* -------------------------------------------------------------------------- */

export function createInitialGameDetailState(): GameDetailPageState {
  return {
    phase: "idle",
    gameId: null,
    from: null,
    detail: null,
    media: [],
    activeMediaKind: "wallpaper",
    previewMediaId: null,
    appliedMediaId: null,
    mediaBusy: false,
    mediaError: "",
    wallpaperSearch: {
      open: false,
      query: "",
      focus: null,
      backgroundOnly4k: false,
      categories: createWallpaperCategories(),
      activeId: null,
    },
    aboutExpanded: false,
    statusMessage: "",
    errorMessage: "",
    activeRequestId: 0,
    pendingRestore: null,
  };
}

function withMedia(
  state: GameDetailPageState,
  media: GameMediaView[],
  kind: GameMediaKind,
): GameDetailPageState {
  const applied = selectedMediaId(media, kind);
  return {
    ...state,
    media,
    detail: state.detail ? { ...state.detail, media } : state.detail,
    activeMediaKind: kind,
    previewMediaId: applied,
    appliedMediaId: applied,
  };
}

function applyRestore(
  state: GameDetailPageState,
  restore: PageRestoreState | null,
): GameDetailPageState {
  const selection = readGameDetailRestoreState(restore);
  if (!selection.selectedGameId || selection.selectedGameId !== state.gameId)
    return state;
  const kind =
    selection.activeMediaKind &&
    mediaForKind(state.media, selection.activeMediaKind).length > 0
      ? selection.activeMediaKind
      : state.activeMediaKind;
  const previewed = findMedia(state.media, selection.previewMediaId);
  return {
    ...state,
    activeMediaKind: kind,
    previewMediaId:
      previewed && previewed.kind === kind
        ? previewed.id
        : selectedMediaId(state.media, kind),
    appliedMediaId: selectedMediaId(state.media, kind),
  };
}

export function reduceGameDetailState(
  state: GameDetailPageState,
  action: GameDetailPageAction,
): GameDetailPageState {
  switch (action.type) {
    case "activate": {
      const sameGame = state.gameId === action.gameId && state.detail !== null;
      const base = sameGame ? state : createInitialGameDetailState();
      // The "4K only" choice outlives the game it was made on.
      return {
        ...base,
        wallpaperSearch: {
          ...base.wallpaperSearch,
          backgroundOnly4k: state.wallpaperSearch.backgroundOnly4k,
        },
        gameId: action.gameId,
        from: action.from,
        phase: action.online ? (sameGame ? base.phase : "loading") : "offline",
        mediaBusy: false,
        mediaError: "",
        statusMessage: "",
        errorMessage: action.online
          ? ""
          : t("detail.offline.savedDetails"),
        pendingRestore: action.restore,
      };
    }
    case "request-started":
      return {
        ...state,
        activeRequestId: action.requestId,
        phase: state.detail ? state.phase : "loading",
        errorMessage: "",
      };
    case "detail-loaded": {
      if (action.requestId !== state.activeRequestId) return state;
      if (!action.detail) {
        return {
          ...state,
          phase: "not-found",
          detail: null,
          media: [],
          previewMediaId: null,
          appliedMediaId: null,
          pendingRestore: null,
          errorMessage: "",
        };
      }
      const media = action.detail.media;
      const kind = defaultMediaKind(media);
      const loaded: GameDetailPageState = {
        ...state,
        phase: "ready",
        detail: action.detail,
        errorMessage: "",
        mediaError: "",
        aboutExpanded: false,
      };
      const withSelection = withMedia(loaded, media, kind);
      const restored = applyRestore(withSelection, state.pendingRestore);
      return { ...restored, pendingRestore: null };
    }
    case "request-failed":
      if (action.requestId !== state.activeRequestId) return state;
      return {
        ...state,
        phase: action.offline ? "offline" : state.detail ? "ready" : "error",
        errorMessage: action.message,
      };
    case "media-kind-changed": {
      if (action.kind === state.activeMediaKind) return state;
      const applied = selectedMediaId(state.media, action.kind);
      return {
        ...state,
        activeMediaKind: action.kind,
        previewMediaId: applied,
        appliedMediaId: applied,
        mediaError: "",
      };
    }
    case "media-previewed": {
      const media = findMedia(state.media, action.mediaId);
      if (!media) return state;
      return {
        ...state,
        activeMediaKind: media.kind,
        previewMediaId: media.id,
        appliedMediaId:
          media.kind === state.activeMediaKind
            ? state.appliedMediaId
            : selectedMediaId(state.media, media.kind),
        mediaError: "",
      };
    }
    case "media-busy-changed":
      return {
        ...state,
        mediaBusy: action.busy,
        mediaError: action.busy ? "" : state.mediaError,
      };
    case "media-committed":
      return {
        ...withMedia(state, action.media, state.activeMediaKind),
        mediaBusy: false,
        mediaError: "",
      };
    case "media-imported": {
      const kind =
        mediaForKind(action.media, state.activeMediaKind).length > 0
          ? state.activeMediaKind
          : defaultMediaKind(action.media);
      return {
        ...withMedia(state, action.media, kind),
        mediaBusy: false,
        mediaError: "",
      };
    }
    case "media-failed":
      // The previous selection stands; only the inline error changes.
      return {
        ...state,
        mediaBusy: false,
        previewMediaId: state.appliedMediaId ?? state.previewMediaId,
        mediaError: action.message,
      };
    case "wallpaper-search-opened": {
      const wallpapers = backgroundMedia(state.media);
      const preview = findMedia(state.media, state.previewMediaId);
      return {
        ...state,
        wallpaperSearch: {
          ...state.wallpaperSearch,
          open: true,
          // A fresh session starts on the game title, but never clobbers what
          // the user already typed.
          query: state.wallpaperSearch.query || state.detail?.title || "",
          // Open on the wallpaper being previewed (the most recent intent),
          // else the last slide the user was on, else the first wallpaper.
          activeId:
            (preview && preview.kind === "wallpaper" ? preview.id : null) ??
            state.wallpaperSearch.activeId ??
            wallpapers[0]?.id ??
            null,
        },
      };
    }
    // `busy` deliberately survives a close: the request is genuinely still in
    // flight, and its result still lands in the row. Clearing it here would let
    // a reopen fire a second request for the same row, which then merges as a
    // "search more" page and duplicates every tile — two tiles sharing one id,
    // so ticking either lights up both.
    case "wallpaper-search-closed":
      return {
        ...state,
        wallpaperSearch: { ...state.wallpaperSearch, open: false },
      };
    case "wallpaper-background-4k-changed":
      return state.wallpaperSearch.backgroundOnly4k === action.only4k
        ? state
        : {
            ...state,
            wallpaperSearch: {
              ...state.wallpaperSearch,
              backgroundOnly4k: action.only4k,
            },
          };
    case "wallpaper-search-query-changed":
      return {
        ...state,
        wallpaperSearch: { ...state.wallpaperSearch, query: action.query },
      };
    case "wallpaper-search-focus-changed":
      return state.wallpaperSearch.focus === action.focus
        ? state
        : {
            ...state,
            wallpaperSearch: { ...state.wallpaperSearch, focus: action.focus },
          };
    case "wallpaper-search-started": {
      const row = state.wallpaperSearch.categories[action.category];
      // A fresh search restarts at zero; "search more" keeps the page offset.
      return {
        ...state,
        wallpaperSearch: updateWallpaperCategory(
          state.wallpaperSearch,
          action.category,
          {
            ...row,
            busy: true,
            phase: "idle",
            message: "",
            offset: action.more ? row.offset : 0,
            candidates: action.more ? row.candidates : [],
          },
        ),
      };
    }
    case "wallpaper-search-results": {
      const row = state.wallpaperSearch.categories[action.category];
      // A "search more" search starts at a non-zero offset; a fresh search at
      // zero, so the two merge differently.
      const more = row.offset > 0;
      const incoming = action.results.candidates;
      const candidates = more ? [...row.candidates, ...incoming] : incoming;
      return {
        ...state,
        wallpaperSearch: {
          ...updateWallpaperCategory(state.wallpaperSearch, action.category, {
            ...row,
            busy: false,
            phase: action.results.phase,
            message: action.results.message,
            candidates,
            hasMore: incoming.length > 0,
            offset: row.offset + incoming.length,
          }),
          query: action.results.query,
          activeId: state.wallpaperSearch.activeId ?? candidates[0]?.id ?? null,
        },
      };
    }
    case "wallpaper-search-failed": {
      const row = state.wallpaperSearch.categories[action.category];
      return {
        ...state,
        wallpaperSearch: updateWallpaperCategory(
          state.wallpaperSearch,
          action.category,
          {
            ...row,
            busy: false,
            phase: "error",
            message: action.message,
          },
        ),
      };
    }
    case "wallpaper-slide-changed":
      return {
        ...state,
        wallpaperSearch: { ...state.wallpaperSearch, activeId: action.slideId },
      };
    case "wishlist-changed":
      return state.detail
        ? {
            ...state,
            detail: { ...state.detail, wishlisted: action.wishlisted },
          }
        : state;
    case "about-toggled":
      return { ...state, aboutExpanded: !state.aboutExpanded };
    case "status-changed":
      return { ...state, statusMessage: action.message };
    case "connectivity-changed":
      return action.online
        ? {
            ...state,
            phase:
              state.phase === "offline"
                ? state.detail
                  ? "ready"
                  : "loading"
                : state.phase,
            errorMessage: state.phase === "offline" ? "" : state.errorMessage,
          }
        : {
            ...state,
            phase: "offline",
            errorMessage: t("detail.offline.savedDetails"),
          };
  }
}

/* -------------------------------------------------------------------------- */
/* Browser-only fallback                                                       */
/* -------------------------------------------------------------------------- */

const FALLBACK_HERO = "/media/igdb/heroes/elden-ring-wallpaper.jpg";
const FALLBACK_LANDSCAPE = "/media/igdb/landscapes/elden-ring.jpg";

/**
 * A cinematic set that mirrors the design reference's vertical media rail: a
 * trailer, the key art (applied to the hero), a landscape, and enough extra
 * wallpapers that the rail closes on a "+12" browse-more tile.
 */
const FALLBACK_MEDIA: GameMediaView[] = [
  {
    id: "media_fallback_trailer",
    kind: "video",
    title: "Official trailer",
    previewUrl: FALLBACK_LANDSCAPE,
    posterUrl: FALLBACK_LANDSCAPE,
    origin: "bundled",
    selected: false,
    availableOffline: true,
  },
  {
    id: "media_fallback_wallpaper_hero",
    kind: "wallpaper",
    title: "Key art",
    previewUrl: FALLBACK_HERO,
    origin: "bundled",
    selected: true,
    availableOffline: true,
  },
  {
    id: "media_fallback_wallpaper_landscape",
    kind: "wallpaper",
    title: "Landscape",
    previewUrl: FALLBACK_LANDSCAPE,
    origin: "bundled",
    selected: false,
    availableOffline: true,
  },
  // Twelve more wallpapers so the rail's fourth tile reads "+12", like the
  // reference. They alternate the two bundled Elden Ring plates.
  ...Array.from({ length: 12 }, (_, index) => ({
    id: `media_fallback_wallpaper_extra_${index + 1}`,
    kind: "wallpaper" as const,
    title: `Wallpaper ${index + 1}`,
    previewUrl: index % 2 === 0 ? FALLBACK_HERO : FALLBACK_LANDSCAPE,
    origin: "bundled" as const,
    selected: false,
    availableOffline: true,
  })),
  {
    id: "media_fallback_cover",
    kind: "cover",
    title: "Standard cover",
    previewUrl: "/media/igdb/covers/elden-ring.jpg",
    origin: "bundled",
    selected: true,
    availableOffline: true,
  },
  {
    id: "media_fallback_icon",
    kind: "icon",
    title: "Ring icon",
    previewUrl: "/media/orivo-ring-icon.png",
    origin: "bundled",
    selected: true,
    availableOffline: true,
  },
];

const FALLBACK_AVATARS = [
  "/media/steam-avatar.png",
  "/media/avatar-reference.png",
];

/** The four named friends the reference shows, then anonymous extras up to +24. */
const FALLBACK_FRIENDS: GameDetailFriend[] = Array.from(
  { length: 28 },
  (_, index) => {
    const named = ["Valkyrie", "PixelNinja", "StormRider", "Ashen"];
    return {
      id: `friend_${index + 1}`,
      name: named[index] ?? `Tarnished ${index + 1}`,
      avatarUrl: FALLBACK_AVATARS[index % FALLBACK_AVATARS.length],
      status: index % 2 === 0 ? "In game" : "Online",
    };
  },
);

function fallbackRelated(
  id: string,
  title: string,
  landscape: string,
  cover: string,
): GameSummary {
  return {
    id,
    title,
    source: "local",
    shortDescription: "",
    coverUrl: cover,
    heroUrl: landscape,
    landscapeUrl: landscape,
    genres: ["Action"],
    tags: [],
    supportedPlatforms: ["windows"],
    owned: false,
    launchable: false,
    wishlisted: false,
    playTimeSeconds: 0,
    lastPlayedAt: null,
    recommendationReasons: [],
    offers: [],
  };
}

/**
 * Used only outside the Tauri runtime so `pnpm dev` renders something real.
 * It never reaches production because `isTauriRuntime()` gates it.
 */
/**
 * Used only outside the Tauri runtime so `pnpm dev` renders something real.
 * It never reaches production because `isTauriRuntime()` gates it.
 */
/**
 * The browser fallback, one deterministic page per category. The bundled mock
 * art is already filed by shape — `covers/` is portrait, `landscapes/` and
 * `heroes/` are wide — so the three rows render at their real proportions
 * without a backend.
 */
export function createFallbackWallpaperSearch(
  category: WallpaperCategory,
  query: string,
  offset = 0,
): WallpaperSearchView {
  const stems: Record<
    WallpaperCategory,
    ReadonlyArray<readonly [string, string]>
  > = {
    cover: [
      ["Elden Ring", "/media/igdb/covers/elden-ring.jpg"],
      ["Baldur's Gate 3", "/media/igdb/covers/baldurs-gate-3.jpg"],
      ["Red Dead Redemption 2", "/media/igdb/covers/red-dead-redemption-2.jpg"],
      ["The Witcher 3", "/media/igdb/covers/the-witcher-3-wild-hunt.jpg"],
      ["God of War", "/media/igdb/covers/god-of-war.jpg"],
      ["Hades II", "/media/igdb/covers/hades-2.jpg"],
    ],
    landscape: [
      ["Elden Ring", "/media/igdb/landscapes/elden-ring.jpg"],
      ["Cyberpunk 2077", "/media/igdb/landscapes/cyberpunk-2077.webp"],
      [
        "Horizon Forbidden West",
        "/media/igdb/landscapes/horizon-forbidden-west.jpg",
      ],
      ["God of War", "/media/igdb/landscapes/god-of-war.jpg"],
      ["Baldur's Gate 3", "/media/igdb/landscapes/baldurs-gate-3.jpg"],
      ["Unrailed!", "/media/igdb/landscapes/unrailed.jpg"],
    ],
    background: [
      ["Elden Ring", "/media/igdb/heroes/elden-ring-wallpaper.jpg"],
      ["Cyberpunk 2077", "/media/igdb/heroes/cyberpunk-2077.webp"],
      [
        "Horizon Forbidden West",
        "/media/igdb/heroes/horizon-forbidden-west.jpg",
      ],
      ["Red Dead Redemption 2", "/media/igdb/heroes/red-dead-redemption-2.jpg"],
      ["The Witcher 3", "/media/igdb/heroes/the-witcher-3-wild-hunt.jpg"],
      ["Hades II", "/media/igdb/heroes/hades-2.jpg"],
    ],
    logo: [
      ["Elden Ring", "/media/igdb/logos/elden-ring.webp"],
      ["Cyberpunk 2077", "/media/igdb/logos/cyberpunk-2077.webp"],
      ["Horizon Forbidden West", "/media/igdb/logos/horizon-forbidden-west.webp"],
      ["The Witcher 3", "/media/igdb/logos/the-witcher-3.webp"],
      ["Hades II", "/media/igdb/logos/hades-2.webp"],
    ],
  };
  return {
    phase: "ready",
    category,
    query,
    message: "",
    // 5 results, then 1, then none — enough to exercise "Voir tout".
    candidates: stems[category]
      .slice(offset, offset + 5)
      .map(([title, thumbnailUrl], index) => ({
        id: `candidate-${category}-${offset + index + 1}`,
        title,
        thumbnailUrl,
        category,
      })),
  };
}

/** The browser fallback stands in for the download+register command. */
export function createFallbackImportedWallpaper(): GameMediaView {
  return {
    id: "media_fallback_wallpaper_searched",
    kind: "wallpaper",
    title: "Searched wallpaper",
    previewUrl: "/media/igdb/landscapes/cyberpunk-2077.webp",
    origin: "imported",
    selected: true,
    availableOffline: true,
  };
}

export function createFallbackGameDetail(gameId: GameId): GameDetailViewModel {
  return {
    id: gameId,
    title: "Elden Ring",
    source: "local",
    shortDescription:
      "A vast world full of mystery and peril. What will you discover?",
    coverUrl: "/media/igdb/covers/elden-ring.jpg",
    heroUrl: "/media/igdb/heroes/elden-ring-wallpaper.jpg",
    landscapeUrl: "/media/igdb/landscapes/elden-ring.jpg",
    logoUrl: "/media/igdb/logos/elden-ring.webp",
    genres: ["Action RPG"],
    tags: ["Open world", "Souls-like"],
    supportedPlatforms: ["windows"],
    owned: true,
    launchable: true,
    wishlisted: false,
    playTimeSeconds: 460_800,
    lastPlayedAt: new Date(Date.now() - 2 * 24 * 60 * 60 * 1_000).toISOString(),
    recommendationReasons: [],
    offers: [],
    about:
      "The Golden Order has been broken.\nRise, Tarnished, and be guided by grace to brandish the power of the Elden Ring and become an Elden Lord in the Lands Between.\nA vast world where open fields with a variety of situations and huge dungeons with complex designs are seamlessly connected. As you explore, the joy of discovery unfolds before you.",
    developer: "FromSoftware Inc.",
    publisher: "Bandai Namco Entertainment",
    releaseDate: "2022-02-25",
    features: [
      "Single-player",
      "Online PvP",
      "Co-op",
      "Steam Achievements",
      "Full Controller Support",
      "Cloud Saves",
    ],
    rating: 4.8,
    reviewPercent: 97,
    achievements: {
      unlocked: 67,
      total: 82,
      items: [
        { id: "ach_1", title: "Elden Lord" },
        { id: "ach_2", title: "Shardbearer" },
        { id: "ach_3", title: "Great Rune" },
        { id: "ach_4", title: "Legendary Armaments" },
        { id: "ach_5", title: "Roundtable Hold" },
      ],
    },
    media: FALLBACK_MEDIA.map((item) => ({ ...item })),
    relatedGames: [
      fallbackRelated(
        "related_sekiro",
        "Sekiro: Shadows Die Twice",
        "/media/igdb/landscapes/god-of-war.jpg",
        "/media/igdb/covers/god-of-war.jpg",
      ),
      fallbackRelated(
        "related_dark_souls",
        "Dark Souls III",
        "/media/igdb/landscapes/red-dead-redemption-2.jpg",
        "/media/igdb/covers/red-dead-redemption-2.jpg",
      ),
      fallbackRelated(
        "related_bloodborne",
        "Bloodborne",
        "/media/igdb/landscapes/the-witcher-3-wild-hunt.jpg",
        "/media/igdb/covers/the-witcher-3-wild-hunt.jpg",
      ),
      fallbackRelated(
        "related_lies_of_p",
        "Lies of P",
        "/media/igdb/landscapes/horizon-forbidden-west.jpg",
        "/media/igdb/covers/horizon-forbidden-west.jpg",
      ),
    ],
    friends: FALLBACK_FRIENDS.map((friend) => ({ ...friend })),
    activity: [
      {
        id: "activity_1",
        actorName: "Valkyrie",
        summary: "Earned achievement",
        detail: "Shardbearer Godrick",
        avatarUrl: FALLBACK_AVATARS[0],
        occurredAt: new Date(Date.now() - 2 * 60 * 60 * 1_000).toISOString(),
      },
      {
        id: "activity_2",
        actorName: "PixelNinja",
        summary: "Reached 100 hours played",
        detail: "",
        avatarUrl: FALLBACK_AVATARS[1],
        occurredAt: new Date(Date.now() - 24 * 60 * 60 * 1_000).toISOString(),
      },
      {
        id: "activity_3",
        actorName: "StormRider",
        summary: "Defeated Starscourge Radahn",
        detail: "",
        avatarUrl: FALLBACK_AVATARS[0],
        occurredAt: new Date(
          Date.now() - 3 * 24 * 60 * 60 * 1_000,
        ).toISOString(),
      },
    ],
    installState: "unknown",
    installPercent: null,
    macCompatibility: "unknown",
    hostPlatform: "other",
    primaryAction: "play",
  };
}

/**
 * Debug overlay: grafts the fallback's achievements, friends, activity and
 * related games onto a real detail that ships none, so the social sections can
 * be reviewed without a backend feed. Anything the game already carries is left
 * untouched. Gated behind a Settings toggle; never runs in a normal session.
 */
export function withSampleSocialData(
  detail: GameDetailViewModel,
): GameDetailViewModel {
  const sample = createFallbackGameDetail(detail.id);
  const next: GameDetailViewModel = { ...detail };
  if (!hasAchievementsContent(detail)) next.achievements = sample.achievements;
  if (!hasFriendsContent(detail)) next.friends = sample.friends;
  if (!hasActivityContent(detail)) next.activity = sample.activity;
  if (!hasRelatedContent(detail)) next.relatedGames = sample.relatedGames;
  return next;
}
