import "./store-page.css";
import { invoke } from "@tauri-apps/api/core";
import type { AppRoute, GameCompatibility, GameSummary, PageRestoreState, StoreOffer, StoreTabId } from "./contracts";
import {
  fetchGamesCompatibility,
  formatCompatibilityBadge,
  formatCompatibilityTooltip,
  type CompatibilityLookupInput,
} from "./compatibility";
import { t } from "./i18n";
import { icon, type IconName } from "./icons";
import type { AppPage, PageActivation } from "./page-lifecycle";
import {
  createDefaultQuikyClient,
  createQuikyController,
  formatQuikyLabel,
  isQuikyBusy,
  matchTitle,
  quikyErrorMessage,
  quikyPercent,
  type QuikyClient,
  type QuikyController,
  type QuikyTitle,
} from "./quiky-install";
import { STORE_TAB_LOOKS, storeTabLook } from "./store-brands";
import {
  adjacentStore,
  createInitialStoreState,
  editorialStoreHome,
  formatPrice,
  hasExclusives,
  matchesQuery,
  ownershipKey,
  reduceStorePageState,
  selectBestOffer,
  selectStoreGames,
  selectStoreSections,
  type StoreBrowsePage,
  type StoreBrowseRequest,
  type StoreHomeView,
  type StorePageAction,
} from "./store-model";
import { syncPluginStoreTabs } from "./plugin-store-tabs";
import { rememberOpenOrigin } from "./detail-origin";
import {
  listPluginStoreTabs,
  onStoreTabsChange,
  pluginStoreTab,
  type PluginStoreGame,
  type PluginStoreTab,
} from "./store-tabs";

export interface StorePageClient {
  getHome(signal: AbortSignal): Promise<StoreHomeView>;
  browse(request: StoreBrowseRequest, signal: AbortSignal): Promise<StoreBrowsePage>;
  refreshSources(signal: AbortSignal): Promise<void>;
  setWishlist(gameId: string, wishlisted: boolean, signal: AbortSignal): Promise<void>;
  /** Ids already in the library. The Store never sells a game you own. */
  listOwnedGameIds(signal: AbortSignal): Promise<string[]>;
  /**
   * Compatibility verdicts for visible Store cards against the user's
   * remembered computer (AppleGamingWiki on macOS, ProtonDB on Linux).
   */
  getCompatibility?(
    games: readonly CompatibilityLookupInput[],
    signal: AbortSignal,
  ): Promise<Record<string, GameCompatibility>>;
}

export interface StorePageOptions {
  /**
   * Route changes stay owned by the application shell. The detail's "game
   * page" passes a game route with `from: "store"`; a tab passes a Store route.
   */
  navigate(route: AppRoute): void;
  client?: StorePageClient;
  /**
   * The installer is a plugin the Store may or may not find. Injecting the
   * client keeps that decision out of the page and testable.
   */
  quiky?: QuikyClient;
}

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function assertActive(signal: AbortSignal): void {
  if (signal.aborted) throw new DOMException("La requête Store a été annulée.", "AbortError");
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

function cloneGame(game: GameSummary): GameSummary {
  return {
    ...game,
    genres: [...game.genres],
    tags: [...game.tags],
    supportedPlatforms: [...game.supportedPlatforms],
    recommendationReasons: [...game.recommendationReasons],
    offers: game.offers.map((offer) => ({ ...offer })),
    gallery: game.gallery ? [...game.gallery] : undefined,
    curation: game.curation
      ? {
          ...game.curation,
          genres: [...game.curation.genres],
          stats: game.curation.stats.map((stat) => ({ ...stat })),
          highlights: game.curation.highlights.map((highlight) => ({ ...highlight })),
          categories: [...game.curation.categories],
          platforms: [...game.curation.platforms],
        }
      : undefined,
    compatibility: game.compatibility
      ? {
          ...game.compatibility,
          methods: game.compatibility.methods
            ? game.compatibility.methods.map((entry) => ({ ...entry }))
            : undefined,
          matchedReport: game.compatibility.matchedReport
            ? { ...game.compatibility.matchedReport }
            : null,
        }
      : game.compatibility,
  };
}

function cloneEditorialHome(): StoreHomeView {
  const home = editorialStoreHome();
  return { ...home, games: home.games.map(cloneGame) };
}

export function createDefaultStorePageClient(): StorePageClient {
  return {
    async getHome(signal) {
      if (!isTauriRuntime()) return cloneEditorialHome();
      return invokeWhileActive<StoreHomeView>("get_store_home", undefined, signal);
    },
    async browse(request, signal) {
      if (!isTauriRuntime()) {
        // Outside the desktop shell the bundled catalog is the catalog, so the
        // search pages through it rather than pretending to fail. It has to
        // match the query itself: a browse page is read as already searched,
        // and here there is no host to have done it.
        const home = cloneEditorialHome();
        const catalog = home.games.filter((game) => matchesQuery(game, request.query));
        const offset = request.cursor?.startsWith("store_")
          ? Number.parseInt(request.cursor.slice("store_".length), 10)
          : 0;
        const safeOffset = Number.isFinite(offset) && offset >= 0 ? offset : 0;
        const games = catalog.slice(safeOffset, safeOffset + request.limit);
        const nextOffset = safeOffset + games.length;
        return {
          games,
          nextCursor: nextOffset < catalog.length ? `store_${nextOffset}` : null,
          providerStatuses: home.providerStatuses,
        };
      }
      if (request.query.trim()) {
        // The shelf only knows its bundled games. A query asks the host to
        // search the storefronts live: it coalesces identical requests, caches
        // the answer and throttles itself before a store can return 429.
        // Results are remembered host-side, so an opened card has a detail.
        const provider = request.provider ? { provider: request.provider } : {};
        const page = await invokeWhileActive<StoreBrowsePage>(
          "search_store",
          { query: request.query.trim(), limit: Math.min(request.limit, 48), ...provider },
          signal,
        );
        return { ...page, games: page.games.slice(0, request.limit) };
      }
      return invokeWhileActive<StoreBrowsePage>(
        "browse_store_games",
        { request: { ...request, providers: [] } },
        signal,
      );
    },
    async refreshSources(signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("refresh_store_sources", undefined, signal);
    },
    async setWishlist(gameId, wishlisted, signal) {
      if (!isTauriRuntime()) return;
      await invokeWhileActive("set_game_wishlist", { gameId, wishlisted }, signal);
    },
    async listOwnedGameIds(signal) {
      if (!isTauriRuntime()) return [];
      try {
        const library = await invokeWhileActive<{ games?: Array<{ id: string; title: string }> }>(
          "get_library",
          undefined,
          signal,
        );
        // Ids and titles both go back: the same game can sit in the library
        // under a different source id than the Store row carries.
        return (library.games ?? []).flatMap((game) => [game.id, ownershipKey(game.title)]);
      } catch {
        // A library that cannot be read is not a reason to show no store.
        return [];
      }
    },
    async getCompatibility(games, signal) {
      return fetchGamesCompatibility(games, signal);
    },
  };
}

interface FocusSnapshot {
  focusKey: string;
  selectionStart: number | null;
  selectionEnd: number | null;
}

/**
 * The nodes an install owns on a card. They are held rather than queried
 * because a download ticks several times a second and a shelf that rebuilds a
 * card per tick would drop the pointer, the focus and the artwork's fade.
 */
interface InstallNodes {
  title: QuikyTitle;
  button: HTMLButtonElement;
  label: HTMLElement;
  glyph: HTMLElement;
  glyphName: IconName;
  meter: HTMLElement;
  fill: HTMLElement;
  meta?: HTMLElement;
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function iconElement(name: IconName, className = ""): HTMLElement {
  const wrapper = element("span", `store-icon ${className}`.trim());
  wrapper.innerHTML = icon(name);
  wrapper.setAttribute("aria-hidden", "true");
  return wrapper;
}

function requestErrorMessage(error: unknown): string {
  if (error instanceof Error && error.name === "AbortError") return "";
  if (typeof error === "string" && error.trim()) return error;
  if (error instanceof Error && error.message.trim()) return error.message;
  return t("store.error.unreachable");
}

/**
 * What a card prints as its price. A plugin's game carries its own quote
 * rather than an offer — a plugin is not one of the Store's shops — and it is
 * printed by the same rules.
 */
function priceLabel(game: GameSummary): string {
  const quote = (game as PluginStoreGame).pluginPrice;
  if (quote) return formatPrice(pluginOffer(game.id, quote.amountMinor, quote.currency));
  return formatPrice(selectBestOffer(game));
}

function pluginOffer(gameId: string, priceMinor: number, currency: string): StoreOffer {
  return {
    id: `plugin_${gameId}`,
    gameId,
    provider: "steam",
    providerLabel: "",
    priceMinor,
    currency,
    region: "",
    verifiedAt: null,
    availability: "available",
    stale: false,
  };
}

const STORE_QUERY_LIMIT = 48;

/**
 * Creates the Store page. The shell injects navigation and imports
 * `store-page.css`; the page owns no topbar and no global styles.
 */
export function createStorePage(options: StorePageOptions): AppPage {
  const client = options.client ?? createDefaultStorePageClient();
  const quikyClient = options.quiky ?? createDefaultQuikyClient();
  let state = createInitialStoreState();
  let container: HTMLElement | null = null;
  let pageRoot: HTMLElement | null = null;
  let activation: PageActivation | null = null;
  let requestSequence = 0;
  let statusTimer: ReturnType<typeof setTimeout> | null = null;
  let transientStatus = "";
  /** When the host last answered for the home shelf, so a tab switch need not ask again. */
  let homeLoadedAt = 0;
  let renderedMast = "";
  let renderedShelf = "";
  let tabsOff: (() => void) | null = null;
  // One controller per activation: it owns the event subscription and dies with
  // the page's teardown path, so a re-entry starts from a fresh status.
  let quiky: QuikyController | null = null;
  let quikyOff: (() => void) | null = null;
  const installNodes = new Map<string, InstallNodes>();
  const compatByGameId = new Map<string, GameCompatibility>();
  const compatRequested = new Set<string>();
  const compatNodes = new Map<string, Array<{ card: HTMLElement; media: HTMLElement }>>();
  let quikySearchPhase: "idle" | "loading" | "ready" | "empty" | "error" = "idle";
  let quikySearchMessage = "";
  let quikySearchResults: QuikyTitle[] = [];
  let quikySearchSequence = 0;
  let renderedQuikySearch = "";

  // Long-lived nodes. The page paints once and then updates in place: a full
  // rebuild on every change would drop focus, scroll and every image's fade.
  const nodes = {
    body: null as HTMLElement | null,
    previousStore: null as HTMLButtonElement | null,
    nextStore: null as HTMLButtonElement | null,
    mastLogo: null as HTMLElement | null,
    mastName: null as HTMLElement | null,
    mastShop: null as HTMLElement | null,
    mastLockup: null as HTMLImageElement | null,
    consoles: null as HTMLElement | null,
    shelf: null as HTMLElement | null,
    emptyState: null as HTMLElement | null,
    status: null as HTMLElement | null,
    quikyPanel: null as HTMLElement | null,
    quikyHeading: null as HTMLElement | null,
    quikyList: null as HTMLElement | null,
  };

  const dispatch = (action: StorePageAction, shouldRender = true): void => {
    state = reduceStorePageState(state, action);
    if (shouldRender) render();
  };

  const isActive = (context = activation): context is PageActivation =>
    Boolean(context && context.isCurrent() && !context.signal.aborted);

  const currentPluginTab = (): PluginStoreTab | null =>
    state.store.startsWith("plugin:") ? pluginStoreTab(state.store) : null;

  const showTransientStatus = (message: string): void => {
    transientStatus = message;
    if (statusTimer) clearTimeout(statusTimer);
    statusTimer = setTimeout(() => {
      transientStatus = "";
      renderStatus();
    }, 4_500);
    renderStatus();
  };

  // ---------------------------------------------------------------------------
  // Data
  // ---------------------------------------------------------------------------

  const loadOwned = async (context: PageActivation): Promise<void> => {
    try {
      const ids = await client.listOwnedGameIds(context.signal);
      if (!isActive(context) || ids.length === 0) return;
      dispatch({ type: "owned-games-loaded", gameIds: ids });
    } catch {
      // Silent: the library is an optional filter, not a dependency.
    }
  };

  const failRequest = (requestId: number, error: unknown): void => {
    const message = requestErrorMessage(error);
    if (!message) return;
    dispatch({
      type: "request-failed",
      requestId,
      message,
      offline: typeof navigator !== "undefined" && !navigator.onLine,
    });
  };

  const loadHome = async (context: PageActivation): Promise<void> => {
    const requestId = ++requestSequence;
    dispatch({ type: "request-started", requestId, refresh: state.home.games.length > 0 });
    try {
      const home = await client.getHome(context.signal);
      if (!isActive(context)) return;
      dispatch({ type: "home-loaded", requestId, home });
      homeLoadedAt = Date.now();
      if (typeof navigator === "undefined" || navigator.onLine) void refreshSources(context);
    } catch (error) {
      if (!isActive(context)) return;
      failRequest(requestId, error);
    }
  };

  const refreshSources = async (context: PageActivation): Promise<void> => {
    if (!isActive(context)) return;
    const requestId = ++requestSequence;
    dispatch({ type: "request-started", requestId, refresh: true });
    try {
      await client.refreshSources(context.signal);
      const home = await client.getHome(context.signal);
      if (!isActive(context)) return;
      dispatch({ type: "home-loaded", requestId, home });
      homeLoadedAt = Date.now();
    } catch (error) {
      if (!isActive(context)) return;
      failRequest(requestId, error);
    }
  };

  /** A search on "Tout" or Nintendo asks the host, which can reach games the shelf does not carry. */
  const search = async (context: PageActivation, cursor: string | null, append: boolean): Promise<void> => {
    if (
      !isActive(context) ||
      !state.query.trim() ||
      (state.store !== "all" && state.store !== "nintendo")
    ) {
      return;
    }
    const requestId = ++requestSequence;
    dispatch({ type: "request-started", requestId, refresh: true });
    try {
      const page = await client.browse(
        {
          category: "all-games",
          platforms: [],
          query: state.query.trim(),
          cursor,
          limit: STORE_QUERY_LIMIT,
          ...(state.store === "nintendo" ? { provider: "nintendo" as const } : {}),
        },
        context.signal,
      );
      if (!isActive(context)) return;
      dispatch({ type: "browse-loaded", requestId, page, append });
    } catch (error) {
      if (!isActive(context)) return;
      failRequest(requestId, error);
    }
  };

  const handleWishlist = async (game: GameSummary): Promise<void> => {
    const context = activation;
    if (!isActive(context)) return;
    const wishlisted = !game.wishlisted;
    dispatch({ type: "wishlist-changed", gameId: game.id, wishlisted });
    try {
      await client.setWishlist(game.id, wishlisted, context.signal);
      if (isActive(context)) {
        showTransientStatus(
          wishlisted
            ? t("store.wishlist.added", { title: game.title })
            : t("store.wishlist.removed", { title: game.title }),
        );
      }
    } catch (error) {
      if (!isActive(context)) return;
      dispatch({ type: "wishlist-changed", gameId: game.id, wishlisted: !wishlisted });
      showTransientStatus(requestErrorMessage(error) || t("store.wishlist.cancelled"));
    }
  };

  const selectStore = (store: StoreTabId): void => {
    if (state.store === store) return;
    dispatch({ type: "store-changed", store });
    options.navigate({ page: "store", store, query: state.query.trim() });
    container?.scrollTo?.({ top: 0 });
  };

  // ---------------------------------------------------------------------------
  // Install (Quiky plugin)
  // ---------------------------------------------------------------------------

  /**
   * The gate for the whole feature. No plugin, no match, no affordance — and a
   * card that gets no affordance is exactly the card the Store painted before
   * the installer existed.
   */
  const quikyTitleFor = (game: GameSummary): QuikyTitle | null => {
    const status = quiky?.status();
    if (!status?.available) return null;
    return matchTitle(status.titles, game.title);
  };

  const quikyTitleBySlug = (slug: string): QuikyTitle | null =>
    quiky?.status().titles.find((title) => title.slug === slug) ?? null;

  const handleInstall = async (slug: string, gameId: string | null): Promise<void> => {
    const controller = quiky;
    if (!controller) return;
    // One control, two jobs: while the host is working it is the way out.
    if (isQuikyBusy(controller.progressFor(slug))) {
      await controller.cancel(slug);
      return;
    }
    if (quikyTitleBySlug(slug)?.installed) return;
    await controller.install(slug, gameId);
    const progress = controller.progressFor(slug);
    if (progress?.phase === "failed" && progress.message) showTransientStatus(progress.message);
  };

  const quikyResultMeta = (title: QuikyTitle): string => {
    if (title.installed) return t("store.quiky.installed");
    if (title.cached) return t("store.quiky.cached");
    return title.source === "fitgirl" ? t("store.quiky.fitgirl") : t("store.quiky.windowsInstaller");
  };

  const buildQuikyResult = (title: QuikyTitle): HTMLElement => {
    const row = element("article", "quiky-result");
    row.dataset.slug = title.slug;
    const copy = element("div", "quiky-result__copy");
    const meta = element("p", "quiky-result__meta", quikyResultMeta(title));
    copy.append(
      element("h3", "quiky-result__title", title.title),
      meta,
    );
    const key = `quiky:${title.slug}`;
    const install = buildInstall(key, title, null);
    const entry = installNodes.get(key);
    if (entry) entry.meta = meta;
    install.button.classList.add("quiky-result__install");
    row.append(copy, install.button, install.meter);
    return row;
  };

  /**
   * The panel is driven by the same query as the Store search. That is the
   * whole point: typing a game name should find the repack even when no shop
   * carries it, without a second search box that would look like a different
   * product.
   */
  const renderQuikySearch = (): void => {
    const panel = nodes.quikyPanel;
    const list = nodes.quikyList;
    if (!panel || !list) return;
    const query = state.query.trim();
    const status = quiky?.status();
    const visible = Boolean(status?.available && status.searchable && query);
    panel.hidden = !visible;
    if (!visible) {
      renderedQuikySearch = "";
      quikySearchPhase = "idle";
      quikySearchMessage = "";
      quikySearchResults = [];
      list.replaceChildren();
      return;
    }

    const signature = `${quikySearchPhase}|${query}|${quikySearchResults.map((title) => title.slug).join(",")}`;
    if (signature !== renderedQuikySearch) {
      renderedQuikySearch = signature;
      for (const key of [...installNodes.keys()]) {
        if (key.startsWith("quiky:")) installNodes.delete(key);
      }
      const fragment = document.createDocumentFragment();
      if (quikySearchPhase === "ready") {
        for (const title of quikySearchResults) fragment.append(buildQuikyResult(title));
      } else {
        const message =
          quikySearchPhase === "loading"
            ? t("store.quiky.searching")
            : quikySearchPhase === "error"
              ? quikySearchMessage || t("store.quiky.failed")
              : quikySearchPhase === "empty"
                ? t("store.quiky.empty")
                : "";
        if (message) fragment.append(element("p", "quiky-results__empty", message));
      }
      list.replaceChildren(fragment);
    }

    if (nodes.quikyHeading) {
      const short = query.length > 48 ? `${query.slice(0, 48)}…` : query;
      nodes.quikyHeading.textContent =
        quikySearchPhase === "loading"
          ? t("store.quiky.headingLoading", { query: short })
          : quikySearchPhase === "error"
            ? t("store.quiky.headingError", { query: short })
            : t("store.quiky.headingResults", { query: short });
    }
    renderInstallState();
  };

  const searchQuiky = async (context: PageActivation, query: string): Promise<void> => {
    const controller = quiky;
    const trimmed = query.trim();
    const sequence = ++quikySearchSequence;
    const status = controller?.status();
    if (!controller || !status?.available || !status.searchable || trimmed.length < 2) {
      quikySearchPhase = "idle";
      quikySearchMessage = "";
      quikySearchResults = [];
      renderQuikySearch();
      return;
    }

    quikySearchPhase = "loading";
    quikySearchMessage = "";
    quikySearchResults = [];
    renderQuikySearch();
    try {
      const results = await controller.search(trimmed, context.signal);
      if (sequence !== quikySearchSequence || !isActive(context)) return;
      quikySearchResults = results;
      quikySearchPhase = results.length > 0 ? "ready" : "empty";
    } catch (error) {
      if (sequence !== quikySearchSequence || !isActive(context)) return;
      if (error instanceof Error && error.name === "AbortError") return;
      quikySearchResults = [];
      quikySearchPhase = "error";
      quikySearchMessage = quikyErrorMessage(error);
    }
    renderQuikySearch();
  };

  /**
   * The install control and its bar. The button joins the card's floating
   * controls, under the wishlist so neither has to move when both are there;
   * the bar is three pixels on the foot of the artwork and nothing else.
   */
  const buildInstall = (
    key: string,
    title: QuikyTitle,
    gameId: string | null,
  ): { button: HTMLButtonElement; meter: HTMLElement } => {
    const button = element("button", "store-card__install");
    button.type = "button";
    button.dataset.focusKey = `install-${key}`;
    button.dataset.phase = "idle";
    button.setAttribute("aria-label", t("store.install.aria", { title: title.title }));
    const glyph = iconElement("download", "store-card__install-glyph");
    const label = element("span", "store-card__install-label", t("store.install.label"));
    button.append(glyph, label);
    button.addEventListener("click", (event) => {
      // The card opens the detail; installing is not opening.
      event.stopPropagation();
      void handleInstall(title.slug, gameId);
    });

    // Spans, not divs: the artwork lives inside the card's open button, and a
    // button may only carry phrasing content.
    const meter = element("span", "store-card__meter");
    meter.setAttribute("role", "progressbar");
    meter.setAttribute("aria-valuemin", "0");
    meter.setAttribute("aria-valuemax", "100");
    meter.setAttribute("aria-valuenow", "0");
    meter.setAttribute("aria-label", t("store.install.meterIdle", { title: title.title }));
    meter.hidden = true;
    const fill = element("span", "store-card__fill");
    fill.style.width = "0%";
    meter.append(fill);

    installNodes.set(key, { title, button, label, glyph, glyphName: "download", meter, fill });
    return { button, meter };
  };

  const installGlyph = (busy: boolean, installed: boolean, failed: boolean): IconName => {
    if (busy) return "close";
    if (installed) return "check";
    return failed ? "refresh" : "download";
  };

  /**
   * The whole per-tick repaint: two text nodes, one width and a handful of
   * attributes, on nodes that already exist. Nothing here builds an element.
   */
  const renderInstallState = (): void => {
    const controller = quiky;
    if (!controller || installNodes.size === 0) return;
    for (const [, entry] of installNodes) {
      const slug = entry.title.slug;
      const title = quikyTitleBySlug(slug) ?? entry.title;
      entry.title = title;
      const progress = controller.progressFor(slug);
      const busy = isQuikyBusy(progress);
      const percent = quikyPercent(progress);
      const phaseLabel = formatQuikyLabel(progress, title);
      const installed = title.installed || progress?.phase === "installed";
      const failed = progress?.phase === "failed";

      const label = busy ? t("store.install.cancel") : phaseLabel;
      if (entry.label.textContent !== label) entry.label.textContent = label;

      const glyphName = installGlyph(busy, installed, failed);
      if (glyphName !== entry.glyphName) {
        entry.glyph.innerHTML = icon(glyphName);
        entry.glyphName = glyphName;
      }

      // `aria-disabled` rather than `disabled`: the page restores focus by key
      // after every render, and a disabled button cannot be focused.
      entry.button.setAttribute("aria-disabled", String(installed && !busy));
      entry.button.dataset.phase = progress?.phase ?? (installed ? "installed" : "idle");
      entry.button.title = progress?.message ?? "";
      entry.button.setAttribute(
        "aria-label",
        busy
          ? t("store.install.cancelAria", { title: title.title, phase: phaseLabel })
          : installed
            ? t("store.install.alreadyAria", { title: title.title })
            : t("store.install.aria", { title: title.title }),
      );

      entry.meter.hidden = !busy;
      entry.meter.setAttribute("aria-valuenow", String(percent));
      entry.meter.setAttribute("aria-label", t("store.install.meterPhase", { title: title.title, phase: phaseLabel }));
      entry.fill.style.width = `${percent}%`;
      if (entry.meta) {
        const metaText = busy
          ? progress?.message
            ? `${phaseLabel} · ${progress.message}`
            : phaseLabel
          : failed && progress?.message
            ? progress.message
            : quikyResultMeta({ ...title, installed });
        if (entry.meta.textContent !== metaText) entry.meta.textContent = metaText;
      }
    }
  };

  // ---------------------------------------------------------------------------
  // Skeleton
  // ---------------------------------------------------------------------------

  /**
   * The brand's light: a wash, two sweeps and a horizon. All of it is drawn
   * from the page's accent token, so changing tab is one variable changing.
   */
  const buildAmbient = (): HTMLElement => {
    const ambient = element("div", "store-ambient");
    ambient.setAttribute("aria-hidden", "true");
    ambient.append(
      element("span", "store-ambient__wash"),
      element("span", "store-ambient__sweep store-ambient__sweep--high"),
      element("span", "store-ambient__sweep store-ambient__sweep--low"),
    );
    return ambient;
  };

  const buildMasthead = (): HTMLElement => {
    const mast = element("header", "store-mast");
    const brand = element("div", "store-mast__brand");
    nodes.mastLogo = element("span", "store-mast__logo");
    nodes.mastLogo.setAttribute("aria-hidden", "true");
    const heading = element("h1", "store-mast__title");
    nodes.mastName = element("span", "store-mast__name");
    nodes.mastShop = element("span", "store-mast__shop");
    nodes.mastLockup = element("img", "store-mast__lockup");
    nodes.mastLockup.hidden = true;
    nodes.mastLockup.addEventListener("error", () => {
      if (!nodes.mastLockup || !nodes.mastName || !nodes.mastShop) return;
      nodes.mastLockup.hidden = true;
      nodes.mastName.hidden = false;
      nodes.mastShop.hidden = false;
    });
    heading.append(nodes.mastLockup, nodes.mastName, nodes.mastShop);
    brand.append(nodes.mastLogo, heading);
    nodes.consoles = element("div", "store-mast__consoles");
    nodes.consoles.setAttribute("aria-hidden", "true");
    nodes.previousStore = switchButton(-1);
    nodes.nextStore = switchButton(1);
    mast.append(nodes.previousStore, brand, nodes.consoles, element("span", "store-mast__horizon"), nodes.nextStore);
    return mast;
  };

  /**
   * The way between stores: one chevron on each side of the page, walking the
   * stores in a loop. The store on screen is the masthead; there is no bar of
   * names to read.
   */
  const switchButton = (step: 1 | -1): HTMLButtonElement => {
    const button = element("button", `store-switch store-switch--${step < 0 ? "previous" : "next"}`);
    button.type = "button";
    button.dataset.focusKey = step < 0 ? "store-previous" : "store-next";
    button.append(iconElement(step < 0 ? "chevron-left" : "chevron-right"));
    button.addEventListener("click", () => selectStore(adjacentStore(storeOrder(), state.store, step)));
    return button;
  };

  /** Every store, in the order the chevrons walk them: Tout, the brands, then plugins. */
  const storeOrder = (): StoreTabId[] => [
    ...STORE_TAB_LOOKS.map((look) => look.id),
    ...listPluginStoreTabs().map((tab) => tab.id),
  ];

  const storeLabel = (id: StoreTabId): string =>
    storeTabLook(id)?.label() ?? pluginStoreTab(id)?.label ?? id;

  /**
   * Search results live beside the shelf, not inside it: a FitGirl repack has
   * no Store artwork, price or offer, and pretending it is a Store card would
   * make the page promise things it cannot show. The panel appears only while
   * the Store search has a query and the plugin declares a source.
   */
  const buildQuikySearch = (): HTMLElement => {
    const panel = element("section", "quiky-results");
    panel.hidden = true;
    panel.setAttribute("aria-label", t("store.quiky.resultsLabel"));
    const head = element("div", "quiky-results__head");
    nodes.quikyHeading = element("p", "quiky-results__title");
    head.append(nodes.quikyHeading, element("span", "quiky-results__badge", "FitGirl"));
    nodes.quikyList = element("div", "quiky-results__list");
    panel.append(head, nodes.quikyList);
    nodes.quikyPanel = panel;
    return panel;
  };

  const buildSkeleton = (): void => {
    if (!pageRoot) return;
    const body = element("div", "store-page__body");
    nodes.body = body;
    nodes.shelf = element("div", "store-shelf");
    nodes.emptyState = element("div", "store-empty");
    nodes.emptyState.hidden = true;
    body.append(buildMasthead(), nodes.shelf, nodes.emptyState, buildQuikySearch());
    nodes.status = element("div", "store-status");
    nodes.status.setAttribute("aria-live", "polite");
    nodes.status.hidden = true;
    const topfade = element("div", "store-topfade");
    topfade.setAttribute("aria-hidden", "true");
    pageRoot.replaceChildren(buildAmbient(), topfade, body, nodes.status);
  };

  // ---------------------------------------------------------------------------
  // Rendering
  // ---------------------------------------------------------------------------

  const visibleGames = (): GameSummary[] => selectStoreGames(state, currentPluginTab()?.games ?? null);

  /**
   * The page's colour. A brand's is a token in the stylesheet; a plugin's is
   * the one it declared, already checked to be a plain `#rrggbb`.
   */
  const renderTheme = (): void => {
    if (!pageRoot) return;
    const plugin = currentPluginTab();
    pageRoot.dataset.store = plugin ? "plugin" : state.store;
    if (plugin) pageRoot.style.setProperty("--store-accent", plugin.accent);
    else pageRoot.style.removeProperty("--store-accent");
  };

  /** The chevrons name the store each one leads to. */
  const renderSwitches = (): void => {
    const order = storeOrder();
    const entries: Array<[HTMLButtonElement | null, 1 | -1]> = [
      [nodes.previousStore, -1],
      [nodes.nextStore, 1],
    ];
    for (const [button, step] of entries) {
      if (!button) continue;
      const target = storeLabel(adjacentStore(order, state.store, step));
      const label = t(step < 0 ? "store.switch.previous" : "store.switch.next", { store: target });
      button.setAttribute("aria-label", label);
      button.title = target;
    }
  };

  const renderMasthead = (): void => {
    if (!nodes.mastLogo || !nodes.mastName || !nodes.mastShop || !nodes.mastLockup || !nodes.consoles) return;
    const look = storeTabLook(state.store);
    const plugin = currentPluginTab();
    const signature = `${state.store}|${plugin?.label ?? ""}`;
    if (signature === renderedMast) return;
    renderedMast = signature;
    const lockup = nodes.mastLockup;
    lockup.hidden = !look?.lockupUrl;
    nodes.mastLogo.hidden = Boolean(look?.lockupUrl);
    nodes.mastName.hidden = Boolean(look?.lockupUrl);
    nodes.mastShop.hidden = Boolean(look?.lockupUrl);
    if (look?.lockupUrl) {
      // The store's own logo already says its name; the text stays as the
      // picture's alternative, and comes back if the picture does not.
      lockup.src = look.lockupUrl;
      lockup.alt = `${look.name} ${look.shop()}`;
      nodes.mastName.textContent = look.name;
      nodes.mastShop.textContent = look.shop();
    } else if (look) {
      const mark = element("img", "store-mast__image");
      mark.src = look.markUrl ?? "";
      mark.alt = "";
      mark.addEventListener("error", () => { if (nodes.mastLogo) nodes.mastLogo.innerHTML = icon(look.icon); }, { once: true });
      nodes.mastLogo.replaceChildren(mark);
      nodes.mastName.textContent = look.name;
      nodes.mastShop.textContent = look.shop();
    } else {
      // A plugin's store, or one whose plugin has not answered yet: its name
      // in the masthead, and no machines it never declared.
      nodes.mastLogo.replaceChildren(element("span", "store-mast__dot"));
      nodes.mastName.textContent = plugin?.label ?? "";
      nodes.mastShop.textContent = "";
    }
    nodes.consoles.replaceChildren(
      ...(look?.machines ?? []).map((machine) => {
        const figure = element("span", `store-console store-console--${machine.place}`);
        const picture = element("img", "store-console__art");
        picture.src = machine.src;
        picture.alt = "";
        picture.decoding = "async";
        picture.addEventListener("error", () => figure.remove(), { once: true });
        figure.append(picture);
        return figure;
      }),
    );
    // The masthead rises in again on every change of store, from a class the
    // stylesheet animates only when motion is allowed.
    const mast = nodes.consoles.parentElement;
    mast?.classList.remove("store-mast--enter");
    void mast?.offsetWidth;
    mast?.classList.add("store-mast--enter");
  };

  const restSectionTitle = (): string => {
    if (state.store.startsWith("plugin:")) return t("store.section.allGames");
    if (state.store === "all") {
      return hasExclusives(state.home.games) ? t("store.section.allExclusives") : t("store.section.allGames");
    }
    return t("store.section.moreExclusives");
  };

  const buildSection = (
    key: string,
    title: string,
    cards: HTMLElement[],
    variant: "row" | "grid",
  ): HTMLElement => {
    const section = element("section", `store-section store-section--${key}`);
    const heading = element("h2", "store-section__title", title);
    heading.id = `store-section-${key}`;
    section.setAttribute("aria-labelledby", heading.id);
    const grid = element("div", `store-grid store-grid--${variant}`);
    grid.setAttribute("role", "list");
    // A row of three is one band for the keys; the long grid is walked by
    // position, so down goes to the card below rather than out of the grid.
    if (variant === "row") grid.setAttribute("data-nav-row", "");
    grid.append(...cards);
    section.append(heading, grid);
    return section;
  };

  /**
   * The card set, not the state inside a card. A download stepping from 41% to
   * 42% must never land here. The Quiky slug is part of it because a plugin
   * that finishes loading after the first paint adds a control to cards that
   * already exist.
   */
  const shelfSignature = (games: GameSummary[]): string =>
    `${state.store}|${state.query.trim()}|${games
      .map((game) => `${game.id}:${game.wishlisted ? 1 : 0}:${quikyTitleFor(game)?.slug ?? ""}`)
      .join("|")}`;

  const renderShelf = (games: GameSummary[]): void => {
    const shelf = nodes.shelf;
    const empty = nodes.emptyState;
    if (!shelf || !empty) return;
    const signature = shelfSignature(games);
    if (signature !== renderedShelf) {
      renderedShelf = signature;
      for (const key of [...installNodes.keys()]) {
        if (!key.startsWith("quiky:")) installNodes.delete(key);
      }
      compatNodes.clear();
      let index = 0;
      const card = (game: GameSummary, rank?: number): HTMLElement => buildCard(game, index++, rank);
      const sections: HTMLElement[] = [];
      if (state.query.trim()) {
        if (games.length) sections.push(buildSection("results", t("store.section.results"), games.map((game) => card(game)), "grid"));
      } else {
        const { featured, topRated, rest } = selectStoreSections(games);
        if (featured.length) sections.push(buildSection("featured", t("store.recommended"), featured.map((game) => card(game)), "row"));
        if (topRated.length) {
          sections.push(
            buildSection("top-rated", t("store.section.topRated"), topRated.map((entry) => card(entry.game, entry.rank)), "row"),
          );
        }
        if (rest.length) sections.push(buildSection("rest", restSectionTitle(), rest.map((game) => card(game)), "grid"));
      }
      shelf.replaceChildren(...sections);
    }
    shelf.hidden = games.length === 0;
    empty.hidden = games.length > 0;
    if (games.length === 0) {
      const brandEmpty = !state.query.trim() && state.store !== "all";
      empty.replaceChildren(
        iconElement(brandEmpty ? "sparkle" : "search"),
        element("h2", "store-empty__title", brandEmpty ? t("store.empty.brand") : t("store.empty.title")),
      );
    }
    renderInstallState();
    syncCompatibilityNodes(games);
    void ensureCompatibility(games);
  };

  /**
   * Paints or removes the bottom-left compatibility pill on a Store card in
   * place, without rebuilding the shelf when async AppleGamingWiki lookups
   * arrive after the first paint.
   */
  const renderCardCompatibility = (
    card: HTMLElement,
    media: HTMLElement,
    compat: GameCompatibility | null,
  ): void => {
    const existing = media.querySelector(".store-card__compat");
    existing?.remove();
    card.classList.toggle("store-card--has-compat", Boolean(compat));
    if (!compat) return;
    const pill = element(
      "span",
      `store-card__compat store-card__compat--${compat.rating}`,
    );
    pill.dataset.compatRating = compat.rating;
    const tooltip = formatCompatibilityTooltip(compat);
    pill.title = tooltip;
    pill.setAttribute("aria-label", t("compat.aria", { summary: tooltip }));
    const dot = element("span", "store-card__compat-dot");
    dot.setAttribute("aria-hidden", "true");
    pill.append(dot, element("span", "store-card__compat-label", formatCompatibilityBadge(compat)));
    media.append(pill);
  };

  const paintGameCompatibility = (gameId: string, compat: GameCompatibility | null): void => {
    const targets = compatNodes.get(gameId);
    if (!targets) return;
    for (const target of targets) {
      renderCardCompatibility(target.card, target.media, compat);
    }
  };

  /**
   * Keeps already-mounted cards in sync when `get_store_home` delivers cached
   * compatibility for the exact same card set the initial loading pass painted.
   */
  const syncCompatibilityNodes = (games: GameSummary[]): void => {
    for (const game of games) {
      if (game.compatibility) compatByGameId.set(game.id, game.compatibility);
      const compat = compatByGameId.get(game.id) ?? null;
      if (compat) paintGameCompatibility(game.id, compat);
    }
  };

  const ensureCompatibility = async (games: GameSummary[]): Promise<void> => {
    const context = activation;
    if (!isActive(context) || !client.getCompatibility || state.phase === "loading" || games.length === 0) return;
    const pending: CompatibilityLookupInput[] = [];
    for (const game of games) {
      if (game.compatibility && !compatByGameId.has(game.id)) {
        compatByGameId.set(game.id, game.compatibility);
      }
      const existing = compatByGameId.get(game.id);
      if (compatRequested.has(game.id)) continue;
      if (existing && existing.source !== "platform") continue;
      compatRequested.add(game.id);
      pending.push({
        id: game.id,
        title: game.title,
        supportedPlatforms: game.supportedPlatforms,
        availablePlatforms: game.availablePlatforms,
      });
    }
    if (pending.length === 0) return;
    try {
      const results = await client.getCompatibility(pending, context.signal);
      if (!isActive(context)) {
        for (const item of pending) compatRequested.delete(item.id);
        return;
      }
      for (const [gameId, compat] of Object.entries(results)) {
        compatByGameId.set(gameId, compat);
        paintGameCompatibility(gameId, compat);
      }
    } catch {
      for (const item of pending) compatRequested.delete(item.id);
      // Compatibility enrichment is optional and never fails the shelf.
    }
  };

  const buildCard = (game: GameSummary, index: number, rank?: number): HTMLElement => {
    const card = element("article", `store-card${rank ? " store-card--ranked" : ""}`);
    card.dataset.gameId = game.id;
    card.setAttribute("role", "listitem");

    const open = element("button", "store-card__open");
    open.type = "button";
    open.dataset.focusKey = `game-${game.id}`;
    open.dataset.navOpen = game.id;
    open.setAttribute(
      "aria-label",
      rank ? t("store.card.ranked", { rank, title: game.title }) : t("store.card.open", { title: game.title }),
    );

    const media = element("span", "store-card__media");
    const art = element("img", "store-card__art");
    // The card is the key art the game is sold with — its capsule — which
    // carries the wordmark. The wide banner is the detail's job. Each fallback
    // is tried once.
    const artSources = [game.landscapeUrl, game.heroUrl, game.coverUrl].filter(Boolean);
    const titleNode = element("span", "store-card__title", game.title);
    const showTitle = (): void => {
      if (!titleNode.isConnected) media.append(titleNode);
    };
    let artIndex = 0;
    art.alt = "";
    art.loading = index < 6 ? "eager" : "lazy";
    art.decoding = "async";
    art.addEventListener("error", () => {
      artIndex += 1;
      if (artIndex < artSources.length) art.src = artSources[artIndex];
      else {
        // No source answered. The name is the only thing that can still say
        // which game this card is, even when the first source had a wordmark.
        media.classList.add("store-card__media--missing");
        showTitle();
      }
    });
    media.append(art, element("span", "store-card__veil"));
    // Store art carries the game's name — that is what it is for. The shelf's
    // own files are `capsule.jpg`; a game that arrives live from Steam brings
    // `capsule_616x353.jpg`, or `header.jpg`. Printing a title over any of them
    // shows the name twice while the art is there to be read.
    const artHasWordmark = /\/(capsule[^/]*|header)\.jpg(\?|$)/.test(artSources[0] ?? "");
    if (!artHasWordmark) showTitle();
    if (artSources.length === 0) {
      media.classList.add("store-card__media--missing");
    } else {
      art.src = artSources[0];
    }
    if (rank) {
      const numeral = element("span", "store-card__rank", String(rank));
      numeral.setAttribute("aria-hidden", "true");
      media.append(numeral);
    }
    // A shop that quoted nothing leaves the slot empty rather than printing a
    // blank price the shopper would read as "free".
    const price = priceLabel(game);
    if (price) media.append(element("span", "store-card__price", price));
    const compat = compatByGameId.get(game.id) ?? game.compatibility ?? null;
    if (compat) compatByGameId.set(game.id, compat);
    renderCardCompatibility(card, media, compat);
    const list = compatNodes.get(game.id) ?? [];
    list.push({ card, media });
    compatNodes.set(game.id, list);
    open.append(media);
    open.addEventListener("click", () => openGame(game, media));

    const wishlist = element("button", "store-card__wishlist");
    wishlist.type = "button";
    wishlist.dataset.focusKey = `wishlist-${game.id}`;
    wishlist.dataset.navSkip = "";
    wishlist.setAttribute("aria-pressed", String(game.wishlisted));
    wishlist.setAttribute(
      "aria-label",
      game.wishlisted
        ? t("store.wishlist.removeLabel", { title: game.title })
        : t("store.wishlist.addLabel", { title: game.title }),
    );
    wishlist.append(iconElement(game.wishlisted ? "heart-filled" : "heart"));
    wishlist.addEventListener("click", (event) => {
      event.stopPropagation();
      void handleWishlist(game);
    });
    // A plugin's game is not in any shop the library can wishlist from.
    card.append(open);
    if (!isPluginGame(game)) card.append(wishlist);

    const quikyTitle = quikyTitleFor(game);
    if (quikyTitle) {
      const install = buildInstall(game.id, quikyTitle, game.id);
      media.append(install.meter);
      card.append(install.button);
    }
    return card;
  };

  /**
   * Every change the installer reports. A phase tick repaints the nodes it
   * owns; only a change to the card set itself — a plugin that just became
   * available, a title that just started matching — rebuilds the shelf.
   */
  const onQuikyChange = (): void => {
    if (!nodes.shelf) return;
    const games = visibleGames();
    if (shelfSignature(games) === renderedShelf) renderInstallState();
    else renderShelf(games);
    renderQuikySearch();
  };

  const teardownQuiky = (): void => {
    quikyOff?.();
    quikyOff = null;
    quiky?.dispose();
    quiky = null;
    installNodes.clear();
  };

  const renderStatus = (): void => {
    if (!nodes.status) return;
    const message = transientStatus || state.errorMessage;
    if (!message) {
      nodes.status.hidden = true;
      nodes.status.replaceChildren();
      return;
    }
    nodes.status.hidden = false;
    nodes.status.className = `store-status store-status--${state.phase}`;
    nodes.status.setAttribute("role", state.phase === "error" ? "alert" : "status");
    nodes.status.replaceChildren(
      iconElement(state.phase === "refreshing" || state.phase === "loading" ? "refresh" : "alert"),
      element("span", "store-status__copy", message),
    );
  };

  const render = (): void => {
    if (!pageRoot) return;
    const focusSnapshot = captureFocus();
    const games = visibleGames();
    renderTheme();
    renderSwitches();
    renderMasthead();
    renderShelf(games);
    renderStatus();
    renderQuikySearch();
    restoreFocus(focusSnapshot);
  };

  // ---------------------------------------------------------------------------
  // Opening a game
  // ---------------------------------------------------------------------------

  /**
   * A card opens its game's page, the same one a library game opens: the host
   * answers for a Store game and for a plugin's game alike. The page's purchase
   * and install differ, not the page. The card's picture is remembered first,
   * so the page can grow out of it.
   */
  const openGame = (game: GameSummary, media: HTMLElement): void => {
    const rect = media.getBoundingClientRect();
    rememberOpenOrigin({
      gameId: game.id,
      left: rect.left,
      top: rect.top,
      width: rect.width,
      height: rect.height,
    });
    options.navigate({ page: "game", gameId: game.id, from: "store" });
  };

  const isPluginGame = (game: GameSummary): boolean => currentPluginTab()?.games.some((entry) => entry.id === game.id) ?? false;

  // ---------------------------------------------------------------------------
  // Focus and lifecycle
  // ---------------------------------------------------------------------------

  const focusTargetFor = (focusKey: string): HTMLElement | null =>
    pageRoot?.querySelector<HTMLElement>(`[data-focus-key="${CSS.escape(focusKey)}"]`) ?? null;

  const captureFocus = (): FocusSnapshot | null => {
    const active = document.activeElement;
    if (!(active instanceof HTMLElement) || !pageRoot?.contains(active)) return null;
    const focusKey = active.dataset.focusKey;
    if (!focusKey) return null;
    const input = active instanceof HTMLInputElement ? active : null;
    return {
      focusKey,
      selectionStart: input?.selectionStart ?? null,
      selectionEnd: input?.selectionEnd ?? null,
    };
  };

  const restoreFocus = (snapshot: FocusSnapshot | null): void => {
    if (!snapshot) return;
    const target = focusTargetFor(snapshot.focusKey);
    if (!target || target === document.activeElement) return;
    target.focus({ preventScroll: true });
    if (!(target instanceof HTMLInputElement) || snapshot.selectionStart === null) return;
    try {
      target.setSelectionRange(snapshot.selectionStart, snapshot.selectionEnd ?? snapshot.selectionStart);
    } catch {
      // Some input types reject selection ranges; focus alone is enough there.
    }
  };

  const readScrollTop = (): number => Math.max(pageRoot?.scrollTop ?? 0, container?.scrollTop ?? 0);

  const writeScrollTop = (value: number): void => {
    if (pageRoot) pageRoot.scrollTop = value;
    if (container) container.scrollTop = value;
  };

  const restorePageState = (restoreState: PageRestoreState | null): void => {
    if (!pageRoot || !restoreState) return;
    writeScrollTop(Math.max(0, restoreState.scrollTop));
    if (!restoreState.focusKey) return;
    focusTargetFor(restoreState.focusKey)?.focus({ preventScroll: true });
  };

  const onOnline = (): void => {
    dispatch({ type: "connectivity-changed", online: true });
    if (activation) void refreshSources(activation);
  };
  const onOffline = (): void => dispatch({ type: "connectivity-changed", online: false });

  /** A plugin tab added, changed or removed while the Store is open. */
  const onTabsChange = (): void => {
    render();
  };

  return {
    mount(host) {
      container = host;
      // Exactly one `main` per screen. The shell wrapper is a plain `div`, so
      // this page root is that landmark — never a nested one.
      pageRoot = element("main", "store-page");
      pageRoot.tabIndex = -1;
      pageRoot.setAttribute("aria-label", t("store.page"));
      const root = pageRoot;
      // The host scrolls, as every page host does; the band under the topbar
      // follows it.
      host.addEventListener(
        "scroll",
        () => root.classList.toggle("store-page--scrolled", host.scrollTop > 8),
        { passive: true },
      );
      container.replaceChildren(pageRoot);
      buildSkeleton();
      window.addEventListener("online", onOnline);
      window.addEventListener("offline", onOffline);
      render();
    },
    activate(context) {
      activation = context;
      // `context.route` is a union; narrowing it into a local const keeps the
      // Store fields readable inside the async continuation below.
      const route = context.route;
      if (route.page !== "store") return;
      dispatch({
        type: "activate",
        store: route.store,
        query: route.query,
        online: typeof navigator === "undefined" || navigator.onLine,
      });
      tabsOff?.();
      tabsOff = onStoreTabsChange(onTabsChange);
      // A plugin installed since the last visit brings its store with it.
      void syncPluginStoreTabs();
      requestAnimationFrame(() => {
        if (isActive(context)) restorePageState(context.restoreState);
      });
      // An activation that replaces another one takes the installer with it:
      // the old controller's event subscription belongs to the old signal.
      teardownQuiky();
      compatRequested.clear();
      const controller = createQuikyController(quikyClient);
      quiky = controller;
      quikyOff = controller.onChange(onQuikyChange);
      void controller.load(context.signal).then(() => {
        if (!isActive(context)) return;
        void searchQuiky(context, route.query);
      });
      void loadOwned(context);
      // A change of tab is a re-activation too. The shelf it filters is the
      // one already loaded, so the host is only asked again once it is stale.
      const fresh = homeLoadedAt > 0 && Date.now() - homeLoadedAt < 5 * 60_000;
      const home = fresh ? Promise.resolve() : loadHome(context);
      void home.then(() => {
        if (isActive(context) && route.query.trim()) void search(context, null, false);
      });
    },
    deactivate() {
      if (statusTimer) clearTimeout(statusTimer);
      statusTimer = null;
      transientStatus = "";
      tabsOff?.();
      tabsOff = null;
      quikySearchSequence += 1;
      quikySearchPhase = "idle";
      quikySearchMessage = "";
      quikySearchResults = [];
      renderedQuikySearch = "";
      teardownQuiky();
      compatRequested.clear();
      const focusKey = captureFocus()?.focusKey ?? null;
      const restoreState: PageRestoreState = {
        scrollTop: readScrollTop(),
        focusKey,
        query: state.query,
        filters: [state.store],
      };
      activation = null;
      return restoreState;
    },
  };
}
