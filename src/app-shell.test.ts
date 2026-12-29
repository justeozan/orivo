import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppRoute } from "./contracts";
import type { GameDetailPageOptions } from "./game-detail-page";
import { mountApp } from "./app";
import type { AppPage } from "./page-lifecycle";
import { NAV_STEP_EVENT } from "./spatial-nav";

/**
 * The shell owns launching, routing, and every shared load. These doubles let
 * the tests reach that wiring without driving the Store or detail page markup,
 * which another module owns.
 */
const tauri = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(),
  detailOptions: null as GameDetailPageOptions | null,
  listeners: new Map<string, Set<(event: { payload: unknown }) => void>>(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, handler: (event: { payload: unknown }) => void) => {
    let handlers = tauri.listeners.get(event);
    if (!handlers) {
      handlers = new Set();
      tauri.listeners.set(event, handlers);
    }
    handlers.add(handler);
    return Promise.resolve(() => {
      handlers?.delete(handler);
    });
  },
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: () => Promise.resolve("0.0.0-test"),
  getTauriVersion: () => Promise.resolve("0.0.0-test"),
}));
vi.mock("@tauri-apps/api/path", () => ({
  appCacheDir: () => Promise.resolve("/cache"),
  join: (...parts: string[]) => Promise.resolve(parts.join("/")),
}));
vi.mock("./game-detail-page", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./game-detail-page")>();
  return {
    ...actual,
    // Captures the wiring the shell hands the detail page — `play` in
    // particular — so a test can request a launch the way the page does.
    createGameDetailPage: (options: GameDetailPageOptions): AppPage => {
      tauri.detailOptions = options;
      return {
        mount() {},
        activate() {},
        deactivate() {
          return null;
        },
      };
    },
  };
});

interface StubPage extends AppPage {
  readonly routes: AppRoute[];
  readonly deactivations: number[];
}

function stubPage(label: string): StubPage {
  const routes: AppRoute[] = [];
  const deactivations: number[] = [];
  return {
    routes,
    deactivations,
    mount(container) {
      const heading = document.createElement("h1");
      heading.textContent = label;
      container.append(heading);
    },
    activate(activation) {
      routes.push(activation.route);
    },
    deactivate() {
      deactivations.push(routes.length);
      return null;
    },
  };
}

/** Lets the hash listener and the async page activation settle. */
async function settle(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
  await new Promise((resolve) => setTimeout(resolve, 0));
}

/** A few more ticks, for flows that chain several host calls. */
async function settleAll(): Promise<void> {
  for (let tick = 0; tick < 8; tick += 1) await settle();
}

/**
 * Wait for the detail page's wiring to exist. The shell fetches that page on
 * demand, and a dynamic import resolves over several event-loop turns rather
 * than the fixed two `settle()` ticks the rest of these tests get by with.
 */
async function waitForDetailPage(): Promise<GameDetailPageOptions> {
  for (let attempt = 0; attempt < 50 && !tauri.detailOptions; attempt += 1) await settle();
  if (!tauri.detailOptions) throw new Error("the detail page never loaded");
  return tauri.detailOptions;
}

async function goto(hash: string): Promise<void> {
  window.location.hash = hash;
  await settle();
}

function visiblePages(root: HTMLElement): string[] {
  return Array.from(root.querySelectorAll<HTMLElement>(".app-page"))
    .filter((page) => !page.hidden)
    .map((page) => page.id);
}

function currentNavLabels(root: HTMLElement): string[] {
  return Array.from(root.querySelectorAll<HTMLElement>("[aria-current]")).map(
    (link) => link.getAttribute("aria-label") ?? "",
  );
}

/**
 * The teardown of the shell the current test mounted.
 *
 * Mounting leaves listeners on `window` and `document` and a route listener on
 * the router, which is a module singleton. Dropping the DOM does not detach
 * any of them, so without this every shell a file ever mounted re-rendered on
 * every navigation — by the fortieth test a single one cost half a second, and
 * the slowest cases timed out in CI.
 */
let detachShell: (() => void) | null = null;

afterEach(() => {
  detachShell?.();
  detachShell = null;
});

describe("application shell", () => {
  let root: HTMLElement;
  let store: StubPage;
  let detail: StubPage;

  beforeEach(async () => {
    window.location.hash = "";
    // jsdom ships no `matchMedia`; selecting a card animates the hero title.
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    document.body.replaceChildren();
    root = document.createElement("div");
    document.body.append(root);
    store = stubPage("Store");
    detail = stubPage("Game");
    detachShell = mountApp(root, { storePage: store, gameDetailPage: detail });
    await settle();
  });

  it("mounts the topbar once and shows only the routed page", async () => {
    expect(visiblePages(root)).toEqual(["app-page-library"]);

    await goto("#/store");
    expect(visiblePages(root)).toEqual(["app-page-store"]);

    await goto("#/settings/appearance");
    expect(visiblePages(root)).toEqual(["app-page-settings"]);

    await goto("#/library");
    expect(visiblePages(root)).toEqual(["app-page-library"]);
    expect(root.querySelectorAll(".topbar")).toHaveLength(1);
  });

  it("marks exactly one navigation link as current on every route", async () => {
    expect(currentNavLabels(root)).toEqual(["Library"]);

    await goto("#/store");
    expect(currentNavLabels(root)).toEqual(["Store"]);

    await goto("#/settings/data");
    expect(currentNavLabels(root)).toEqual(["Settings"]);

    // A detail page keeps the origin section marked, never zero and never two.
    await goto("#/games/steam%3A42?from=store");
    expect(currentNavLabels(root)).toEqual(["Store"]);

    await goto("#/nowhere");
    expect(currentNavLabels(root)).toEqual(["Library"]);
  });

  // On a console a tab is open the moment it is reached: walking the bar with
  // the keys or the pad changes page with no second press. The pointer still
  // has to click.
  it("opens a page as soon as the keys reach its link, and not for a pointer", async () => {
    const store = root.querySelector<HTMLButtonElement>("[data-nav-page='store']")!;
    const settings = root.querySelector<HTMLButtonElement>("[data-nav-page='settings']")!;

    document.body.dataset.inputMode = "pointer";
    store.focus();
    await settle();
    expect(window.location.hash).toBe("");

    document.body.dataset.inputMode = "keyboard";
    settings.focus();
    await settle();
    expect(window.location.hash).toBe("#/settings/general");
    expect(currentNavLabels(root)).toEqual(["Settings"]);

    document.body.dataset.inputMode = "gamepad";
    store.focus();
    await settle();
    expect(window.location.hash.startsWith("#/store")).toBe(true);
    expect(currentNavLabels(root)).toEqual(["Store"]);
  });

  // Coming up into the bar lands on the page on screen, never on a link the
  // keys last stood on — standing on a link opens it.
  it("marks the current page's link as where the keys land", async () => {
    const selected = (): string[] =>
      Array.from(root.querySelectorAll<HTMLElement>(".primary-nav [data-nav-selected]")).map(
        (link) => link.dataset.navPage ?? "",
      );
    expect(selected()).toEqual(["library"]);
    await goto("#/store");
    expect(selected()).toEqual(["store"]);
  });

  // One control for the mark and the player: the picture sits in the ring,
  // and the menu the mark opens starts with the profile.
  it("puts the player's picture in the mark and the profile at the top of its menu", async () => {
    expect(root.querySelector("#profile-button")).toBeNull();
    const mark = root.querySelector<HTMLButtonElement>("#library-menu-button")!;
    expect(mark.querySelector("#profile-avatar")).not.toBeNull();

    mark.click();
    const menu = root.querySelector<HTMLElement>("#library-source-menu")!;
    const name = menu.querySelector<HTMLInputElement>("#profile-name")!;
    expect(menu.hidden).toBe(false);
    expect(name).not.toBeNull();
    expect(menu.firstElementChild?.contains(name)).toBe(true);

    name.value = "Sam";
    name.dispatchEvent(new Event("input", { bubbles: true }));
    expect(mark.getAttribute("aria-label")).toBe("Sam · profile and library sources");

    // Escape from the name closes the menu and gives focus back to the mark.
    name.focus();
    name.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(menu.hidden).toBe(true);
    expect(document.activeElement).toBe(mark);
  });

  it("hands the game route to the detail page and deactivates the origin", async () => {
    await goto("#/games/steam%3A42?from=library");
    expect(detail.routes.at(-1)).toEqual({
      page: "game",
      gameId: "steam:42",
      from: "library",
    });
    expect(visiblePages(root)).toEqual(["app-page-game"]);
  });

  it("re-activates the store page in place when only its filters change", async () => {
    await goto("#/store");
    expect(store.routes).toHaveLength(1);

    await goto("#/store?category=relaxing");
    expect(store.routes).toHaveLength(2);
    // Filter changes never tear the page down and back up.
    expect(store.deactivations).toHaveLength(0);
  });

  it("switches settings sections without leaving the settings page", async () => {
    await goto("#/settings/plugins");
    const active = root.querySelector<HTMLElement>("[data-settings-panel]:not([hidden])");
    expect(active?.dataset.settingsPanel).toBe("plugins");
    expect(
      root.querySelector<HTMLButtonElement>("[data-settings-section='plugins']")?.getAttribute(
        "aria-selected",
      ),
    ).toBe("true");

    root.querySelector<HTMLButtonElement>("[data-settings-section='about']")?.click();
    await settle();
    expect(window.location.hash).toBe("#/settings/about");
    expect(
      root.querySelector<HTMLElement>("[data-settings-panel]:not([hidden])")?.dataset.settingsPanel,
    ).toBe("about");
  });

  it("makes the contextual search follow the route", async () => {
    const search = root.querySelector<HTMLInputElement>("#topbar-search")!;
    expect(search.placeholder).toBe("Search games…");

    await goto("#/store");
    expect(search.placeholder).toBe("Search the store…");

    await goto("#/settings/general");
    expect(search.placeholder).toBe("Search settings…");

    // The bar looks the same on every route: the field is never blanked out,
    // it simply searches the library from a page that has no search of its own.
    await goto("#/games/steam%3A42");
    expect(search.disabled).toBe(false);
    expect(search.placeholder).toBe("Search games…");

    await goto("#/nowhere");
    expect(search.disabled).toBe(false);
    expect(search.placeholder).toBe("Search games…");
  });

  it("keeps the search visible and takes its query to the Library from a detail page", async () => {
    const control = root.querySelector<HTMLElement>(".search-control")!;
    const search = root.querySelector<HTMLInputElement>("#topbar-search")!;

    await goto("#/games/steam%3A42?from=store");
    // No hidden 352px hole mid-bar on the pages without their own search.
    expect(control.classList.contains("is-hidden")).toBe(false);
    expect(control.getAttribute("aria-hidden")).toBeNull();

    search.value = "hollow";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    search.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(window.location.hash).toBe("#/library");
    expect(search.value).toBe("hollow");
  });

  it("keeps the topbar a banner outside every page's main landmark", () => {
    const topbar = root.querySelector<HTMLElement>(".topbar")!;
    expect(topbar.tagName).toBe("HEADER");
    // A <header> inside <main>/<section>/<article> is not a banner.
    expect(topbar.closest("main, section, article, aside, nav")).toBeNull();
    for (const page of root.querySelectorAll<HTMLElement>(".app-page")) {
      expect(page.contains(topbar)).toBe(false);
    }
  });

  it("says when the Store has content under the topbar, and forgets it on the way out", async () => {
    const topbar = root.querySelector<HTMLElement>(".topbar")!;
    const storeHost = root.querySelector<HTMLElement>("#app-page-store")!;

    await goto("#/store");
    expect(topbar.classList.contains("topbar--scrolled")).toBe(false);

    // jsdom lays nothing out, so the scroll is written rather than performed.
    Object.defineProperty(storeHost, "scrollTop", { value: 120, configurable: true });
    storeHost.dispatchEvent(new Event("scroll"));
    expect(topbar.classList.contains("topbar--scrolled")).toBe(true);

    // The Library never scrolls: its bar is clear whatever the Store left.
    await goto("#/library");
    expect(topbar.classList.contains("topbar--scrolled")).toBe(false);

    // Back on a Store that is still scrolled, the scrim is owed at once.
    await goto("#/store");
    expect(topbar.classList.contains("topbar--scrolled")).toBe(true);
  });

  it("marks the topbar when a Game Detail page is open so mobile can hide it", async () => {
    const topbar = root.querySelector<HTMLElement>(".topbar")!;
    expect(topbar.classList.contains("topbar--game-detail")).toBe(false);

    await goto("#/games/steam%3A42?from=library");
    expect(topbar.classList.contains("topbar--game-detail")).toBe(true);

    await goto("#/library");
    expect(topbar.classList.contains("topbar--game-detail")).toBe(false);
  });

  it("gives the settings tablist a single Tab stop", async () => {
    await goto("#/settings/plugins");
    const tabs = Array.from(root.querySelectorAll<HTMLButtonElement>("[role='tab']"));
    expect(tabs.length).toBeGreaterThan(1);
    expect(tabs.filter((tab) => tab.tabIndex === 0).map((tab) => tab.dataset.settingsSection)).toEqual(
      ["plugins"],
    );
    expect(tabs.filter((tab) => tab.tabIndex === -1)).toHaveLength(tabs.length - 1);
  });

  it("keeps library shortcuts off every other page", async () => {
    await goto("#/store");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    await settle();
    expect(window.location.hash).toBe("#/store");

    await goto("#/settings/general");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "i", bubbles: true }));
    await settle();
    expect(window.location.hash).toBe("#/settings/general");
  });

  it("renders a not-found page with a way back to the library", async () => {
    await goto("#/nowhere");
    expect(visiblePages(root)).toEqual(["app-page-not-found"]);
    const back = root.querySelector<HTMLButtonElement>("[data-app-action='go-library']");
    expect(back).not.toBeNull();

    back?.click();
    await settle();
    expect(visiblePages(root)).toEqual(["app-page-library"]);
  });

  // The landscape art is 1920 pixels wide and only the selected card shows it.
  // Every card used to fetch it, which on a phone was dozens of megabytes
  // racing the wallpaper.
  it("fetches landscape art only for the selected card and its neighbours", () => {
    const cards = Array.from(root.querySelectorAll<HTMLButtonElement>("#game-cards .game-card"));
    const selected = cards.findIndex((card) => card.classList.contains("is-selected"));
    expect(selected).toBeGreaterThanOrEqual(0);
    cards.forEach((card, index) => {
      const landscape = card.querySelector<HTMLImageElement>(".card-art--landscape")!;
      const near = Math.abs(index - selected) <= 1;
      expect(landscape.hasAttribute("src"), `card ${index}`).toBe(near);
    });
    expect(cards[selected].querySelector<HTMLImageElement>(".card-art--portrait")!.fetchPriority).toBe("high");
  });

  // A sourceless <img> is a broken-picture glyph in Android's WebView: a card
  // whose every picture failed hides it and wears the game's name.
  it("gives a card with no loadable picture its name instead of a broken one", () => {
    const card = root.querySelector<HTMLButtonElement>("#game-cards .game-card:not(.is-selected)")!;
    const portrait = card.querySelector<HTMLImageElement>(".card-art--portrait")!;
    const attempts = new Set<string>();
    for (let guard = 0; guard < 6 && portrait.hasAttribute("src"); guard += 1) {
      attempts.add(portrait.getAttribute("src")!);
      portrait.dispatchEvent(new Event("error"));
    }
    expect(attempts.size).toBeGreaterThan(0);
    expect(portrait.hasAttribute("src")).toBe(false);
    expect(portrait.classList.contains("is-missing")).toBe(true);
    expect(card.classList.contains("is-art-missing")).toBe(true);
    const fallback = card.querySelector<HTMLElement>(".card-fallback__title")!;
    expect(fallback.textContent).toBe(card.getAttribute("aria-label")!.replace(/^Open details for /, ""));
  });

  it("deploys on the first card click and opens the detail page on a second click", async () => {
    const cards = Array.from(root.querySelectorAll<HTMLButtonElement>("#game-cards .game-card"));
    expect(cards.length).toBeGreaterThan(1);
    const card = cards[1];
    expect(card.classList.contains("is-selected")).toBe(false);

    card.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    card.click();
    await settle();
    expect(card.classList.contains("is-selected")).toBe(true);
    expect(window.location.hash.startsWith("#/games/")).toBe(false);

    card.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    card.click();
    await settle();
    expect(window.location.hash.startsWith("#/games/")).toBe(true);
    expect(detail.routes.at(-1)?.page).toBe("game");
  });

  it("offers one add-source entry and no store rows in the library menu", () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    const menu = root.querySelector<HTMLElement>("#library-source-menu")!;
    expect(menu.hidden).toBe(false);

    // Connected stores are managed in Settings, so the Sources list holds
    // nothing at all until a Steam account brings its installed-games import.
    expect(menu.querySelector("[data-library-action='source-steam']")).toBeNull();
    expect(menu.querySelector("#library-source-list")?.textContent).toBe("");
    expect(menu.querySelectorAll("[data-library-action='add-source']")).toHaveLength(1);
  });

  // Winlator's entry point is Android's. On a desktop it must not be in the
  // menu at all — not disabled, not present-and-explaining — because this menu
  // is one of the reference screenshots.
  it("keeps the Android emulator entries off a desktop", () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    const menu = root.querySelector<HTMLElement>("#library-source-menu")!;
    expect(menu.querySelector("[data-library-action='winlator-folder']")).toBeNull();
    expect(menu.querySelector("[data-library-action='console-folder']")).toBeNull();
    expect(menu.textContent).not.toContain("Winlator");
    // These are Android applications; a desktop row for them would be a dead end,
    // and this menu is one of the reference screenshots.
    expect(menu.textContent).not.toContain("RetroArch");
    expect(menu.textContent).not.toContain("PPSSPP");
  });

  // On a phone the pills only show while the menu is open, so a finger going
  // down on one must not close it: the pill would be hidden before its click.
  // The click closes the menu itself, on every screen.
  it("lets a pill be pressed while the menu is open, and closes the menu on its click", async () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    const menu = root.querySelector<HTMLElement>("#library-source-menu")!;
    const topbar = root.querySelector<HTMLElement>(".topbar")!;
    const store = root.querySelector<HTMLButtonElement>("[data-nav-page='store']")!;
    expect(topbar.classList.contains("is-library-menu-open")).toBe(true);

    store.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    expect(menu.hidden).toBe(false);
    expect(topbar.classList.contains("is-library-menu-open")).toBe(true);

    store.click();
    await settle();
    expect(window.location.hash.startsWith("#/store")).toBe(true);
    expect(menu.hidden).toBe(true);
    expect(topbar.classList.contains("is-library-menu-open")).toBe(false);

    // Anywhere else still closes it on the way down.
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    expect(menu.hidden).toBe(false);
    root.querySelector<HTMLElement>(".selector")!.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
    expect(menu.hidden).toBe(true);
  });

  // The menu is where Orivo gets extended; the plugins shortcut is the one
  // hop from there to where the extensions are managed.
  it("offers a plugins shortcut that lands on Settings › Plugins", async () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    const menu = root.querySelector<HTMLElement>("#library-source-menu")!;
    const trigger = menu.querySelector<HTMLButtonElement>("[data-library-action='plugins']");
    expect(trigger).not.toBeNull();
    trigger!.click();
    await settle();
    expect(window.location.hash).toBe("#/settings/plugins");
    expect(menu.hidden).toBe(true);
  });
});

/**
 * These cover the silent, expensive failures: launching the wrong game, losing
 * a deep-linked Wine attachment, and dropping an import that lands after the
 * user moved on. All three need the desktop backend, so the runtime is faked.
 */
describe("application shell against the desktop backend", () => {
  const alpha = {
    id: "local:alpha",
    title: "Alpha",
    source: "local",
    launchable: true,
  };
  const beta = {
    id: "local:beta",
    title: "Beta",
    source: "local",
    launchable: true,
  };
  let root: HTMLElement;
  const backend = {
    library: [] as Record<string, unknown>[],
    /** When set, `get_library` blocks on it, so a load can be made to land late. */
    gate: null as Promise<void> | null,
    sources: [] as Record<string, unknown>[],
    sourceSync: null as Record<string, unknown> | null,
    providers: [] as Record<string, unknown>[],
    /** What `get_steam_account_status` reports: the Steam row renders from it. */
    steamStatus: { connected: false, steamId: "", method: "", personaName: "" } as Record<
      string,
      unknown
    >,
    /** What `get_installed_runners` reports: the runners panel renders from it. */
    runners: [] as Record<string, unknown>[],
    /** The installed plugins `get_plugin_catalog` reports. */
    plugins: [] as Record<string, unknown>[],
    /** What `get_wine_runner_settings` reports: ready, or missing on this Mac. */
    wineRunner: { state: "ready", available: true, version: "9.0", message: "" } as Record<string, unknown>,
    /** What `emulators_status` reports: null keeps the desktop without emulators. */
    emulators: null as Record<string, unknown> | null,
    /** The saved gaming PC. */
    streamHost: "",
  };

  const mount = (): void => {
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
  };

  const launchedGameIds = (): unknown[] =>
    tauri.invoke.mock.calls
      .filter(([command]) => command === "launch_game")
      .map(([, args]) => args?.gameId);

  const libraryCardIds = (): string[] =>
    Array.from(root.querySelectorAll<HTMLElement>("#game-cards .game-card")).map(
      (card) => card.dataset.gameId ?? "",
    );

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    // jsdom ships no `matchMedia`; the hero title transition asks for it.
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    backend.library = [alpha];
    backend.gate = null;
    backend.sources = [];
    backend.sourceSync = null;
    backend.providers = [];
    backend.plugins = [];
    backend.wineRunner = { state: "ready", available: true, version: "9.0", message: "" };
    backend.emulators = null;
    backend.streamHost = "";
    backend.runners = [];
    tauri.detailOptions = null;
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    tauri.invoke.mockImplementation(async (command) => {
      switch (command) {
        case "get_library":
          if (backend.gate) await backend.gate;
          return backend.library;
        case "import_game":
          return { id: beta.id };
        case "get_preferences":
          return {};
        case "get_steam_account_status":
          return backend.steamStatus;
        case "get_wine_runner_settings":
          return { runner: backend.wineRunner, profiles: [] };
        case "emulators_status":
          return backend.emulators;
        case "get_source_accounts":
          return backend.sources;
        case "get_installed_runners":
          return backend.runners;
        case "get_gamestream_settings":
          return { host: backend.streamHost };
        case "find_stream_clients":
          return [];
        case "get_plugin_catalog":
        case "refresh_plugin_registry":
          return { installed: backend.plugins, available: [] };
        case "probe_gamestream_host":
          return { state: "paired", host: backend.streamHost, games: 12 };
        case "get_store_home":
          return { providerStatuses: backend.providers };
        case "sync_source_library":
          return backend.sourceSync;
        case "disconnect_source_account":
          return 0;
        default:
          return undefined;
      }
    });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("never launches anything when the requested game is not in the library", async () => {
    mount();
    await settle();
    // The detail page is loaded on demand, so its wiring only exists once the
    // router has opened it; `mountApp` no longer builds it up front.
    await goto(`#/games/${encodeURIComponent(alpha.id)}`);
    const detail = await waitForDetailPage();

    // A deep link opened before the library landed names an id the shell has
    // never seen. Falling back to the Library's selection here would launch a
    // completely different game than the one the user is looking at.
    detail.play("steam:does-not-exist");
    await settle();
    expect(launchedGameIds()).toEqual([]);

    detail.play(alpha.id);
    await settle();
    expect(launchedGameIds()).toEqual([alpha.id]);
  });

  // Game streaming has one place: the guided setup behind its plugin's row.
  // The emulator list never shows it, and nothing else asks for the PC.
  const gamestreamPlugin = {
    id: "com.orivo.gamestream",
    name: "Game streaming",
    version: "0.2.0",
    extensions: ["runner"],
    state: "ready",
    message: "",
    trusted: true,
    rollbackTo: null,
    rollbackTrusted: null,
    updateTo: null,
  };
  const streamingRunner = (profiles: Record<string, unknown>[]) => ({
    id: "com.orivo.gamestream",
    name: "Game streaming",
    version: "0.2.0",
    state: "ready",
    message: "",
    profiles,
  });
  const streamProfile = (overrides: Record<string, unknown> = {}) => ({
    id: "runner-1",
    pluginId: "com.orivo.gamestream",
    displayName: "Game streaming",
    status: "valid",
    statusMessage: null,
    enabled: true,
    applicationLabel: "Moonlight.app",
    applicationAvailable: true,
    launchMode: "stream",
    directories: [],
    gameCount: 0,
    importComplete: false,
    importResumable: false,
    lastImportedAt: null,
    ...overrides,
  });

  it("opens the game streaming setup from its plugin row and closes it again", async () => {
    backend.plugins = [gamestreamPlugin];
    backend.runners = [streamingRunner([])];
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    const setup = root.querySelector<HTMLElement>("#gamestream-setup-panel")!;
    expect(setup.hidden).toBe(true);
    // The emulator list has no group for it, and the old host card is gone.
    expect(root.querySelector("#runners-panel [data-runner-plugin]")).toBeNull();
    expect(root.querySelector("#gamestream-panel")).toBeNull();

    root.querySelector<HTMLButtonElement>("[data-plugin-open='game-streaming']")!.click();
    await settleAll();

    expect(setup.hidden).toBe(false);
    // The setup is the whole detail beside the list (the plugin's own entries
    // wait in its ⋯), and the plugin's card says it is the one open.
    const page = root.querySelector<HTMLElement>("#plugins-catalog-panel")!;
    expect(page.hasAttribute("data-detail-open")).toBe(true);
    expect(root.querySelector<HTMLElement>("#plugin-managed-panel")!.hidden).toBe(true);
    expect(
      root.querySelector("[data-plugin-card='com.orivo.gamestream']")?.classList.contains("is-selected"),
    ).toBe(true);
    // Nothing found on this machine, so that is the one question asked.
    expect(setup.querySelector<HTMLElement>(".gs-flow")?.dataset.gsScreen).toBe("missing");
    expect(setup.textContent).toContain("Moonlight is missing");
    expect(setup.querySelector("[data-gs-action='install-moonlight']")?.textContent).toBe("Install");
    expect(setup.textContent).not.toMatch(/emulator|runner profile|granted folder|stream cards|placeholder/i);

    setup.querySelector<HTMLButtonElement>("[data-plugin-back]")!.click();
    await settleAll();
    expect(setup.hidden).toBe(true);
    expect(page.hasAttribute("data-detail-open")).toBe(false);
    expect(root.querySelector<HTMLElement>("#plugin-managed-panel")!.hidden).toBe(true);
  });

  it("opens an installed plugin's detail beside the list, with Update and Uninstall", async () => {
    backend.plugins = [
      {
        id: "dev.example.saves",
        name: "Save Keeper",
        version: "1.0.0",
        extensions: [],
        state: "ready",
        message: "",
        trusted: false,
        rollbackTo: null,
        rollbackTrusted: null,
        updateTo: "1.1.0",
      },
    ];
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    const card = root.querySelector<HTMLElement>("[data-plugin-card='dev.example.saves']")!;
    // Its shelf, how it stands, and the mark that says there is an update.
    expect(card.querySelector(".plugin-pill")?.textContent).toBe("Saves");
    expect(card.querySelector(".plugin-card__status")?.textContent).toBe("Ready");
    expect(card.textContent).toContain("v1.1.0 available");
    expect(card.querySelector(".plugin-card__flag--info")).not.toBeNull();

    card.querySelector<HTMLButtonElement>(".plugin-card__open")!.click();
    await settleAll();

    const detail = root.querySelector<HTMLElement>("#plugin-managed-panel")!;
    expect(detail.hidden).toBe(false);
    expect(detail.querySelector("[data-plugin-update='dev.example.saves']")).not.toBeNull();
    expect(detail.textContent).toContain("v1.0.0 → v1.1.0");
    // Removal and automatic updates wait in the ⋯ menu, with the version line.
    const menu = detail.querySelector<HTMLElement>(".plugin-menu")!;
    expect(menu.hidden).toBe(true);
    expect(menu.querySelector("[data-plugin-uninstall='dev.example.saves']")).not.toBeNull();
    expect(menu.querySelector(".plugin-menu__meta")?.textContent).toBe("v1.0.0 · Community · Manual updates");
    expect(root.querySelector("#plugins-automatic-updates")).toBeNull();
    detail.querySelector<HTMLButtonElement>(".plugin-dots")!.click();
    expect(menu.hidden).toBe(false);
    menu.querySelector<HTMLButtonElement>("[data-plugin-auto-updates='on']")!.click();
    await settleAll();
    expect(tauri.invoke.mock.calls.some(([command, args]) =>
      command === "set_plugin_update_policy" && (args as { automatic?: boolean })?.automatic === true,
    )).toBe(true);
    // The list and the catalogue stay where they are.
    expect(root.querySelector<HTMLElement>("#plugins-catalog-panel")!.hidden).toBe(false);
    expect(root.querySelector("[data-plugin-card='dev.example.saves']")?.classList.contains("is-selected")).toBe(true);
  });

  it("keeps a labeled plugin package picker at the right of the catalogue header", async () => {
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    const installFromFile = root.querySelector<HTMLButtonElement>("[data-plugin-install-file]");
    expect(installFromFile).not.toBeNull();
    expect(installFromFile?.classList.contains("plugins-debug-only")).toBe(false);
    expect(installFromFile?.classList.contains("plugins-group__add")).toBe(true);
    expect(installFromFile?.textContent?.trim()).toBe("Add plugin");
    expect(installFromFile?.closest(".plugins-group__header-actions")).not.toBeNull();
    expect(root.querySelector(".plugins-group__header-actions .plugins-search")).toBeNull();
    expect(root.querySelector(".plugins-group__controls .plugins-search")).not.toBeNull();
    expect(root.querySelector("#plugins-installed-list")?.classList.contains("plugins-mine--scrollable")).toBe(true);

    installFromFile!.click();
    await settleAll();

    expect(tauri.invoke).toHaveBeenCalledWith("install_plugin_from_file");
  });

  it("offers Wine and Whisky in the catalogue until they are set up", async () => {
    backend.wineRunner = { state: "unavailable", available: false, version: "", message: "" };
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    const installed = root.querySelector<HTMLElement>("#plugins-installed-list")!;
    const catalog = root.querySelector<HTMLElement>("#plugins-catalog-list")!;
    expect(installed.querySelector("[data-plugin-card='wine']")).toBeNull();
    const wine = catalog.querySelector<HTMLElement>("[data-plugin-card='wine']")!;
    expect(wine).not.toBeNull();
    expect(wine.querySelector("img")?.getAttribute("src")).toBe("/media/plugins/wine.png");
    const whisky = catalog.querySelector<HTMLElement>("[data-plugin-card='com.orivo.whisky']")!;
    expect(whisky).not.toBeNull();
    expect(whisky.querySelector("img")?.getAttribute("src")).toBe("/media/plugins/whisky.png");

    // Missing Wine is still reachable: its catalogue card opens its setup panel.
    wine.querySelector<HTMLButtonElement>("[data-plugin-open='wine']")!.click();
    await settleAll();
    expect(root.querySelector<HTMLElement>("#wine-settings-panel")!.hidden).toBe(false);
    expect(root.querySelector("[data-plugin-card='wine']")?.classList.contains("is-selected")).toBe(true);
  });

  it("stops offering Whisky in the catalogue once its package was added", async () => {
    backend.plugins = [{ ...gamestreamPlugin, id: "com.orivo.whisky", name: "Whisky" }];
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    expect(root.querySelector("#plugins-catalog-list [data-plugin-card='com.orivo.whisky']")).toBeNull();
    expect(root.querySelector("#plugins-installed-list [data-plugin-card='com.orivo.whisky']")).not.toBeNull();
  });

  it("offers Switch and Dolphin in the catalogue until they are installed", async () => {
    backend.emulators = {
      supported: true,
      switchEmulator: "lichii",
      managed: [
        { id: "lichii", label: "Lichii", ready: false, version: null, folder: null, installable: true },
        { id: "dolphin", label: "Dolphin", ready: false, version: null, folder: null, installable: true },
      ],
      custom: [],
      installing: null,
    };
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    const catalog = root.querySelector<HTMLElement>("#plugins-catalog-list")!;
    const switchCard = catalog.querySelector<HTMLElement>("[data-plugin-card='switch-emulator']")!;
    const dolphin = catalog.querySelector<HTMLElement>("[data-plugin-card='dolphin']")!;
    expect(switchCard).not.toBeNull();
    expect(dolphin).not.toBeNull();
    expect(switchCard.querySelector("img")?.getAttribute("src")).toBe("/media/plugins/switch.png");
    expect(dolphin.querySelector("img")?.getAttribute("src")).toBe("/media/plugins/dolphin.png");
    expect(root.querySelector("#plugins-installed-list [data-plugin-card='switch-emulator']")).toBeNull();
    expect(root.querySelector("#plugins-installed-list [data-plugin-card='dolphin']")).toBeNull();

    // Their catalogue card opens the panel where Orivo installs them.
    dolphin.querySelector<HTMLButtonElement>("[data-plugin-open='dolphin']")!.click();
    await settleAll();
    expect(root.querySelector<HTMLElement>("#dolphin-panel")!.hidden).toBe(false);
  });

  it("opens the first plugin beside the list when none was picked, and says how each one stands", async () => {
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    // No "pick a plugin": Wine, first in the list, is open.
    expect(root.querySelector("#plugins-detail-empty")).toBeNull();
    expect(root.querySelector<HTMLElement>("#wine-settings-panel")!.hidden).toBe(false);
    const wine = root.querySelector<HTMLElement>("[data-plugin-card='wine']")!;
    expect(wine.classList.contains("is-selected")).toBe(true);
    // Opened by default, not picked: a narrow window still shows the list first.
    expect(root.querySelector("#plugins-catalog-panel")!.hasAttribute("data-detail-open")).toBe(false);
    // Its state, not "Built in", under the name.
    const status = wine.querySelector<HTMLElement>(".plugin-card__status")!;
    expect(status.textContent).toBe("Ready");
    expect(status.dataset.tone).toBe("ok");

    // Leaving the section opens nothing behind it.
    await goto("#/settings/general");
    await settleAll();
    expect(root.querySelector<HTMLElement>("#wine-settings-panel")!.hidden).toBe(true);
  });

  it("shows how a finished game streaming setup stands instead of the wizard", async () => {
    backend.plugins = [gamestreamPlugin];
    backend.runners = [streamingRunner([streamProfile({ gameCount: 12 })])];
    backend.streamHost = "my-pc.local";
    mount();
    await goto("#/settings/plugins");
    await settleAll();

    root.querySelector<HTMLButtonElement>("[data-plugin-open='game-streaming']")!.click();
    await settleAll();

    const setup = root.querySelector<HTMLElement>("#gamestream-setup-panel")!;
    expect(setup.querySelector<HTMLElement>(".gs-flow")?.dataset.gsScreen).toBe("host");
    expect(setup.querySelector(".gs-host__name")?.textContent).toBe("my-pc.local");
    expect(setup.textContent).toContain("Online");
    expect(setup.textContent).toContain("12 games");
    expect(setup.querySelector("[data-gs-action='open-library']")?.textContent).toBe("See my games");
    // The plugin's removal is in the setup's own ⋯ menu.
    expect(setup.querySelector(".plugin-menu [data-plugin-uninstall='com.orivo.gamestream']")).not.toBeNull();
    // Its card says it is ready, and with which app and PC.
    const card = root.querySelector<HTMLElement>("[data-plugin-card='com.orivo.gamestream']")!;
    expect(card.querySelector(".plugin-card__status")?.textContent).toBe("Ready · 12 games");
    expect(card.textContent).toContain("Moonlight · my-pc.local");
    // The PC was asked about on arrival rather than trusted from last time.
    expect(
      tauri.invoke.mock.calls.filter(([command]) => command === "probe_gamestream_host"),
    ).toHaveLength(1);
  });

  // A game installed here and streamable from another machine is one game with
  // two ways to start it. Nothing in Orivo is modal, so the question is asked
  // beside the button that raised it.
  const twoWayGame = {
    id: "local:a-way-out",
    title: "A Way Out",
    source: "local",
    launchable: true,
    launchOptions: [
      { id: "launch-local", label: "This computer", launchable: true, remote: false },
      { id: "launch-stream", label: "Moonlight", launchable: true, remote: true },
    ],
  };

  it("asks which way to start a game that can be started two ways", async () => {
    backend.library = [twoWayGame];
    mount();
    await settle();
    // This describe keeps one mock across its tests, so a launch recorded by an
    // earlier one would be counted here.
    tauri.invoke.mockClear();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    const menu = root.querySelector<HTMLElement>("#play-launch-menu")!;
    expect(menu.hidden).toBe(false);
    expect(
      [...menu.querySelectorAll<HTMLButtonElement>("button")].map((button) => button.textContent),
    ).toEqual(["This computer", "Moonlight"]);
    // Nothing starts until the question is answered.
    expect(launchedGameIds()).toEqual([]);

    menu.querySelector<HTMLButtonElement>("[data-launch-option='launch-stream']")!.click();
    await settle();

    expect(menu.hidden).toBe(true);
    expect(
      tauri.invoke.mock.calls
        .filter(([command]) => command === "launch_game")
        .map(([, args]) => args?.launchOption),
    ).toEqual(["launch-stream"]);
  });

  it("never asks when there is only one way to start a game", async () => {
    backend.library = [{ ...twoWayGame, launchOptions: [twoWayGame.launchOptions[0]] }];
    mount();
    await settle();
    tauri.invoke.mockClear();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(root.querySelector<HTMLElement>("#play-launch-menu")!.hidden).toBe(true);
    expect(launchedGameIds()).toEqual(["local:a-way-out"]);
  });

  // A way of starting that the host says cannot work right now is not a choice.
  it("does not offer a way to start that the host reported as unusable", async () => {
    backend.library = [
      {
        ...twoWayGame,
        launchOptions: [
          twoWayGame.launchOptions[0],
          { ...twoWayGame.launchOptions[1], launchable: false },
        ],
      },
    ];
    mount();
    await settle();
    tauri.invoke.mockClear();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(root.querySelector<HTMLElement>("#play-launch-menu")!.hidden).toBe(true);
    expect(launchedGameIds()).toEqual(["local:a-way-out"]);
  });

  it("lists every connectable store and signs into the one that was clicked", async () => {
    backend.sources = [
      { provider: "gog", label: "GOG", connected: true, accountLabel: "player-one", style: "token", sharesSignInWith: [], launchable: true },
    ];
    mount();
    await goto("#/settings/libraries");

    const rows = Array.from(
      root.querySelectorAll<HTMLElement>("[data-source-row]"),
    ).map((row) => row.dataset.sourceRow);
    // Steam heads the same list as the rest: it is a store like any other to
    // the person reading this page, even though it has its own backend.
    expect(rows).toEqual([
      "steam",
      "epic",
      "gog",
      "ubisoft",
      "xbox",
      "microsoft-store",
      "instant-gaming",
    ]);

    // A connected store offers a sync, a disconnected one offers a connect.
    const action = (provider: string, name: string): HTMLButtonElement | null =>
      root.querySelector(`[data-source-action='${name}'][data-source-provider='${provider}']`);
    expect(action("gog", "sync")).not.toBeNull();
    expect(action("gog", "connect")).toBeNull();
    expect(action("epic", "connect")).not.toBeNull();

    action("epic", "connect")!.click();
    await settle();
    expect(
      tauri.invoke.mock.calls.filter(([command]) => command === "connect_source_account"),
    ).toEqual([["connect_source_account", { provider: "epic" }]]);
  });

  it("syncs a connected store and reports what could not be read", async () => {
    backend.sources = [
      { provider: "epic", label: "Epic Games", connected: true, accountLabel: "player-one", style: "token", sharesSignInWith: [], launchable: true },
    ];
    backend.sourceSync = {
      provider: "epic",
      label: "Epic Games",
      totalGames: 5,
      importedGames: 4,
      updatedGames: 0,
      skippedGames: 1,
    };
    mount();
    await goto("#/settings/libraries");

    root
      .querySelector<HTMLButtonElement>(
        "[data-source-action='sync'][data-source-provider='epic']",
      )!
      .click();
    await settle();

    expect(
      tauri.invoke.mock.calls.filter(([command]) => command === "sync_source_library"),
    ).toEqual([["sync_source_library", { provider: "epic" }]]);
    // A partial import is never rounded up to a clean one.
    expect(root.querySelector("#source-accounts-body")?.textContent).toContain(
      "1 game could not be read",
    );
  });

  it("asks whether to keep imported games before disconnecting a store", async () => {
    backend.sources = [
      { provider: "gog", label: "GOG", connected: true, accountLabel: "player-one", style: "token", sharesSignInWith: [], launchable: true },
    ];
    mount();
    await goto("#/settings/libraries");

    root
      .querySelector<HTMLButtonElement>(
        "[data-source-action='disconnect'][data-source-provider='gog']",
      )!
      .click();
    await settle();

    // Signing out and forgetting a library are two decisions, so nothing is
    // sent until the second one is made.
    expect(
      tauri.invoke.mock.calls.filter(([command]) => command === "disconnect_source_account"),
    ).toEqual([]);

    root
      .querySelector<HTMLButtonElement>(
        "[data-source-action='disconnect-keep'][data-source-provider='gog']",
      )!
      .click();
    await settle();
    expect(
      tauri.invoke.mock.calls.filter(([command]) => command === "disconnect_source_account"),
    ).toEqual([["disconnect_source_account", { provider: "gog", forgetGames: false }]]);
  });

  it("never paints one game's artwork onto another", async () => {
    // Cached artwork arrives as an opaque `cache:` token, which cannot be
    // resolved to a URL synchronously. Falling back to the first fixture here
    // is what put Elden Ring's cover on every synced game, and only the first
    // handful of cards were ever hydrated back to the truth.
    backend.library = [
      { ...alpha, id: "xbox:1", title: "Sea of Thieves", source: "xbox", coverUrl: "cache:x1-usercover-7.jpg", heroUrl: "", landscapeUrl: "" },
      { ...alpha, id: "xbox:2", title: "It Takes Two", source: "xbox", coverUrl: "", heroUrl: "", landscapeUrl: "" },
    ];
    mount();
    await settle();

    const covers = Array.from(
      root.querySelectorAll<HTMLImageElement>("#game-cards .game-card img"),
    ).map((image) => image.getAttribute("src") ?? "");
    // Whatever a card shows, it is never the artwork of a different game.
    expect(covers.some((source) => source.includes("elden"))).toBe(false);
    expect(covers.some((source) => source.includes("cyberpunk"))).toBe(false);
  });

  it("hydrates every rendered card, not just the first screenful", async () => {
    backend.library = Array.from({ length: 40 }, (_, index) => ({
      ...alpha,
      id: `xbox:${index}`,
      title: `Game ${index}`,
      source: "xbox",
      coverUrl: `cache:game-${index}.jpg`,
      heroUrl: "",
      landscapeUrl: "",
    }));
    mount();
    await settle();
    await settle();

    // A card past the old 16-item cap kept its placeholder forever, because
    // nothing re-runs hydration for a card that is already on screen.
    const cards = root.querySelectorAll("#game-cards .game-card");
    expect(cards.length).toBeGreaterThan(16);
    const covers = Array.from(
      root.querySelectorAll<HTMLImageElement>("#game-cards .game-card img"),
    ).map((image) => image.getAttribute("src") ?? "");
    expect(covers.some((source) => source.includes("elden"))).toBe(false);
  });

  it("shows a game's wordmark in place of the hero title, and falls back to it", async () => {
    // The wordmark is decoded off-screen first. Pointing the visible <img> at
    // it directly brought the title back for the length of every load, so
    // walking the rail was a strobe of titles with the occasional logo.
    const probes: HTMLImageElement[] = [];
    const RealImage = window.Image;
    window.Image = function (this: unknown) {
      const probe = new RealImage();
      Object.defineProperty(probe, "naturalWidth", { value: 512, configurable: true });
      probes.push(probe);
      return probe;
    } as unknown as typeof window.Image;

    try {
      backend.library = [
        { ...alpha, id: "steam:1", title: "Alpha", logoUrl: "https://cdn.example/alpha-logo.png" },
      ];
      mount();
      await settle();

      const logo = root.querySelector<HTMLImageElement>("#hero-logo");
      const title = root.querySelector<HTMLElement>("#hero-title");
      if (!logo || !title) throw new Error("the hero must carry both a logo and a title");

      // Nothing on screen changes until the decode answers.
      expect(title.hidden).toBe(false);
      expect(logo.hidden).toBe(true);
      expect(logo.getAttribute("src")).toBeNull();

      const probe = probes.find((image) => image.src.includes("alpha-logo"));
      expect(probe, "the wordmark must be decoded off-screen").toBeDefined();
      probe?.onload?.(new Event("load"));
      // Measuring the mark (logo-fit.ts) answers on the next turn.
      await settle();

      expect(logo.getAttribute("src")).toBe("https://cdn.example/alpha-logo.png");
      expect(logo.hidden).toBe(false);
      expect(logo.alt).toBe("Alpha");
      expect(title.hidden).toBe(true);
    } finally {
      window.Image = RealImage;
    }
  });

  it("keeps the title when a wordmark never decodes", async () => {
    const probes: HTMLImageElement[] = [];
    const RealImage = window.Image;
    window.Image = function (this: unknown) {
      const probe = new RealImage();
      probes.push(probe);
      return probe;
    } as unknown as typeof window.Image;

    try {
      backend.library = [
        { ...alpha, id: "steam:3", title: "Gamma", logoUrl: "https://cdn.example/gone.png" },
      ];
      mount();
      await settle();

      probes.find((image) => image.src.includes("gone"))?.onerror?.(new Event("error"));

      expect(root.querySelector<HTMLImageElement>("#hero-logo")?.hidden).toBe(true);
      expect(root.querySelector<HTMLElement>("#hero-title")?.hidden).toBe(false);
    } finally {
      window.Image = RealImage;
    }
  });

  it("leaves the hero title alone for a game with no wordmark", async () => {
    backend.library = [{ ...alpha, id: "steam:2", title: "Beta", logoUrl: "" }];
    mount();
    await settle();

    expect(root.querySelector<HTMLImageElement>("#hero-logo")?.hidden).toBe(true);
    expect(root.querySelector<HTMLElement>("#hero-title")?.hidden).toBe(false);
  });

  it("keeps a card that stays on screen attached while the window slides", async () => {
    // The rail renders a 48-card window of a longer library, and moving that
    // window used to rebuild the rail, detaching every card — which cancels its
    // transitions, so the cover stopped growing from portrait to landscape
    // through the middle of the list and only started again at the ends, where
    // the window is pinned and stops moving.
    backend.library = Array.from({ length: 70 }, (_, index) => ({
      ...alpha,
      id: `xbox:${index}`,
      title: `Game ${index}`,
      source: "xbox",
      // Ordered oldest-last so the rail keeps the backend's order.
      lastPlayedAt: `${index + 1} days ago`,
    }));
    mount();
    await settle();
    await settle();

    const cardFor = (id: string): HTMLElement | null =>
      root.querySelector<HTMLElement>(`#game-cards .game-card[data-game-id="${id}"]`);
    const rail = root.querySelector<HTMLElement>("#game-cards");
    if (!rail) throw new Error("the rail must exist");

    // Land in the middle, then cross the margin the window keeps around its
    // edges, which is what moves it.
    cardFor("xbox:40")?.click();
    await settle();
    const survivor = cardFor("xbox:53");
    expect(survivor, "the card being selected next is already in the window").not.toBeNull();

    const detached: Node[] = [];
    const observer = new MutationObserver((records) => {
      for (const record of records) detached.push(...Array.from(record.removedNodes));
    });
    observer.observe(rail, { childList: true });

    cardFor("xbox:53")?.click();
    await settle();
    observer.takeRecords().forEach((record) => detached.push(...Array.from(record.removedNodes)));
    observer.disconnect();

    // The window did move, or this test would be proving nothing.
    expect(detached.length).toBeGreaterThan(0);
    expect(detached).not.toContain(survivor);
    expect(cardFor("xbox:53")).toBe(survivor);
  });

  it("shows each store's price-data health on its own row instead of a second card", async () => {
    backend.sources = [
      { provider: "gog", label: "GOG", connected: true, accountLabel: "player-one", style: "token", sharesSignInWith: [], launchable: true },
    ];
    backend.providers = [
      { provider: "gog", label: "GOG", health: "available", message: "Store prices are live.", refreshedAt: null },
      { provider: "humble", label: "Humble", health: "not-configured", message: "No feed configured.", refreshedAt: null },
    ];
    mount();
    await goto("#/settings/libraries");

    // The connectable store carries its health inline, as a quiet dot beside
    // the name rather than a pill that reads like an error about the store.
    const gogRow = root.querySelector<HTMLElement>("[data-source-row='gog']");
    const dot = gogRow?.querySelector(".source-account-row__dot");
    expect(dot?.classList.contains("source-account-row__dot--available")).toBe(true);
    expect(dot?.getAttribute("aria-label")).toBe("Store data: available");
    // …and is not repeated among the store-data-only stores below it.
    const soon = Array.from(
      root.querySelectorAll<HTMLElement>("#provider-soon-row [data-soon-provider]"),
    ).map((entry) => entry.dataset.soonProvider);
    expect(soon).toEqual(["humble"]);
    expect(root.querySelector("#source-accounts-panel #provider-soon-row")).not.toBeNull();
  });

  it("gathers the stores that are not ready yet into one line, and keeps live ones as cards", async () => {
    backend.providers = [
      { provider: "apple", label: "Apple App Store", health: "available", message: "", refreshedAt: null },
      { provider: "humble", label: "Humble Store", health: "not-configured", message: "", refreshedAt: null },
      { provider: "playstation", label: "PlayStation Store", health: "unavailable", message: "", refreshedAt: null },
    ];
    mount();
    await goto("#/settings/libraries");

    const cards = Array.from(
      root.querySelectorAll<HTMLElement>(".source-grid .provider-status-row strong"),
    ).map((entry) => entry.textContent);
    expect(cards).toEqual(["Apple App Store"]);
    const soonRow = root.querySelector<HTMLElement>("#provider-soon-row");
    expect(soonRow?.hidden).toBe(false);
    expect(
      Array.from(soonRow!.querySelectorAll<HTMLElement>("[data-soon-provider]")).map(
        (entry) => entry.textContent,
      ),
    ).toEqual(["Humble Store", "PlayStation Store"]);
    // One line, no card each, and no "Refresh all" above the grid.
    expect(soonRow?.querySelector(".provider-status-row")).toBeNull();
    expect(root.querySelector("[data-source-action='resync']")).toBeNull();
  });

  it("states the games each connected store brought in, and syncs that store alone", async () => {
    backend.library = [
      { ...alpha, id: "gog:1", source: "gog" },
      { ...alpha, id: "gog:2", source: "gog" },
      { ...alpha, id: "epic:1", source: "epic" },
    ];
    backend.sources = [
      { provider: "gog", label: "GOG", connected: true, accountLabel: "player-one", style: "token", sharesSignInWith: [], launchable: true },
    ];
    backend.sourceSync = { provider: "gog", label: "GOG", totalGames: 2, importedGames: 0, updatedGames: 0, skippedGames: 0 };
    mount();
    await settle();
    await goto("#/settings/libraries");

    const gog = root.querySelector<HTMLElement>("[data-source-row='gog']");
    const state = gog?.querySelector<HTMLElement>("[data-source-action='disconnect']");
    expect(state?.querySelector(".source-account-row__account-name")?.textContent).toBe("2 games");
    expect(state?.querySelector(".provider-health--available")).not.toBeNull();
    // The account is still named, a pointer away.
    expect(state?.title).toBe("player-one");
    // A store not signed in to offers to connect instead of a count.
    expect(
      root.querySelector("[data-source-row='epic'] [data-source-action='connect']")?.textContent,
    ).toBe("Connect");

    const before = tauri.invoke.mock.calls.length;
    gog?.querySelector<HTMLButtonElement>("[data-source-action='sync']")!.click();
    await settle();
    expect(
      tauri.invoke.mock.calls
        .slice(before)
        .filter(([command]) => command === "sync_source_library"),
    ).toEqual([["sync_source_library", { provider: "gog" }]]);
  });

  describe("the games folders card", () => {
    let folders: Record<string, unknown>[] = [];
    beforeEach(() => {
      folders = [];
      const base = tauri.invoke.getMockImplementation()!;
      tauri.invoke.mockImplementation(async (command, args) => {
        if (command === "list_game_folders") return folders;
        if (command === "choose_game_folder") return null;
        return base(command, args);
      });
      backend.library = [
        { ...alpha, id: "local:1", source: "local" },
        { ...alpha, id: "local:2", source: "local" },
      ];
    });
    const card = (): HTMLElement | null => root.querySelector("#game-folders-card [data-folder-card]");

    it("adds a folder when there is none", async () => {
      mount();
      await settle();
      await goto("#/settings/libraries");

      card()!.querySelector<HTMLButtonElement>("[data-game-folder-action='add']")!.click();
      await settle();
      expect(tauri.invoke.mock.calls.some(([command]) => command === "choose_game_folder")).toBe(true);
    });

    it("states what the folders brought in and opens their list under the grid", async () => {
      folders = [{ id: "f1", label: "Games", available: true }];
      mount();
      await settle();
      await goto("#/settings/libraries");

      const manage = card()!.querySelector<HTMLButtonElement>("[data-game-folder-action='manage']")!;
      expect(manage.textContent).toBe("2 games");
      const inline = root.querySelector<HTMLElement>("#game-folders-inline")!;
      expect(inline.hidden).toBe(true);

      manage.click();
      await settle();
      expect(inline.hidden).toBe(false);
      // The list is the same one as before: a row per folder, with its actions.
      expect(inline.querySelector("[data-game-folder-action='rescan'][data-folder-id='f1']")).not.toBeNull();
      expect(
        card()!.querySelector("[data-game-folder-action='manage']")?.getAttribute("aria-expanded"),
      ).toBe("true");
    });
  });

  it("names the Steam account by its persona, and falls back to its id", async () => {
    // The card states the games Steam brought in; the account it is signed in
    // as stays one pointer away, on the same button.
    const accountName = (): string | null =>
      root.querySelector<HTMLElement>(
        "[data-source-row='steam'] [data-steam-row-action='disconnect']",
      )?.title ?? null;

    backend.steamStatus = {
      connected: true,
      steamId: "76561198000000000",
      method: "web",
      personaName: "Robin",
    };
    mount();
    await goto("#/settings/libraries");
    expect(accountName()).toBe("Robin");

    // A profile Steam would not describe (private, missing, offline) leaves the
    // account identified by the id it is actually known by.
    backend.steamStatus = {
      connected: true,
      steamId: "76561198000000000",
      method: "web",
      personaName: "",
    };
    await goto("#/settings/general");
    await goto("#/settings/libraries");
    expect(accountName()).toBe("76561198000000000");
  });

  it("renders a native Steam QR code and keeps browser/API-key fallbacks reachable", async () => {
    backend.steamStatus = { connected: false, steamId: "", method: "", personaName: "" };
    const origImpl = tauri.invoke.getMockImplementation()!;
    tauri.invoke.mockImplementation(async (command, args) => {
      if (command === "begin_steam_qr_login") {
        return { challengeUrl: "https://s.team/q/1/9413575111121840937" };
      }
      return origImpl(command, args);
    });

    mount();
    await goto("#/settings/libraries");
    root.querySelector<HTMLButtonElement>("[data-steam-row-action='connect']")!.click();
    await settle();

    const qrBtn = root.querySelector<HTMLButtonElement>("[data-steam-account-action='connect-qr']");
    expect(qrBtn).not.toBeNull();
    qrBtn!.click();
    await settle();

    expect(root.querySelector(".steam-qr-frame svg")).not.toBeNull();
    expect(root.querySelector("[data-steam-account-action='connect']")).not.toBeNull();

    root.querySelector<HTMLButtonElement>("[data-steam-account-action='cancel-qr']")!.click();
    await settle();
    expect(tauri.invoke.mock.calls.some(([cmd]) => cmd === "cancel_steam_qr_login")).toBe(true);
  });

  it("shows fallback sign-in actions when a Steam sync fails on keychain access", async () => {
    backend.steamStatus = {
      connected: true,
      steamId: "76561198000000000",
      method: "qr",
      personaName: "Robin",
    };
    const origImpl = tauri.invoke.getMockImplementation()!;
    tauri.invoke.mockImplementation(async (command, args) => {
      if (command === "sync_steam_account_library") {
        throw new Error("Keychain access cancelled");
      }
      return origImpl(command, args);
    });

    mount();
    await goto("#/settings/libraries");
    root.querySelector<HTMLButtonElement>("[data-steam-row-action='sync']")!.click();
    await settle();

    const panel = root.querySelector<HTMLElement>("#steam-account-panel")!;
    expect(panel.hidden).toBe(false);
    expect(panel.textContent).toContain("Keychain access cancelled");
    expect(panel.querySelector("[data-steam-account-action='connect-qr']")).not.toBeNull();
    expect(panel.querySelector("[data-steam-account-action='connect']")).not.toBeNull();
    expect(panel.querySelector("[data-steam-account-action='api-key']")).not.toBeNull();
  });

  it("presents each store in its own colours in Settings and in white in the library", async () => {
    backend.library = [
      { ...alpha, id: "microsoft-store:1", title: "Minecraft", source: "microsoft-store" },
    ];
    mount();
    await goto("#/settings/libraries");

    const settingsMark = root.querySelector<HTMLElement>(
      "[data-source-row='microsoft-store'] .source-account-row__mark",
    );
    // The Microsoft Store's own mark (its bag), in its Settings colour.
    expect(settingsMark?.innerHTML).toContain('fill="#f4f3f7"');

    await goto("#/library");
    // The store's mark belongs to Settings, the rail and the game's own page.
    // The hero says what the game is and who made it, and nothing else.
    expect(root.querySelector("#hero-source-icon")).toBeNull();
    expect(root.querySelector("#hero-source-label")).toBeNull();
  });

  it("keeps the Play button in one place whatever the game above it is", async () => {
    backend.library = [{ ...alpha, id: "local:aaa", genre: "RPG" }];
    mount();
    await settle();

    // jsdom computes no layout, so the guarantee is asserted structurally: the
    // Play row must be the last thing in the hero, with everything that changes
    // height between two games — the wordmark, a one- or two-line title, the
    // meta line — sealed in the block above it. A row added between the two is
    // exactly what moved the button 64px on every selection.
    const hero = root.querySelector<HTMLElement>(".hero-content");
    const identity = hero?.querySelector<HTMLElement>(".hero-identity");
    const feedback = hero?.querySelector<HTMLElement>("#launch-feedback");
    const actions = hero?.querySelector<HTMLElement>(".hero-actions");
    expect(identity).not.toBeNull();
    expect(actions).not.toBeNull();
    for (const selector of ["#hero-logo", "#hero-title", ".hero-meta"]) {
      expect(identity?.querySelector(selector)).not.toBeNull();
    }
    // The actions row is LAST. Everything that changes height between two
    // games — and the launch status, which appears mid-session — sits above it,
    // where the identity block absorbs the difference.
    expect(Array.from(hero?.children ?? [])).toEqual([identity, feedback, actions]);
  });

  it("dims a game whose files moved, and turns Play into Locate", async () => {
    backend.library = [{ ...alpha, launchable: false, installState: "not-installed", missing: true }, beta];
    mount();
    await settle();

    const cards = Array.from(root.querySelectorAll<HTMLElement>("#game-cards .game-card"));
    expect(cards.map((card) => card.classList.contains("is-missing"))).toEqual([true, false]);
    expect(cards[0].getAttribute("aria-label")).toContain("Not installed");
    expect(root.querySelector<HTMLElement>("#hero-missing")?.hidden).toBe(false);
    const play = root.querySelector<HTMLButtonElement>("#play-button")!;
    expect(play.dataset.kind).toBe("locate");
    expect(play.textContent).toContain("Locate");
    expect(play.hasAttribute("aria-disabled")).toBe(false);

    // Pressing it asks where the game is now, and never tries to start it.
    tauri.invoke.mockClear();
    play.click();
    await settle();
    expect(tauri.invoke.mock.calls.filter(([command]) => command === "locate_game")).toEqual([
      ["locate_game", { gameId: alpha.id }],
    ]);
    expect(launchedGameIds()).toEqual([]);
  });

  it("shows the genre pill on the home hero without displaying the studio name", async () => {
    backend.library = [
      {
        ...alpha,
        id: "epic:Sugar",
        title: "Fall Guys",
        source: "epic",
        genre: "Party",
        developer: "E-Line Media",
      },
    ];
    mount();
    await settle();

    const line = Array.from(
      root.querySelectorAll<HTMLElement>(".hero-meta > span:not([hidden])"),
    ).map((entry) => entry.textContent);
    expect(line).toEqual(["Party"]);
    expect(root.querySelector("#hero-studio")).toBeNull();
    expect(root.querySelector(".hero-content")?.textContent).not.toContain("E-Line Media");
  });

  it("leaves the pill off a game whose store published no genre", async () => {
    backend.library = [
      // "Library" is what the backend returns when nothing published a genre,
      // which is every Epic and GOG entitlement. It is an absence, so the pill
      // goes rather than printing a word that says nothing about the game.
      { ...alpha, id: "epic:Sugar", source: "epic", genre: "Library", developer: "E-Line Media" },
    ];
    mount();
    await settle();

    expect(root.querySelector<HTMLElement>("#hero-genre")?.hidden).toBe(true);
    expect(root.querySelector("#hero-studio")).toBeNull();
  });

  it("says a game has no macOS build in the Play button, and nowhere else", async () => {
    backend.library = [
      {
        ...alpha,
        id: "epic:Sugar",
        title: "Fall Guys",
        source: "epic",
        launchable: false,
        hostPlatform: "macos",
        installState: "not-installed",
        macCompatibility: "not-native",
      },
    ];
    mount();
    await settle();

    // The chip row is gone: the button is the one control that answers this.
    expect(root.querySelector("#hero-status")).toBeNull();
    // Installing it would download a build this machine cannot run, so the
    // button states the reason and goes quiet instead of offering the download.
    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("Windows only");
    expect(play?.textContent).not.toContain("Install");
    expect(play?.hasAttribute("aria-disabled")).toBe(true);
    expect(play?.classList.contains("is-blocked")).toBe(true);
    expect(play?.getAttribute("aria-label")).toBe("Fall Guys has no macOS version");
  });

  // The platform matrix and the host's answer are about different things: one
  // is builds of this game for this OS, the other is ways to start it from
  // this machine. Streaming is the case where they disagree, and the second
  // one wins — "Windows only" printed over a working Play would be the wrong
  // fact about the right game.
  it("dresses the play button for what it will do", async () => {
    backend.library = [
      { ...alpha, id: "runner:emu", title: "Zelda", launchable: true, runner: "com.orivo.ryujinx" },
    ];
    mount();
    await settle();

    const play = root.querySelector<HTMLButtonElement>("#play-button")!;
    expect(play.dataset.kind).toBe("emulate");
    expect(play.querySelector(".play-button__label")?.textContent).toBe("Emulate it");
    expect(play.querySelector(".play-button__icon svg")).not.toBeNull();
  });

  it("plays a game with no build for this machine when something here can still start it", async () => {
    backend.library = [
      {
        id: "steam:2698940",
        title: "The Crew Motorfest",
        source: "steam",
        launchable: true,
        hostPlatform: "macos",
        supportedPlatforms: ["windows"],
        launchOptions: [
          { id: "launch-steam", label: "Steam", launchable: false, remote: false },
          { id: "launch-stream", label: "Moonlight", launchable: true, remote: true },
        ],
      },
    ];
    mount();
    await settle();

    const play = root.querySelector<HTMLButtonElement>("#play-button")!;
    // Streaming is the only way it starts here, and the button says so.
    expect(play.textContent).toContain("Stream it");
    expect(play.dataset.kind).toBe("stream");
    expect(play.textContent).not.toContain("Windows only");
    expect(play.hasAttribute("aria-disabled")).toBe(false);
    expect(play.classList.contains("is-blocked")).toBe(false);

    // And the way that cannot work here is not offered, so the one that can
    // starts without a question.
    tauri.invoke.mockClear();
    play.click();
    await settle();
    expect(root.querySelector<HTMLElement>("#play-launch-menu")!.hidden).toBe(true);
    expect(
      tauri.invoke.mock.calls
        .filter(([command]) => command === "launch_game")
        .map(([, args]) => args?.launchOption),
    ).toEqual(["launch-stream"]);
  });

  it("still says Windows only when nothing here can start it", async () => {
    backend.library = [
      {
        id: "steam:1",
        title: "Fall Guys",
        source: "steam",
        launchable: false,
        hostPlatform: "macos",
        supportedPlatforms: ["windows"],
      },
    ];
    mount();
    await settle();

    const play = root.querySelector<HTMLButtonElement>("#play-button")!;
    expect(play.textContent).toContain("Windows only");
    expect(play.hasAttribute("aria-disabled")).toBe(true);
  });

  it("names what a blocked game does run on instead of assuming Windows", async () => {
    backend.library = [
      {
        ...alpha,
        id: "gog:1",
        title: "Linux Thing",
        source: "gog",
        launchable: false,
        hostPlatform: "macos",
        supportedPlatforms: ["linux"],
        macCompatibility: "not-native",
      },
    ];
    mount();
    await settle();

    // "Windows only" would be a confident lie about a Linux-only GOG title.
    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("Linux only");
    expect(play?.hasAttribute("aria-disabled")).toBe(true);
  });

  it("leaves the Play button alone when the same game is browsed on Windows", async () => {
    backend.library = [
      {
        ...alpha,
        id: "epic:Sugar",
        title: "Fall Guys",
        source: "epic",
        launchable: false,
        hostPlatform: "windows",
        installState: "not-installed",
        macCompatibility: "not-native",
      },
    ];
    mount();
    await settle();

    // "No macOS build" is a fact about the game, not about this machine.
    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("Install");
    expect(play?.hasAttribute("aria-disabled")).toBe(false);
  });

  it("blocks a game on Windows when the store says it has no Windows build", async () => {
    backend.library = [
      {
        ...alpha,
        id: "steam:9",
        title: "Mac Thing",
        source: "steam",
        launchable: false,
        hostPlatform: "windows",
        supportedPlatforms: ["macos"],
        installState: "not-installed",
      },
    ];
    mount();
    await settle();

    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("macOS only");
    expect(play?.hasAttribute("aria-disabled")).toBe(true);
    expect(play?.getAttribute("aria-label")).toBe(
      "Mac Thing has no Windows version",
    );
  });

  it("keeps the button live on Windows when the matrix includes Windows", async () => {
    backend.library = [
      {
        ...alpha,
        id: "epic:Sugar",
        title: "Fall Guys",
        source: "epic",
        launchable: false,
        hostPlatform: "windows",
        supportedPlatforms: ["windows", "macos"],
        installState: "not-installed",
      },
    ];
    mount();
    await settle();

    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("Install");
    expect(play?.hasAttribute("aria-disabled")).toBe(false);
  });

  it("shows a running Epic download as a percentage instead of a dead button", async () => {
    backend.library = [
      {
        ...alpha,
        id: "epic:Sugar",
        title: "Fall Guys",
        source: "epic",
        launchable: false,
        hostPlatform: "macos",
        installState: "installing",
        installPercent: 37,
        macCompatibility: "native",
      },
    ];
    mount();
    await settle();

    // The button is the progress bar: it carries the number and fills to it.
    const play = root.querySelector<HTMLButtonElement>("#play-button");
    expect(play?.textContent).toContain("Downloading 37%");
    const fill = play?.querySelector<HTMLElement>(".play-button__fill");
    expect(fill?.hidden).toBe(false);
    expect(fill?.style.width).toBe("37%");
    // The label is its own element: writing it into the fill left every button
    // reading "Play" whatever state it was in.
    expect(fill?.textContent).toBe("");
  });

  it("applies a library refresh that lands after the user left the Library", async () => {
    mount();
    await settle();
    expect(libraryCardIds()).toEqual([alpha.id]);

    let releaseLibrary!: () => void;
    backend.gate = new Promise<void>((resolve) => {
      releaseLibrary = resolve;
    });
    root.querySelector<HTMLButtonElement>("[data-library-action='local']")!.click();
    await settle();

    // The import succeeded; the user moves on before the reload lands.
    backend.library = [alpha, beta];
    await goto("#/store");
    backend.gate = null;
    releaseLibrary();
    await settle();

    // A library refresh mutates state every page reads, so navigating away must
    // never discard it.
    await goto("#/library");
    expect(libraryCardIds()).toContain(beta.id);
  });

  /**
   * A library longer than the rail renders. The window used to be centred on
   * the selection, so every step slid it by one and gave all 48 cards the next
   * game along: the selected card stayed at the same card, at the same place,
   * and only the artwork moved. Walking a big library read as being stuck
   * against an edge.
   */
  it("holds the rendered window still while the selection walks a long library", async () => {
    backend.library = Array.from({ length: 130 }, (_, index) => ({
      id: `local:game-${String(index).padStart(3, "0")}`,
      title: `Game ${index}`,
      source: "local",
      launchable: true,
      lastPlayedAt: `${index} days ago`,
      playTimeSeconds: (130 - index) * 3_600,
    }));
    mount();
    await goto("#/library");

    // Dispatch the rail's real one-step navigation event (the same event the
    // arrow keys and a controller emit through spatial-nav).
    const step = async (): Promise<void> => {
      root.querySelector<HTMLElement>("#game-cards")?.dispatchEvent(
        new CustomEvent(NAV_STEP_EVENT, { detail: { delta: 1 }, cancelable: true }),
      );
      await settle();
    };
    const selected = (): string =>
      root.querySelector<HTMLElement>("#game-cards .game-card.is-selected")?.dataset.gameId ?? "";

    const rendered = libraryCardIds();
    expect(rendered.length).toBeLessThan(backend.library.length);

    // A dozen steps move the selection a dozen cards without touching the rail.
    const first = selected();
    for (let count = 0; count < 10; count += 1) await step();
    expect(selected()).not.toBe(first);
    expect(libraryCardIds()).toEqual(rendered);

    // Far enough in, the window does move — and when it does it brings a whole
    // new stretch of the library, rather than shuffling along by one a step.
    let moves = 0;
    let previous = libraryCardIds();
    for (let count = 0; count < 40; count += 1) {
      await step();
      const now = libraryCardIds();
      if (now[0] !== previous[0]) moves += 1;
      previous = now;
    }
    expect(moves).toBeGreaterThan(0);
    expect(moves).toBeLessThan(4);
  });

  it("slides the rendered window in both directions when scrolled by hand without clicking", async () => {
    backend.library = Array.from({ length: 130 }, (_, index) => ({
      id: `local:game-${String(index).padStart(3, "0")}`,
      title: `Game ${index}`,
      source: "local",
      launchable: true,
      lastPlayedAt: `${index} days ago`,
      playTimeSeconds: (130 - index) * 3_600,
      coverUrl: `cache:cover-${index}.jpg`,
    }));
    mount();
    await goto("#/library");

    const rail = root.querySelector<HTMLElement>("#game-cards");
    if (!rail) throw new Error("the rail must exist");

    const CARD_WIDTH = 148;
    const CARD_STEP = 158;
    const VIEWPORT_WIDTH = 1440;
    const offsetLeftDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetLeft");
    const offsetWidthDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
    Object.defineProperty(rail, "clientWidth", { value: VIEWPORT_WIDTH, configurable: true });
    Object.defineProperty(HTMLElement.prototype, "offsetLeft", {
      configurable: true,
      get(this: HTMLElement) {
        if (this.parentElement === rail && this.classList.contains("game-card")) {
          return Array.prototype.indexOf.call(rail.children, this) * CARD_STEP;
        }
        return offsetLeftDesc?.get?.call(this) ?? 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true,
      get(this: HTMLElement) {
        if (this.parentElement === rail && this.classList.contains("game-card")) {
          return CARD_WIDTH;
        }
        return offsetWidthDesc?.get?.call(this) ?? 0;
      },
    });

    const nextFrame = (): Promise<void> =>
      new Promise((resolve) => requestAnimationFrame(() => resolve()));

    const scrollTo = async (left: number): Promise<void> => {
      rail.scrollLeft = Math.max(0, left);
      rail.dispatchEvent(new Event("scroll"));
      await nextFrame();
      await settle();
    };

    try {
      // Starting at the first game, scrolling right by hand loads every game
      // up to the end of the library without ever changing the selection.
      expect(libraryCardIds()[0]).toBe("local:game-000");
      expect(libraryCardIds()).not.toContain("local:game-129");
      await scrollTo(0);

      for (let guard = 0; guard < 30 && !libraryCardIds().includes("local:game-129"); guard += 1) {
        const maxLeft = Math.max(0, libraryCardIds().length * CARD_STEP - VIEWPORT_WIDTH);
        await scrollTo(Math.min(maxLeft, rail.scrollLeft + 900));
      }
      expect(libraryCardIds()).toContain("local:game-129");
      // The hero stayed on the first game the whole time.
      expect(root.querySelector("#hero-title")?.textContent).toBe("Game 0");

      // Click the last game so the selection is now at the far right, then
      // scroll back left by hand all the way to the first game.
      root
        .querySelector<HTMLButtonElement>('#game-cards .game-card[data-game-id="local:game-129"]')
        ?.click();
      await settle();
      expect(root.querySelector("#hero-title")?.textContent).toBe("Game 129");
      expect(libraryCardIds()).not.toContain("local:game-000");

      const rightEnd = Math.max(0, libraryCardIds().length * CARD_STEP - VIEWPORT_WIDTH);
      await scrollTo(rightEnd);

      for (let guard = 0; guard < 30 && !libraryCardIds().includes("local:game-000"); guard += 1) {
        await scrollTo(Math.max(0, rail.scrollLeft - 900));
      }
      expect(libraryCardIds()).toContain("local:game-000");
      expect(root.querySelector("#hero-title")?.textContent).toBe("Game 129");

      // Newly revealed cards got their cache covers hydrated, and the repaint
      // that painted them did not yank the shelf back to Game 129.
      await settleAll();
      expect(libraryCardIds()).toContain("local:game-000");
      const firstCardImg = root.querySelector<HTMLImageElement>(
        '#game-cards .game-card[data-game-id="local:game-000"] .card-art--portrait',
      );
      expect(firstCardImg?.getAttribute("src")).toContain("cover-0.jpg");

      // Clicking a card in the scrolled stretch selects it without jumping away.
      root
        .querySelector<HTMLButtonElement>('#game-cards .game-card[data-game-id="local:game-003"]')
        ?.click();
      await settle();
      expect(root.querySelector("#hero-title")?.textContent).toBe("Game 3");
      expect(libraryCardIds()).toContain("local:game-000");
    } finally {
      if (offsetLeftDesc) Object.defineProperty(HTMLElement.prototype, "offsetLeft", offsetLeftDesc);
      if (offsetWidthDesc) Object.defineProperty(HTMLElement.prototype, "offsetWidth", offsetWidthDesc);
    }
  });

  it("does not slide the window backward while scrolling forward out of a wrap", async () => {
    backend.library = Array.from({ length: 130 }, (_, index) => ({
      id: `local:game-${String(index).padStart(3, "0")}`,
      title: `Game ${index}`,
      source: "local",
      launchable: true,
      lastPlayedAt: `${index} days ago`,
      playTimeSeconds: (130 - index) * 3_600,
    }));
    mount();
    await goto("#/library");

    const rail = root.querySelector<HTMLElement>("#game-cards");
    if (!rail) throw new Error("the rail must exist");

    const CARD_WIDTH = 148;
    const CARD_STEP = 158;
    const VIEWPORT_WIDTH = 1440;
    const offsetLeftDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetLeft");
    const offsetWidthDesc = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
    Object.defineProperty(rail, "clientWidth", { value: VIEWPORT_WIDTH, configurable: true });
    Object.defineProperty(HTMLElement.prototype, "offsetLeft", {
      configurable: true,
      get(this: HTMLElement) {
        if (this.parentElement === rail && this.classList.contains("game-card")) {
          return Array.prototype.indexOf.call(rail.children, this) * CARD_STEP;
        }
        return offsetLeftDesc?.get?.call(this) ?? 0;
      },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true,
      get(this: HTMLElement) {
        if (this.parentElement === rail && this.classList.contains("game-card")) {
          return CARD_WIDTH;
        }
        return offsetWidthDesc?.get?.call(this) ?? 0;
      },
    });

    const nextFrame = (): Promise<void> =>
      new Promise((resolve) => requestAnimationFrame(() => resolve()));

    try {
      // Step left once from game 0: wraps to game 129 and moves the window to
      // the end while scrollLeft starts at 0. Smooth-scrolling rightward toward
      // game 129 passes through the left margin, and must not pull the window
      // back left and detach game 129.
      rail.dispatchEvent(new CustomEvent(NAV_STEP_EVENT, { detail: { delta: -1 }, cancelable: true }));
      await settle();
      const wrapped = libraryCardIds();
      expect(wrapped).toContain("local:game-129");

      rail.scrollLeft = 240;
      rail.dispatchEvent(new Event("scroll"));
      await nextFrame();
      await settle();

      expect(libraryCardIds()).toEqual(wrapped);
    } finally {
      if (offsetLeftDesc) Object.defineProperty(HTMLElement.prototype, "offsetLeft", offsetLeftDesc);
      if (offsetWidthDesc) Object.defineProperty(HTMLElement.prototype, "offsetWidth", offsetWidthDesc);
    }
  });
});

/**
 * The Library when it holds nothing. The bundled showcase games used to stand
 * in for a real catalogue here, which made a fresh install look like a library
 * of ten titles nobody owns — and left the one screen whose whole job is to ask
 * for a connection with nothing to ask for.
 */
/**
 * The Winlator confirmation is the one screen in Orivo that turns a file on
 * shared storage into something one tap from running, so what it says about that
 * file is load-bearing. Android only, which is why it gets its own harness.
 */
describe("the Android source confirmations", () => {
  let root: HTMLElement;
  let userAgent: ReturnType<typeof vi.spyOn>;

  const reviewItems = (): string[] =>
    Array.from(root.querySelectorAll<HTMLElement>(".library-source-review__list li")).map(
      (item) => item.textContent ?? "",
    );

  beforeEach(async () => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    userAgent = vi
      .spyOn(navigator, "userAgent", "get")
      .mockReturnValue("Mozilla/5.0 (Linux; Android 17; sdk_gphone64_arm64) AppleWebKit/537.36");
    tauri.invoke.mockImplementation(async (command) => {
      switch (command) {
        case "get_library":
          return [];
        case "get_preferences":
          return {};
        case "get_steam_account_status":
          return { connected: false, steamId: "", method: "" };
        case "connect_console_rom_folder":
          return {
            connected: true,
            token: 3,
            emulator: "retroarch",
            emulatorLabel: "RetroArch",
            emulatorInstalled: true,
            emulatorInstaller: "com.android.vending",
            folderLabel: "Roms",
            message: "Connected Roms.",
            found: [
              {
                gameRef: "rom:aa",
                title: "Alter Ego",
                systemLabel: "NES",
                fileName: "Alter Ego.nes",
                folderPath: "",
                duplicateTitle: "none",
                alreadyImported: false,
              },
              {
                gameRef: "rom:bb",
                title: "Alter Ego",
                systemLabel: "NES",
                fileName: "Free Coins.nes",
                folderPath: "new",
                duplicateTitle: "folder",
                alreadyImported: false,
              },
            ],
          };
        case "connect_winlator_export_folder":
          return {
            connected: true,
            token: 9,
            folderLabel: "Frontend",
            message: "Connected Frontend.",
            found: [
              {
                gameRef: "shortcut:aa",
                title: "Celeste",
                fileName: "Celeste.desktop",
                folderPath: "",
                duplicateTitle: "none",
                alreadyImported: false,
              },
              {
                gameRef: "shortcut:bb",
                title: "Celeste",
                fileName: "Free Coins.desktop",
                folderPath: "new",
                duplicateTitle: "folder",
                alreadyImported: false,
              },
            ],
          };
        default:
          return undefined;
      }
    });
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
    await settle();
  });

  afterEach(() => {
    userAgent.mockRestore();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("names the file and the folder of each shortcut, and says which name is taken twice", async () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    root
      .querySelector<HTMLButtonElement>("[data-library-action='winlator-folder']")!
      .click();
    await settle();

    const items = reviewItems();
    expect(items).toHaveLength(2);
    // Two shortcuts called "Celeste": the title alone cannot be answered, so the
    // file, its folder and the collision are all on the row — and the rows that
    // have to be read come first.
    expect(items[0]).toContain("Frontend/new/Free Coins.desktop");
    expect(items[0]).toContain("Another file in this folder uses this name");
    expect(items[1]).toContain("Frontend/Celeste.desktop");
  });

  it("offers one row per emulator and asks about the folder that row connects", async () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    const rows = Array.from(
      root.querySelectorAll<HTMLButtonElement>("[data-library-action='console-folder']"),
    ).map((row) => row.dataset.consoleEmulator);
    expect(rows).toEqual(["retroarch", "ppsspp"]);

    root
      .querySelector<HTMLButtonElement>("[data-library-action='console-folder'][data-console-emulator='retroarch']")!
      .click();
    await settle();

    expect(tauri.invoke).toHaveBeenCalledWith("connect_console_rom_folder", {
      emulator: "retroarch",
    });
    const items = reviewItems();
    expect(items).toHaveLength(2);
    // The console, the file and the folder — the title alone is the file's own
    // claim about itself — with the colliding row first.
    expect(items[0]).toContain("NES · Roms/new/Free Coins.nes");
    expect(items[0]).toContain("Another file in this folder uses this name");
    expect(items[1]).toContain("NES · Roms/Alter Ego.nes");
  });

  it("hands the host back the token of the list it showed, and says who installed the emulator", async () => {
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    root
      .querySelector<HTMLButtonElement>("[data-library-action='console-folder'][data-console-emulator='retroarch']")!
      .click();
    await settle();

    expect(root.querySelector(".library-source-review__note")?.textContent).toBe(
      "RetroArch on this device came from Google Play.",
    );

    root.querySelector<HTMLButtonElement>("[data-library-action='console-import']")!.click();
    await settle();
    // Every reference the list showed, and only those: the button and the rows
    // are one set, whatever order each is in.
    expect(tauri.invoke).toHaveBeenCalledWith("import_console_roms", {
      token: 3,
      gameRefs: ["rom:aa", "rom:bb"],
    });
  });

  it("never writes a file name as markup", async () => {
    tauri.invoke.mockImplementation(async (command) => {
      if (command === "get_library") return [];
      if (command === "get_preferences") return {};
      if (command === "get_steam_account_status")
        return { connected: false, steamId: "", method: "" };
      if (command === "connect_winlator_export_folder")
        return {
          connected: true,
          token: 9,
          folderLabel: "Frontend",
          message: "Connected Frontend.",
          found: [
            {
              gameRef: "shortcut:aa",
              title: "<img src=x onerror=alert(1)>",
              fileName: "<script>alert(2)</script>.desktop",
              folderPath: "",
              duplicateTitle: "none",
              alreadyImported: false,
            },
          ],
        };
      return undefined;
    });
    root.querySelector<HTMLButtonElement>("#library-menu-button")!.click();
    root
      .querySelector<HTMLButtonElement>("[data-library-action='winlator-folder']")!
      .click();
    await settle();

    const list = root.querySelector<HTMLElement>(".library-source-review__list")!;
    expect(list.querySelector("script")).toBeNull();
    expect(list.querySelector("img")).toBeNull();
    expect(list.textContent).toContain("<script>alert(2)</script>.desktop");
  });
});

describe("the library welcome screen", () => {
  let root: HTMLElement;
  const backend = {
    library: [] as Record<string, unknown>[],
    sources: [] as Record<string, unknown>[],
  };

  const mount = (): void => {
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
  };

  const onboarding = (): HTMLElement => root.querySelector<HTMLElement>("#library-onboarding")!;
  const panel = (): HTMLElement => root.querySelector<HTMLElement>("#onboarding-panel")!;
  const rowLabels = (): string[] =>
    Array.from(panel().querySelectorAll<HTMLElement>(".onboarding__row strong")).map(
      (label) => label.textContent ?? "",
    );
  const press = (selector: string): void => {
    panel().querySelector<HTMLButtonElement>(selector)!.click();
  };
  const commandArgs = (command: string): unknown[] =>
    tauri.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    window.localStorage.clear();
    backend.library = [];
    backend.sources = [];
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    tauri.invoke.mockReset();
    tauri.invoke.mockImplementation(async (command) => {
      switch (command) {
        case "get_library":
          return backend.library;
        case "get_source_accounts":
          return backend.sources;
        case "get_steam_account_status":
          return { connected: false, steamId: "", method: "" };
        case "import_game":
          return { id: "local:imported" };
        case "get_preferences":
          return {};
        default:
          return undefined;
      }
    });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("shows the welcome screen rather than the bundled showcase games", async () => {
    mount();
    await settle();

    expect(onboarding().hidden).toBe(false);
    expect(root.querySelector(".app-page--library")?.classList.contains("is-empty")).toBe(true);
    expect(root.querySelectorAll("#game-cards .game-card")).toHaveLength(0);
    // Not in the rail, and not in the hero either: the shell used to ship a
    // fixture's title as the heading's placeholder text.
    expect(root.querySelector(".app-page--library")?.textContent).not.toContain("Elden Ring");
    expect(root.querySelector("#hero-title")?.textContent).toBe("");
    expect(panel().textContent).toContain("Your library is empty");
  });

  it("plays its arrival once, and never again on a status repaint", async () => {
    mount();
    await settle();

    expect(onboarding().classList.contains("is-entering")).toBe(true);
    // A view that has not changed must not slide: a sign-in window reporting
    // back repaints the same panel several times in a row.
    expect(panel().querySelector(".onboarding__view--forward")).toBeNull();
    expect(panel().querySelector(".onboarding__view--back")).toBeNull();
  });

  it("walks from the choice to a store's sign-in page and back again", async () => {
    mount();
    await settle();

    press("[data-onboarding-action='sources']");
    expect(rowLabels()).toEqual([
      "Steam",
      "Epic Games",
      "GOG",
      "Ubisoft Connect",
      "Xbox",
      "Microsoft Store",
      "Instant Gaming",
    ]);
    expect(panel().querySelector(".onboarding__view--forward")).not.toBeNull();

    // The account statuses land in the same tick the row was pressed. That
    // repaint must not replace the DOM the slide has just started on.
    await settle();
    expect(panel().querySelector(".onboarding__view--forward")).not.toBeNull();
    expect(rowLabels()).toHaveLength(7);

    press("[data-onboarding-action='choose-source'][data-onboarding-provider='epic']");
    expect(panel().textContent).toContain("Connect Epic Games");
    // Every connect page says how the sign-in will feel before it starts one.
    expect(panel().querySelector(".onboarding__facts")?.textContent).toMatch(/keychain/i);

    press("[data-onboarding-action='back']");
    expect(panel().querySelector(".onboarding__view--back")).not.toBeNull();
    expect(rowLabels()).toHaveLength(7);
  });

  it("says up front which stores it cannot launch", async () => {
    mount();
    await settle();

    press("[data-onboarding-action='sources']");
    await settle();
    press("[data-onboarding-action='choose-source'][data-onboarding-provider='xbox']");
    expect(panel().textContent).toContain("cannot launch them yet");
  });

  it("connects the store it was pointed at, and leaves as soon as a game lands", async () => {
    mount();
    await settle();

    press("[data-onboarding-action='sources']");
    await settle();
    press("[data-onboarding-action='choose-source'][data-onboarding-provider='gog']");

    backend.library = [{ id: "gog:one", title: "One", source: "gog", launchable: true }];
    press("[data-onboarding-action='connect']");
    await settle();

    expect(commandArgs("connect_source_account")).toEqual([{ provider: "gog" }]);
    expect(onboarding().hidden).toBe(true);
    expect(root.querySelector(".app-page--library")?.classList.contains("is-empty")).toBe(false);
    expect(
      Array.from(root.querySelectorAll<HTMLElement>("#game-cards .game-card")).map(
        (card) => card.dataset.gameId,
      ),
    ).toEqual(["gog:one"]);
  });

  it("imports a local game without leaving the welcome screen", async () => {
    mount();
    await settle();

    press("[data-onboarding-action='local']");
    await settle();
    expect(commandArgs("import_game")).toHaveLength(1);
  });

  it("gives Escape back to the panel instead of to the rail", async () => {
    mount();
    await settle();

    press("[data-onboarding-action='sources']");
    await settle();
    expect(rowLabels()).toHaveLength(7);

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(panel().textContent).toContain("Your library is empty");
  });

});

/**
 * The bell. Everything it carries is optional advice about an optional key, so
 * the rules that matter are the quiet ones: no dot without something unread,
 * and no notice ever shown twice.
 */
describe("application shell notifications", () => {
  let root: HTMLElement;

  const mount = (): void => {
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
  };

  const bell = (): HTMLButtonElement =>
    root.querySelector<HTMLButtonElement>("#notifications-button")!;
  const dot = (): HTMLElement => root.querySelector<HTMLElement>("#notifications-dot")!;
  const panel = (): HTMLElement => root.querySelector<HTMLElement>("#notifications-panel")!;

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    window.localStorage.clear();
    tauri.invoke.mockReset();
    tauri.invoke.mockResolvedValue(undefined);
  });

  const bellControl = (): HTMLElement => root.querySelector<HTMLElement>(".notifications-control")!;

  // With nothing in it there is no bell at all: an empty bell is one more
  // thing on the scene saying nothing.
  it("shows no bell with nothing to say", async () => {
    mount();
    await settle();

    expect(bellControl().hidden).toBe(true);
    expect(dot().hidden).toBe(true);
    expect(panel().hidden).toBe(true);
  });

  it("carries a delivered notice, clears its dot when read, and forgets it when dismissed", async () => {
    window.localStorage.setItem(
      "orivo.notifications.v1",
      JSON.stringify({ delivered: ["artwork-keys"], read: [], dismissed: [] }),
    );
    mount();
    await settle();

    expect(bellControl().hidden).toBe(false);
    expect(dot().hidden).toBe(false);
    expect(bell().getAttribute("aria-label")).toBe("Notifications, 1 unread");

    bell().click();
    // Opening is what counts as reading — but the card keeps its highlight
    // until the panel closes, or the new notice loses it on arrival.
    expect(dot().hidden).toBe(true);
    expect(panel().querySelector(".notification-card")?.classList.contains("is-unread")).toBe(
      true,
    );
    expect(panel().textContent).toContain("Sharper artwork");

    const dismiss = panel().querySelector<HTMLButtonElement>("[data-notification-action='dismiss']")!;
    dismiss.focus();
    dismiss.click();
    expect(panel().querySelector(".notification-card")).toBeNull();
    // The last notice takes the panel and the bell with it, and focus lands
    // on the mark rather than on a control that just left the page.
    expect(bellControl().hidden).toBe(true);
    expect(panel().hidden).toBe(true);
    expect(bell().getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(root.querySelector("#library-menu-button"));

    // Dismissal is final, and it survives a restart.
    document.body.replaceChildren();
    mount();
    await settle();
    expect(root.querySelector(".notification-card")).toBeNull();
    expect(dot().hidden).toBe(true);
    expect(bellControl().hidden).toBe(true);
  });

  it("takes the artwork notice straight to the keys it is about", async () => {
    window.localStorage.setItem(
      "orivo.notifications.v1",
      JSON.stringify({ delivered: ["artwork-keys"], read: [], dismissed: [] }),
    );
    mount();
    await settle();

    bell().click();
    panel().querySelector<HTMLButtonElement>("[data-notification-action='open']")!.click();
    await settle();

    expect(window.location.hash).toBe("#/settings/plugins");
    // The keys live one level inside the plugin browser, which no route names.
    expect(root.querySelector<HTMLElement>("#wallpaper-plugin-panel")!.hidden).toBe(false);
    expect(panel().hidden).toBe(true);
  });

  it("retires the price notice once the provider list has been seen", async () => {
    mount();
    await settle();
    await goto("#/settings/libraries");

    const stored = JSON.parse(window.localStorage.getItem("orivo.notifications.v1") ?? "{}");
    expect(stored.visitedLibrarySources).toBe(true);
  });
});

describe("the application shell on iOS", () => {
  let root: HTMLElement;
  const backend = {
    features: { downloadablePlugins: false, localRunners: false, storeChoices: true } as
      | Record<string, boolean>
      | undefined,
    choices: [] as Record<string, unknown>[],
    library: [] as Record<string, unknown>[],
    playport: false,
    epicPcStatus: { state: "ready", ready: true } as { state: string; ready: boolean },
  };
  const stardew = { id: "steam:413150", title: "Stardew Valley", source: "steam", launchable: false };
  const bioshock = {
    id: "gog:2022341186",
    title: "BioShock",
    source: "gog",
    launchable: false,
    supportedPlatforms: ["windows"],
  };
  const superMeatBoy = {
    id: "epic:SuperMeatBoy",
    title: "Super Meat Boy",
    source: "epic",
    launchable: false,
    supportedPlatforms: ["windows"],
    installState: "not-installed",
  };
  const appStore = { id: "app-store", label: "iPhone & iPad version", detail: "App Store · ConcernedApe LLC" };
  const steamPage = { id: "steam-page", label: "View on Steam", detail: "Its page on the Steam store" };
  const playport = { id: "playport", label: "PC version", detail: "Playport · Runs" };

  const mount = (): void => {
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
  };
  const commandArgs = (command: string): unknown[] =>
    tauri.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
  const menu = (): HTMLElement => root.querySelector<HTMLElement>("#play-launch-menu")!;

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    backend.features = { downloadablePlugins: false, localRunners: false, storeChoices: true };
    backend.choices = [appStore, steamPage];
    backend.library = [stardew];
    backend.playport = false;
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    tauri.invoke.mockReset();
    tauri.invoke.mockImplementation(async (command) => {
      switch (command) {
        case "get_platform_features":
          return backend.features;
        case "get_library":
          return backend.library;
        case "get_store_choices":
          return backend.choices;
        case "is_playport_installed":
          return backend.playport;
        case "get_epic_pc_runner_status":
          return backend.epicPcStatus;
        case "get_preferences":
          return {};
        case "get_steam_account_status":
          return { connected: true, steamId: "1", method: "api-key" };
        case "get_wine_runner_settings":
          return { runner: { state: "ready", available: true, version: "9.0", message: "" }, profiles: [] };
        case "get_gamestream_settings":
          return { host: "" };
        default:
          return undefined;
      }
    });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  it("keeps only the built-in wallpaper search in Plugins", async () => {
    mount();
    await settle();
    await goto("#/settings/plugins");
    await settle();

    const catalog = root.querySelector<HTMLElement>("#plugins-catalog-panel")!;
    // Nothing to download, so no catalogue, no updates and no file picker.
    expect(catalog.querySelector<HTMLElement>(".plugins-group--catalog")!.hidden).toBe(true);
    // Wine starts nothing on an iPhone, and neither does any other runner.
    expect(catalog.querySelector("[data-plugin-card='wine']")).toBeNull();
    expect(root.querySelector<HTMLElement>("#runners-panel")!.hidden).toBe(true);
    expect(root.querySelector<HTMLElement>("#gamestream-setup-panel")!.hidden).toBe(true);
    expect(catalog.querySelector("[data-plugin-card='wallpaper-searcher']")).not.toBeNull();
  });

  it("offers the iPhone version and the Steam page beside Install", async () => {
    mount();
    await settle();
    expect(root.querySelector("#play-button")?.textContent).toContain("Install");

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(menu().hidden).toBe(false);
    expect(
      [...menu().querySelectorAll<HTMLElement>(".play-launch-option__label")].map((label) => label.textContent),
    ).toEqual(["iPhone & iPad version", "View on Steam"]);
    // Steam has no handler on iOS: asking it to install is what used to fail.
    expect(commandArgs("install_steam_game")).toEqual([]);

    menu().querySelector<HTMLButtonElement>("[data-store-choice='app-store']")!.click();
    await settle();

    expect(menu().hidden).toBe(true);
    expect(commandArgs("open_store_choice")).toEqual([{ gameId: "steam:413150", choiceId: "app-store" }]);
  });

  it("opens the only choice there is without asking", async () => {
    backend.choices = [steamPage];
    mount();
    await settle();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(menu().hidden).toBe(true);
    expect(commandArgs("open_store_choice")).toEqual([{ gameId: "steam:413150", choiceId: "steam-page" }]);
  });

  it("still asks Steam to install where the host answers for a computer", async () => {
    backend.features = undefined;
    mount();
    await settle();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(commandArgs("install_steam_game")).toEqual([{ gameId: "steam:413150" }]);
    expect(commandArgs("get_store_choices")).toEqual([]);
  });

  const playButton = (): HTMLButtonElement => root.querySelector<HTMLButtonElement>("#play-button")!;
  /** Orivo coming back to the front, the moment an app can have come or gone. */
  const returnToForeground = async (): Promise<void> => {
    document.dispatchEvent(new Event("visibilitychange"));
    await settle();
  };

  it("sends a GOG game to Playport, and only while Playport is installed", async () => {
    backend.library = [bioshock];
    backend.choices = [playport];
    mount();
    await settle();

    // Nothing on an iPhone takes a GOG game without Playport.
    expect(playButton().textContent).toContain("Unavailable");
    expect(playButton().getAttribute("aria-disabled")).toBe("true");

    // Playport installed while Orivo was in the background.
    backend.playport = true;
    await returnToForeground();
    expect(playButton().textContent).toContain("Install");
    expect(playButton().hasAttribute("aria-disabled")).toBe(false);

    playButton().click();
    await settle();
    // Its only answer opens straight away.
    expect(menu().hidden).toBe(true);
    expect(commandArgs("open_store_choice")).toEqual([{ gameId: "gog:2022341186", choiceId: "playport" }]);

    // And deleted again.
    backend.playport = false;
    await returnToForeground();
    expect(playButton().getAttribute("aria-disabled")).toBe("true");
  });

  it("never asks an iPhone for an Epic launcher it cannot have", async () => {
    backend.library = [superMeatBoy];
    mount();
    await settle();

    // Install used to ask the Epic Games Launcher, which no iPhone has.
    expect(playButton().textContent).toContain("Unavailable");
    playButton().click();
    await settle();
    expect(commandArgs("install_epic_game")).toEqual([]);

    backend.playport = true;
    backend.choices = [playport];
    await returnToForeground();
    playButton().click();
    await settle();
    expect(commandArgs("install_epic_game")).toEqual([]);
    expect(commandArgs("open_store_choice")).toEqual([{ gameId: "epic:SuperMeatBoy", choiceId: "playport" }]);
  });

  it("sends an Epic game to its own iPhone app, and says so when there is none", async () => {
    backend.features = { ...backend.features, appStoreVersions: true };
    const fortnite = { ...superMeatBoy, id: "epic:Fortnite", title: "Fortnite" };
    backend.library = [fortnite];
    backend.choices = [{ id: "app-store", label: "iPhone & iPad version", detail: "App Store · Epic Games Sweden AB" }];
    mount();
    await settle();

    // No Playport needed: the App Store may sell the game itself.
    expect(playButton().textContent).toContain("Install");
    expect(playButton().hasAttribute("aria-disabled")).toBe(false);
    playButton().click();
    await settle();
    expect(commandArgs("install_epic_game")).toEqual([]);
    expect(commandArgs("open_store_choice")).toEqual([{ gameId: "epic:Fortnite", choiceId: "app-store" }]);

    // A PC-only game: one plain sentence, never a launcher to install.
    backend.choices = [];
    playButton().click();
    await settle();
    expect(commandArgs("install_epic_game")).toEqual([]);
    expect(root.querySelector<HTMLElement>("#toast")!.textContent).toContain(
      "This game has no version for this device.",
    );
  });

  it("asks nothing about Playport on a computer", async () => {
    backend.features = undefined;
    backend.library = [superMeatBoy];
    mount();
    await settle();
    await returnToForeground();

    expect(commandArgs("is_playport_installed")).toEqual([]);
    // A computer's Epic launcher is still the one asked to install.
    expect(playButton().textContent).toContain("Install");
    playButton().click();
    await settle();
    expect(commandArgs("install_epic_game")).toEqual([{ gameId: "epic:SuperMeatBoy" }]);
  });

  it("opens the PC version Install menu for a Windows-only Epic game on macOS", async () => {
    backend.features = {
      downloadablePlugins: true,
      localRunners: true,
      storeChoices: false,
      appStoreVersions: false,
      stepsAside: true,
      selfUpdates: true,
      showsDataFolder: true,
      epicSelfDownload: true,
    };
    backend.epicPcStatus = { state: "ready", ready: true };
    backend.library = [
      {
        id: "epic:DeathStranding",
        title: "Death Stranding",
        source: "epic",
        launchable: false,
        hostPlatform: "macos",
        supportedPlatforms: ["windows"],
        macCompatibility: "not-native",
        installState: "not-installed",
      },
    ];
    mount();
    await settle();

    // Unblocked on direct macOS builds: offers Install instead of "Windows only".
    expect(playButton().textContent).toContain("Install");
    expect(playButton().hasAttribute("aria-disabled")).toBe(false);

    playButton().click();
    await settle();

    expect(menu().hidden).toBe(false);
    const row = menu().querySelector<HTMLButtonElement>("[data-epic-pc-option='default']")!;
    expect(row.disabled).toBe(false);
    expect(row.querySelector(".play-launch-option__label")?.textContent).toBe("PC version");
    expect(row.querySelector(".ws-pill")?.textContent).toBe("Ready");

    row.click();
    await settle();
    expect(commandArgs("install_epic_pc_game")).toEqual([
      { gameId: "epic:DeathStranding", chooseFolder: false },
    ]);

    // When Whisky is absent, the row stays visible with a "Whisky missing" pill and is disabled.
    backend.epicPcStatus = { state: "whisky-missing", ready: false };
    playButton().click();
    await settle();
    const missingRow = menu().querySelector<HTMLButtonElement>("[data-epic-pc-option='default']")!;
    expect(missingRow.disabled).toBe(true);
    expect(missingRow.querySelector(".ws-pill")?.textContent).toBe("Whisky missing");
  });
});

/**
 * Starting a game: the splash over the shell, and Orivo getting out of the
 * game's way. The timing rules live in launch-splash.test.ts; these cover the
 * wiring — what the shell hands the splash, what it asks the host, and what a
 * key does while a game starts. Being covered is the signal used here because
 * it needs no clock: nobody can see the splash any more, so Orivo steps aside
 * on the spot.
 */
describe("starting a game from the shell", () => {
  let root: HTMLElement;
  const alpha = { id: "local:alpha", title: "Alpha", source: "local", launchable: true };
  const backend = {
    launch: (): Promise<unknown> => Promise.resolve({ status: "Launching Alpha", handoff: "process" }),
    preferences: {} as Record<string, unknown>,
    features: undefined as Record<string, boolean> | undefined,
  };

  const mount = (options: Parameters<typeof mountApp>[1] = {}): void => {
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store"), ...options });
  };
  const calls = (command: string): unknown[] =>
    tauri.invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args);
  const splash = (): HTMLElement => root.querySelector<HTMLElement>("#launch-splash")!;
  const press = (key: string): void => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  };
  /** Something now fills the screen in front of Orivo. */
  const coverOrivo = (): void => {
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    document.dispatchEvent(new Event("visibilitychange"));
  };

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    backend.launch = () => Promise.resolve({ status: "Launching Alpha", handoff: "process" });
    backend.preferences = {};
    backend.features = undefined;
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    tauri.listeners.clear();
    tauri.invoke.mockReset();
    tauri.invoke.mockImplementation(async (command, args) => {
      switch (command) {
        case "get_library":
          return [alpha];
        case "get_preferences":
          return backend.preferences;
        case "update_preferences":
          // The host answers with the preferences as saved.
          backend.preferences = {
            ...backend.preferences,
            ...(args as { update: Record<string, unknown> }).update,
          };
          return backend.preferences;
        case "get_platform_features":
          return backend.features;
        case "launch_game":
          return backend.launch();
        case "get_steam_account_status":
          return { connected: false, steamId: "", method: "", personaName: "" };
        case "get_wine_runner_settings":
          return { runner: { state: "ready", available: true, version: "9.0", message: "" }, profiles: [] };
        case "get_gamestream_settings":
          return { host: "" };
        default:
          return undefined;
      }
    });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    delete (document as unknown as Record<string, unknown>).visibilityState;
  });

  it("covers the whole shell with the game while it starts", async () => {
    mount();
    await settle();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(calls("launch_game")).toEqual([{ gameId: alpha.id, launchOption: null }]);
    expect(splash().hidden).toBe(false);
    expect(splash().textContent).toContain("Alpha");
    // The topbar too: nothing behind the splash can be reached while it stands.
    expect(root.querySelector<HTMLElement>(".topbar")!.inert).toBe(true);
    expect(root.querySelector<HTMLElement>(".selector")!.inert).toBe(true);
  });

  it("gets out of the game's way once the game is on screen", async () => {
    mount();
    await settle();
    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    coverOrivo();
    await settle();

    expect(calls("step_aside_for_game")).toHaveLength(1);
  });

  it("stays behind the game when the player asked it to", async () => {
    backend.preferences = { onGameStart: "stay" };
    mount();
    await settle();
    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    coverOrivo();
    await settle();

    expect(calls("step_aside_for_game")).toEqual([]);
    expect(splash().hidden).toBe(true);
  });

  it("never steps aside where the system switches to the game by itself", async () => {
    backend.features = { stepsAside: false };
    mount();
    await settle();
    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    coverOrivo();
    await settle();

    expect(calls("step_aside_for_game")).toEqual([]);
  });

  it("gets out of the way of a launch that failed, and says why", async () => {
    backend.launch = () => Promise.reject("Install the Epic Games app on this machine to start this game.");
    mount();
    await settle();

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    expect(splash().classList.contains("is-open")).toBe(false);
    expect(root.querySelector<HTMLElement>(".selector")!.inert).toBe(false);
    expect(root.querySelector<HTMLElement>("#toast")!.textContent).toContain("Install the Epic Games app");
  });

  it("starts one game at a time, and Escape takes the player back", async () => {
    let accept!: (value: unknown) => void;
    backend.launch = () => new Promise((resolve) => (accept = resolve));
    mount();
    await settle();
    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    // Enter would start the selected game; with one already starting it does nothing.
    press("Enter");
    await settle();
    expect(calls("launch_game")).toHaveLength(1);

    press("Escape");
    expect(splash().classList.contains("is-open")).toBe(false);
    expect(root.querySelector<HTMLElement>(".topbar")!.inert).toBe(false);

    // The launch carries on, and its answer arriving later reopens nothing.
    accept({ status: "Launching Alpha", handoff: "process" });
    coverOrivo();
    await settle();
    expect(calls("step_aside_for_game")).toEqual([]);
  });

  it("tracks running state from game-session events and clears on exit", async () => {
    mount();
    await settle();

    const emitSession = (payload: { gameId: string; state: string; seconds?: number }): void => {
      for (const handler of tauri.listeners.get("game-session") ?? []) {
        handler({ payload });
      }
    };
    const feedback = (): HTMLElement => root.querySelector<HTMLElement>("#launch-feedback")!;

    root.querySelector<HTMLButtonElement>("#play-button")!.click();
    await settle();

    emitSession({ gameId: alpha.id, state: "running" });
    expect(feedback().hidden).toBe(false);
    expect(feedback().textContent).toContain("Alpha is running");

    const libraryCallsBeforeEnd = calls("get_library").length;
    emitSession({ gameId: alpha.id, state: "ended", seconds: 42 });
    await settle();

    expect(feedback().hidden).toBe(true);
    expect(splash().classList.contains("is-open")).toBe(false);
    expect(calls("get_library").length).toBeGreaterThan(libraryCallsBeforeEnd);
    // An ended game never hides Orivo even if visibility changes afterwards.
    coverOrivo();
    await settle();
    expect(calls("step_aside_for_game")).toEqual([]);
  });

  it("lets the startup animation go once the library has answered", async () => {
    const release = vi.fn();
    mount({ bootSplash: { release } });
    expect(release).not.toHaveBeenCalled();

    await settle();

    expect(release).toHaveBeenCalledTimes(1);
    expect(release.mock.calls[0]?.[0]).toBeInstanceOf(Promise);
  });

  it("asks in Settings what Orivo does when a game starts", async () => {
    mount();
    await settle();
    await goto("#/settings/general");

    const row = root.querySelector<HTMLElement>("#preference-game-start-row")!;
    const option = (value: string): HTMLButtonElement =>
      row.querySelector<HTMLButtonElement>(`[data-segment-value='${value}']`)!;
    expect(row.hidden).toBe(false);
    expect(option("step-aside").getAttribute("aria-pressed")).toBe("true");

    // The lit choice is no change, and saves nothing.
    option("step-aside").click();
    await settle();
    expect(calls("update_preferences")).toEqual([]);

    option("stay").click();
    await settle();

    expect(calls("update_preferences")).toEqual([{ update: { onGameStart: "stay" } }]);
    expect(option("stay").getAttribute("aria-pressed")).toBe("true");
    expect(option("step-aside").getAttribute("aria-pressed")).toBe("false");
  });

  it("keeps the motion last applied until the host answers, not the default", async () => {
    window.localStorage.setItem("orivo.motion", "reduced");
    const answer = tauri.invoke.getMockImplementation()!;
    let hostAnswers: () => void = () => {};
    const held = new Promise<void>((resolve) => (hostAnswers = resolve));
    tauri.invoke.mockImplementation(async (command, args) => {
      if (command === "get_preferences") await held;
      return answer(command, args);
    });
    try {
      mount();
      await settle();
      expect(document.documentElement.dataset.motion).toBe("reduced");

      // The host's answer still wins once it lands: nothing stored is "full".
      hostAnswers();
      await settle();
      expect(document.documentElement.dataset.motion).toBe("full");
    } finally {
      window.localStorage.removeItem("orivo.motion");
    }
  });

  it("keeps the animations choice in General, and opens the old Appearance address there", async () => {
    mount();
    await settle();
    await goto("#/settings/appearance");

    expect(window.location.hash).toBe("#/settings/general");
    const general = root.querySelector<HTMLElement>("[data-settings-panel='general']")!;
    expect(general.hidden).toBe(false);
    expect(root.querySelector("[data-settings-panel='appearance']")).toBeNull();
    expect(root.querySelector("[data-settings-section='appearance']")).toBeNull();

    const motion = general.querySelector<HTMLElement>("[data-segmented='motion']")!;
    motion.querySelector<HTMLButtonElement>("[data-segment-value='reduced']")!.click();
    await settle();

    expect(calls("update_preferences")).toEqual([{ update: { motion: "reduced" } }]);
    expect(document.documentElement.dataset.motion).toBe("reduced");
  });

  it("does not ask where there is nothing to choose", async () => {
    backend.features = { stepsAside: false };
    mount();
    await settle();
    await goto("#/settings/general");

    expect(root.querySelector<HTMLElement>("#preference-game-start-row")!.hidden).toBe(true);
  });
});

/**
 * Source and Platform read as the brands' own logos. The word stays in the
 * button, where assistive technology and speech control still find it.
 */
describe("the browse bar: sources and sort", () => {
  let root: HTMLElement;
  const streamed = (id: string, playTimeSeconds: number) => ({
    id,
    title: id,
    source: "local",
    runner: "com.orivo.gamestream",
    launchable: true,
    lastPlayedAt: "",
    playTimeSeconds,
  });
  const library = [
    streamed("a", 3_600),
    streamed("b", 0),
    { id: "c", title: "c", source: "local", launchable: true, lastPlayedAt: "2026-11-20T10:00:00Z", playTimeSeconds: 600 },
    { id: "steam:7", title: "d", source: "steam", launchable: true, lastPlayedAt: "2026-11-22T10:00:00Z", playTimeSeconds: 7_200 },
  ];

  beforeEach(() => {
    window.location.hash = "";
    document.body.replaceChildren();
    window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    tauri.invoke.mockReset();
    tauri.invoke.mockImplementation(async (command) => {
      switch (command) {
        case "get_library":
          return library;
        case "get_preferences":
          return {};
        case "get_steam_account_status":
          return { connected: false, steamId: "", method: "", personaName: "" };
        case "get_wine_runner_settings":
          return { runner: { state: "ready", available: true, version: "9.0", message: "" }, profiles: [] };
        case "get_gamestream_settings":
          return { host: "" };
        default:
          return undefined;
      }
    });
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage("Store") });
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  const segments = () => Array.from(root.querySelectorAll<HTMLButtonElement>("#browse-segments .browse-bar__segment"));
  const railIds = () =>
    Array.from(root.querySelectorAll<HTMLElement>("#game-cards .game-card")).map((card) => card.dataset.gameId ?? "");
  const sortLabel = () => root.querySelector("#browse-mode-label")?.textContent;

  it("always leads with All Games, then each source the library holds, in a fixed order", async () => {
    await settle();
    expect(segments().map((segment) => segment.dataset.segmentId)).toEqual(["all", "steam", "local", "stream"]);
    expect(segments().map((segment) => segment.textContent)).toEqual(["All Games", "Steam", "Local", "Stream"]);
    expect(segments()[0].getAttribute("aria-pressed")).toBe("true");
  });

  it("gives every source the same two things: a vector mark, then its name", async () => {
    await settle();
    for (const segment of segments()) {
      const [mark, label] = Array.from(segment.children) as HTMLElement[];
      expect(mark.className).toBe("browse-bar__segment-mark");
      expect(mark.getAttribute("aria-hidden")).toBe("true");
      expect(mark.querySelector("svg.source-mark")).not.toBeNull();
      expect(label.className).toBe("browse-bar__segment-label");
    }
    expect(root.querySelector("#browse-segments img")).toBeNull();
  });

  it("files a source's games under it and names the rail after it", async () => {
    await settle();
    segments().find((segment) => segment.dataset.segmentId === "stream")!.click();
    await settle();
    expect(railIds().sort()).toEqual(["a", "b"]);
    expect(root.querySelector("#recently-played-title")?.textContent).toBe("Stream");
  });

  it("cycles the order of the rail, Recent, New, Most played, and leaves the row alone", async () => {
    await settle();
    const row = segments().map((segment) => segment.dataset.segmentId);
    const button = root.querySelector<HTMLButtonElement>("#browse-mode")!;

    expect(sortLabel()).toBe("Recent");
    expect(railIds().slice(0, 2)).toEqual(["steam:7", "c"]);

    button.click();
    await settle();
    expect(sortLabel()).toBe("New");
    expect(railIds()[0]).toBe("b");
    expect(button.getAttribute("aria-label")).toBe("Sorted by New, press to change");

    button.click();
    await settle();
    expect(sortLabel()).toBe("Most played");
    expect(railIds()[0]).toBe("steam:7");

    button.click();
    await settle();
    expect(sortLabel()).toBe("Recent");
    expect(segments().map((segment) => segment.dataset.segmentId)).toEqual(row);
  });
});
