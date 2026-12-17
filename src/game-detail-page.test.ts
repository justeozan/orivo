import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  GameSummary,
  StoreOffer,
  WallpaperCandidateView,
  WallpaperCategory,
} from "./contracts";
import { rememberOpenOrigin } from "./detail-origin";
import { createFallbackGameDetail } from "./game-detail-model";
import {
  createGameDetailPage,
  type GameDetailPageClient,
  type GameDetailPageOptions,
} from "./game-detail-page";
import { PageLifecycleHost } from "./page-lifecycle";
import {
  normaliseTitle,
  type QuikyClient,
  type QuikyProgress,
  type QuikyTitle,
} from "./quiky-install";

const flush = (): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, 0));
const GAME_ID = "steam:1245620";

function related(overrides: Partial<GameSummary> = {}): GameSummary {
  return {
    id: "steam:1",
    title: "Related Game",
    source: "store",
    shortDescription: "A related entry.",
    coverUrl: "/media/related.jpg",
    heroUrl: "/media/related-hero.jpg",
    landscapeUrl: "/media/related-landscape.jpg",
    genres: ["RPG"],
    tags: [],
    supportedPlatforms: ["windows"],
    owned: false,
    launchable: false,
    wishlisted: false,
    playTimeSeconds: 0,
    lastPlayedAt: null,
    recommendationReasons: [],
    offers: [],
    ...overrides,
  };
}

function clientWithDetail(
  detail: ReturnType<typeof createFallbackGameDetail>,
  overrides: Partial<GameDetailPageClient> = {},
): GameDetailPageClient {
  return {
    async getDetail() {
      return detail;
    },
    async setWishlist() {},
    async resetArtwork() {
      return {
        title: "Test",
        replaced: ["cover", "landscape", "background"] as const,
      };
    },
    async getStoreMedia() {
      return { screenshots: [], movies: [] };
    },
    async selectMedia() {
      return [];
    },
    async importMedia() {
      return [];
    },
    async exportMedia() {},
    async cancelMediaDownload() {},
    async searchWallpapers(category, query) {
      return {
        phase: "ready",
        category,
        query,
        message: "",
        candidates: [],
      };
    },
    async importWallpaper() {
      return [];
    },
    async openOffer() {},
    async openPluginPage() {},
    async installEpicGame() {},
    async uninstallEpicGame() {},
    async epicInstallStatus() {
      return {
        appName: "Sugar",
        state: "not-installed" as const,
        percent: 0,
        installedBytes: 0,
        totalBytes: 0,
        installPath: null,
      };
    },
    async searchArtwork() {},
    async removeGame() {},
    async setGameHidden() {},
    async setHomeImage() {},
    ...overrides,
  };
}

/** `count` results already scoped to one category, as the backend now returns. */
function candidatesFor(
  category: WallpaperCategory,
  count: number,
): WallpaperCandidateView[] {
  return Array.from({ length: count }, (_, index) => ({
    id: `${category}-${index}`,
    title: `${category} ${index}`,
    thumbnailUrl: `/media/${category}-${index}.jpg`,
    category,
  }));
}

let container: HTMLElement;
let host: PageLifecycleHost | null = null;

beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  host?.deactivate();
  host = null;
  container.remove();
});

async function mountWith(
  detail: ReturnType<typeof createFallbackGameDetail>,
  overrides: Partial<GameDetailPageClient> = {},
  pageOptions: Partial<GameDetailPageOptions> = {},
): Promise<PageLifecycleHost> {
  const page = createGameDetailPage({
    navigate: () => {},
    back: () => {},
    play: () => {},
    ...pageOptions,
    client: clientWithDetail(detail, overrides),
  });
  host = new PageLifecycleHost(container, page);
  await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
  await flush();
  return host;
}

/**
 * Opens the wallpaper dialog and waits for all three category requests, which
 * the page fires together rather than one after another.
 */
async function openWallpaperDialog(
  overrides: Partial<GameDetailPageClient> = {},
  pageOptions: Partial<GameDetailPageOptions> = {},
): Promise<void> {
  const detail = createFallbackGameDetail(GAME_ID);
  // No saved wallpapers, so each row shows exactly what its own search returned.
  detail.media = [];
  await mountWith(detail, overrides, pageOptions);
  // The dialog opens from the "…" menu now: open the menu, then the item.
  container
    .querySelector<HTMLElement>("[data-focus-key='more-actions']")
    ?.click();
  container
    .querySelector<HTMLElement>("[data-focus-key='menu-wallpaper']")
    ?.click();
  await flush();
}

const rowTiles = (category: WallpaperCategory): HTMLElement[] => [
  ...container.querySelectorAll<HTMLElement>(
    `.gd-wallrow[data-category='${category}'] .gd-wallgrid__tile`,
  ),
];

describe("game detail page social rendering", () => {
  it("renders the friends, activity and related row when the backend ships the data", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.friends = Array.from({ length: 6 }, (_, i) => ({
      id: `f${i}`,
      name: `Friend ${i}`,
      avatarUrl: `/media/avatar-${i}.jpg`,
      status: "In game",
    }));
    detail.activity = Array.from({ length: 3 }, (_, i) => ({
      id: `a${i}`,
      actorName: `Actor ${i}`,
      summary: "Reached a new level",
      detail: "42",
      avatarUrl: `/media/avatar-${i}.jpg`,
      occurredAt: new Date().toISOString(),
    }));
    detail.relatedGames = Array.from({ length: 4 }, (_, i) =>
      related({ id: `steam:${i}`, title: `Related ${i}` }),
    );

    await mountWith(detail, {
      async getStoreMedia() {
        return {
          screenshots: [{ thumbUrl: "/shot-t.jpg", fullUrl: "/shot.jpg" }],
          movies: [],
        };
      },
    });

    // Every panel shares one grid now, so the page fits a viewport without
    // hiding a section below a fold.
    const body = container.querySelector(".gd-body");
    expect(body).not.toBeNull();
    expect(body?.querySelector(".gd-friends")).not.toBeNull();
    expect(body?.querySelector(".gd-activity")).not.toBeNull();
    expect(body?.querySelector(".gd-related")).not.toBeNull();

    // Friends panel caps the stack at four avatars and reports the remainder as
    // an inline "+N" pill, matching the reference.
    expect(container.querySelectorAll(".gd-friends__item")).toHaveLength(4);
    expect(container.querySelector(".gd-friends__count")?.textContent).toBe(
      "+2",
    );

    // Activity caps at three entries.
    expect(container.querySelectorAll(".gd-activity__item")).toHaveLength(3);

    // Related cards render the covers, capped at eight.
    expect(container.querySelectorAll(".gd-related__cell")).toHaveLength(4);
    expect(container.querySelector(".gd-related__media")).not.toBeNull();

    // The media rail lives inside the hero (top-right), not as a page-level row.
    const gallery = container.querySelector(".gd-gallery");
    expect(gallery).not.toBeNull();
    expect(gallery?.closest(".gd-hero")).not.toBeNull();

    // Two rows only: the hero band, then the grid holding every panel.
    const roots = [...container.querySelectorAll<HTMLElement>(".gd-page > *")];
    const order = roots.map((node) => node.className);
    expect(order.indexOf("gd-hero")).toBeLessThan(order.indexOf("gd-body"));
    // Reading order inside the grid still runs About → facts → achievements →
    // friends → activity → related.
    const panels = [...(body?.children ?? [])].map((node) => node.className);
    expect(panels[0]).toContain("gd-infocard--facts");
    expect(container.querySelector(".gd-info .gd-about")).not.toBeNull();
    expect(panels.at(-1)).toContain("gd-related");
  });

  it("gives the stats row icons", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID));

    expect(container.querySelector(".gd-stats__item .gd-icon")).not.toBeNull();
  });

  it("renders the social row from the browser fallback data", async () => {
    // No `client` passed: in a non-Tauri environment the page falls back to the
    // editorial detail, which now ships the reference's social content.
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "store" });
    await flush();

    expect(container.querySelector(".gd-body")).not.toBeNull();
    expect(container.querySelector(".gd-friends")).not.toBeNull();
    expect(container.querySelector(".gd-activity")).not.toBeNull();
    expect(container.querySelector(".gd-related")).not.toBeNull();
    // Outside the desktop app there is no store to ask, so no rail either.
    expect(container.querySelector(".gd-gallery")).toBeNull();
    expect(container.querySelector(".gd-hero__title")?.textContent).toBe(
      "Elden Ring",
    );
  });

  it("puts Favourite and the more menu under the title", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID));

    // Play, Favourite and the "…" actions control share the row below the copy.
    // The library is what you already own, so nothing user-facing says
    // "wishlist" — only the stored flag still carries the old name.
    const favourite = container.querySelector<HTMLButtonElement>(
      "[data-focus-key='wishlist']",
    );
    expect(favourite).not.toBeNull();
    // Icon only: the name is carried by the accessible label, not by visible text.
    expect(favourite?.textContent).toBe("");
    expect(favourite?.getAttribute("aria-label")).toContain("favourites");
    expect(favourite?.getAttribute("aria-label")).not.toContain("Wishlist");
    expect(container.querySelector(".gd-hero__copy .gd-more")).not.toBeNull();
  });

  it("offers Uninstall only for an installed Epic game, and arms it first", async () => {
    const calls: string[] = [];
    const installed = createFallbackGameDetail(GAME_ID);
    installed.source = "epic";
    installed.installState = "installed";
    await mountWith(installed, {
      async uninstallEpicGame(gameId) {
        calls.push(gameId);
      },
    });
    container
      .querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.click();
    const uninstall = container.querySelector<HTMLButtonElement>(
      "[data-focus-key='menu-uninstall']",
    );
    expect(uninstall).not.toBeNull();
    // It deletes the game's files, so one click only arms it.
    uninstall!.click();
    expect(uninstall!.textContent).toContain("Delete the game files");
    expect(calls).toEqual([]);
    uninstall!.click();
    await flush();
    expect(calls).toEqual([GAME_ID]);

    // Nothing on disk, nothing to remove: the entry must not appear at all
    // rather than open the launcher on a game it never downloaded.
    host?.deactivate();
    host = null;
    const absent = createFallbackGameDetail(GAME_ID);
    absent.source = "epic";
    absent.installState = "not-installed";
    await mountWith(absent);
    container
      .querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.click();
    expect(container.querySelector("[data-focus-key='menu-uninstall']")).toBeNull();
  });

  it("shows no playtime when never played", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.source = "steam";
    detail.playTimeSeconds = 0;
    detail.lastPlayedAt = null;

    await mountWith(detail);

    // A never-played game shows no "0h" and no empty label at all.
    expect(
      container.querySelector(".gd-stats__item[data-fact-id='playtime']"),
    ).toBeNull();
    expect(
      container.querySelector(".gd-stats__item[data-fact-id='last-played']"),
    ).toBeNull();
  });

  it("leaves out the social cards when the detail ships no social data", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.friends = [];
    detail.activity = [];
    detail.relatedGames = [];
    detail.achievements = null;

    await mountWith(detail);

    for (const card of [".gd-achievements", ".gd-friends", ".gd-activity", ".gd-related"]) {
      expect(container.querySelector(card), card).toBeNull();
    }
  });
});

describe("wallpaper dialog category rows", () => {
  it("renders one row per shape, each holding only its own category's tiles", async () => {
    const counts: Record<WallpaperCategory, number> = {
      cover: 5,
      landscape: 3,
      background: 2,
      logo: 1,
    };
    const asked: WallpaperCategory[] = [];

    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        asked.push(category);
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, counts[category]),
        };
      },
    });

    // One scoped request per row — never one flat search that is sorted after.
    expect([...asked].sort()).toEqual([
      "background",
      "cover",
      "landscape",
      "logo",
    ]);

    // Two columns: the card shapes stack on the left as sideways rails, the
    // background runs down the right where a tile is big enough to judge.
    const cards = [
      ...container.querySelectorAll<HTMLElement>(
        ".gd-wallpanes__cards .gd-wallrow",
      ),
    ];
    expect(cards.map((row) => row.dataset.category)).toEqual([
      "cover",
      "landscape",
      "logo",
    ]);
    const feed = [
      ...container.querySelectorAll<HTMLElement>(
        ".gd-wallpanes__feed .gd-wallrow",
      ),
    ];
    expect(feed.map((row) => row.dataset.category)).toEqual(["background"]);
    const rows = [...container.querySelectorAll<HTMLElement>(".gd-wallrow")];
    expect(
      rows.map((row) => row.querySelector(".gd-wallrow__title")?.textContent),
    ).toEqual(["Cover", "Landscape cover", "Logo", "Background"]);

    expect(rowTiles("cover")).toHaveLength(5);
    expect(rowTiles("landscape")).toHaveLength(3);
    expect(rowTiles("background")).toHaveLength(2);
    expect(rowTiles("logo")).toHaveLength(1);

    // A row that answered shows everything it holds and pads nothing: it is a
    // scroller, so there is no fixed number of slots to fill.
    expect(
      container.querySelectorAll(".gd-wallgrid__ghost"),
    ).toHaveLength(0);

    // The portrait row only ever holds portrait results.
    expect(
      rowTiles("cover").map((tile) => tile.getAttribute("aria-label")),
    ).toEqual(["cover 0", "cover 1", "cover 2", "cover 3", "cover 4"]);

    // Each grid carries its category so the CSS can give Cover the 2:3 shape.
    expect(
      container.querySelector(".gd-wallgrid[data-category='cover']"),
    ).not.toBeNull();

  });

  it("shows every tile a row holds, because the row is a scroller", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 8),
        };
      },
    });

    // No five-tile cap and no "see all": a scroller already reaches the eighth
    // tile, so a control whose only job was revealing it had nothing to do.
    expect(rowTiles("background")).toHaveLength(8);
    expect(
      container.querySelectorAll("[data-focus-key^='wallpaper-seeall-']"),
    ).toHaveLength(0);
    // Paging survives, because the tiles *it* would reveal have not been
    // fetched yet — that is the one thing scrolling cannot do.
    expect(
      container.querySelector("[data-focus-key='wallpaper-more-background']"),
    ).not.toBeNull();
  });

  it("asks every source at once instead of making the user pick one", async () => {
    const asked: WallpaperCategory[] = [];
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        asked.push(category);
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: [],
        };
      },
    });

    // Choosing a provider was a question with no good answer — the person
    // asking wants the best picture, not a source — so the picker is gone and
    // the backend merges all of them.
    expect(container.querySelector(".gd-search__source")).toBeNull();
    // The request carries the row and the query, and nothing else.
    expect(asked.sort()).toEqual(["background", "cover", "landscape", "logo"]);
    // The query box stays: it is the only way to correct a wrong auto-match.
    expect(
      container.querySelector("[data-focus-key='wallpaper-search-input']"),
    ).not.toBeNull();
  });

  it("narrows to a single row when a chip is picked, and restores every row on a second click", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 4),
        };
      },
    });

    expect(container.querySelectorAll(".gd-chip")).toHaveLength(4);
    expect(container.querySelectorAll(".gd-wallrow")).toHaveLength(4);

    container
      .querySelector<HTMLElement>("[data-focus-key='wallpaper-chip-landscape']")
      ?.click();

    const rows = [...container.querySelectorAll<HTMLElement>(".gd-wallrow")];
    expect(rows).toHaveLength(1);
    expect(rows[0].dataset.category).toBe("landscape");
    expect(rowTiles("landscape")).toHaveLength(4);

    const chip = container.querySelector<HTMLElement>(
      "[data-focus-key='wallpaper-chip-landscape']",
    );
    expect(chip?.getAttribute("aria-pressed")).toBe("true");
    expect(chip?.classList.contains("gd-chip--active")).toBe(true);
    // The tick badge only rides the selected chip.
    expect(container.querySelectorAll(".gd-chip--active")).toHaveLength(1);

    // Clicking the lit chip again clears the filter.
    container
      .querySelector<HTMLElement>("[data-focus-key='wallpaper-chip-landscape']")
      ?.click();
    expect(container.querySelectorAll(".gd-wallrow")).toHaveLength(4);
    expect(container.querySelectorAll(".gd-chip--active")).toHaveLength(0);
  });

  it("keeps a failing row's error inside that row while its neighbours still render", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        if (category === "cover") throw new Error("Cover art search failed.");
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 3),
        };
      },
    });

    const coverRow = container.querySelector<HTMLElement>(
      ".gd-wallrow[data-category='cover']",
    );
    expect(coverRow).not.toBeNull();
    expect(
      coverRow?.querySelector(".gd-search__notice--error")?.textContent,
    ).toBe("Cover art search failed.");
    expect(rowTiles("cover")).toHaveLength(0);

    // The other two rows are untouched, and carry no error of their own.
    expect(rowTiles("landscape")).toHaveLength(3);
    expect(rowTiles("background")).toHaveLength(3);
    expect(
      container.querySelectorAll(".gd-search__notice--error"),
    ).toHaveLength(1);
  });

  it("ticks a tile with the violet check and never asks which slot it fills", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 2),
        };
      },
    });

    expect(container.querySelector(".gd-roles")).toBeNull();

    container
      .querySelector<HTMLElement>("[data-focus-key='wall-cover-0']")
      ?.click();

    const tile = container.querySelector<HTMLElement>(
      "[data-focus-key='wall-cover-0']",
    );
    expect(tile?.classList.contains("gd-wallgrid__tile--selected")).toBe(true);
    expect(tile?.querySelector(".gd-wallgrid__check")).not.toBeNull();
    // The row already named the slot, so no "Apply as" picker ever appears.
    expect(container.querySelector(".gd-roles")).toBeNull();
    expect(
      container.querySelector<HTMLButtonElement>(
        "[data-focus-key='wallpaper-apply']",
      )?.disabled,
    ).toBe(false);
  });

  it("keeps every inner scroll position across a repaint", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 30),
        };
      },
    });
    const scroller = (key: string): HTMLElement =>
      container.querySelector<HTMLElement>(`[data-scroll-key='${key}']`)!;
    const feed = scroller("wallgrid-background");
    const cover = scroller("wallgrid-cover");
    feed.scrollTop = 420;
    cover.scrollLeft = 150;
    scroller("wallpanes-cards").scrollTop = 80;

    // A tick repaints the whole page; the rows are rebuilt from scratch.
    container
      .querySelector<HTMLElement>("[data-focus-key='wall-background-0']")
      ?.click();

    expect(scroller("wallgrid-background")).not.toBe(feed);
    expect(scroller("wallgrid-background").scrollTop).toBe(420);
    expect(scroller("wallgrid-cover").scrollLeft).toBe(150);
    expect(scroller("wallgrid-cover").scrollTop).toBe(0);
    expect(scroller("wallpanes-cards").scrollTop).toBe(80);
  });
});

describe("resetting the covers", () => {
  it("refills all three roles through one action", async () => {
    const requested: string[] = [];
    const detail = createFallbackGameDetail(GAME_ID);
    await mountWith(detail, {
      async resetArtwork(gameId) {
        requested.push(gameId);
        return {
          title: "Test",
          replaced: ["cover", "landscape", "background"],
        };
      },
    });

    // The action replaced the old single-image search, which downloaded one
    // picture and used it as cover, landscape and background at once.
    const entry = container.querySelector<HTMLButtonElement>(
      "[data-focus-key='menu-artwork']",
    );
    expect(entry?.textContent).toContain("Reset the covers");
    entry!.click();
    await flush();
    expect(requested).toEqual([GAME_ID]);
  });

  it("says which role it could not find art for instead of reporting success", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    await mountWith(detail, {
      async resetArtwork() {
        return { title: "Test", replaced: ["cover", "background"] };
      },
    });

    container
      .querySelector<HTMLButtonElement>("[data-focus-key='menu-artwork']")!
      .click();
    await flush();

    // A game whose publisher never uploaded a wide capsule keeps the landscape
    // image it had, and the page says so rather than claiming a clean result.
    expect(container.textContent).toContain("no landscape cover was found");
  });
});

describe("game detail page on a device that cannot install", () => {
  const appStore = { id: "app-store", label: "iPhone & iPad version", detail: "App Store · FromSoftware" };
  const steamPage = { id: "steam-page", label: "View on Steam", detail: "Its page on the Steam store" };

  async function mountSteamGame(choices: { id: string; label: string; detail: string }[]) {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.primaryAction = "install-steam";
    detail.launchable = false;
    detail.offers = [];
    const storeChoices = {
      list: vi.fn(async () => choices),
      open: vi.fn(async () => false),
    };
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
      client: clientWithDetail(detail),
      storeChoices: () => storeChoices,
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
    await flush();
    return storeChoices;
  }

  const primary = (): HTMLButtonElement =>
    container.querySelector<HTMLButtonElement>(".gd-primary-action")!;

  it("turns the quiet Install via Steam into an Install that offers where to get it", async () => {
    const storeChoices = await mountSteamGame([appStore, steamPage]);
    expect(primary().disabled).toBe(false);
    expect(primary().textContent).toBe("Install");

    primary().click();
    await flush();

    const menu = container.querySelector<HTMLElement>(".gd-store-choices .play-launch-menu")!;
    expect(menu.hidden).toBe(false);
    expect([...menu.querySelectorAll("[data-store-choice]")].map((row) => row.getAttribute("data-store-choice"))).toEqual([
      "app-store",
      "steam-page",
    ]);

    menu.querySelector<HTMLButtonElement>("[data-store-choice='steam-page']")!.click();
    await flush();
    expect(menu.hidden).toBe(true);
    expect(storeChoices.open).toHaveBeenCalledWith(GAME_ID, "steam-page");
  });

  it("opens the only place there is straight away", async () => {
    const storeChoices = await mountSteamGame([steamPage]);
    primary().click();
    await flush();
    expect(container.querySelector<HTMLElement>(".gd-store-choices .play-launch-menu")!.hidden).toBe(true);
    expect(storeChoices.open).toHaveBeenCalledWith(GAME_ID, "steam-page");
  });

  const playport = { id: "playport", label: "PC version", detail: "Playport · Runs" };

  async function mountGogGame(playportInstalled: boolean) {
    const detail = createFallbackGameDetail(GAME_ID);
    // What an iPhone's host sends for a GOG game: no client, no store page.
    detail.source = "gog";
    detail.primaryAction = "unavailable";
    detail.hostPlatform = "other";
    detail.supportedPlatforms = ["windows"];
    detail.launchable = false;
    detail.offers = [];
    const storeChoices = {
      list: vi.fn(async () => [playport]),
      open: vi.fn(async () => false),
    };
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
      client: clientWithDetail(detail),
      storeChoices: () => storeChoices,
      playportInstalled: () => playportInstalled,
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
    await flush();
    return storeChoices;
  }

  it("sends a GOG game to Playport when Playport is installed", async () => {
    const storeChoices = await mountGogGame(true);
    expect(primary().disabled).toBe(false);
    expect(primary().textContent).toBe("Install");

    primary().click();
    await flush();

    // Its one answer opens without a menu.
    expect(storeChoices.list).toHaveBeenCalledWith(GAME_ID);
    expect(storeChoices.open).toHaveBeenCalledWith(GAME_ID, "playport");
  });

  it("leaves a GOG game unavailable where nothing can take it", async () => {
    const storeChoices = await mountGogGame(false);
    expect(primary().disabled).toBe(true);
    expect(primary().dataset.action).toBe("unavailable");
    primary().click();
    await flush();
    expect(storeChoices.list).not.toHaveBeenCalled();
  });
});

describe("installing a Windows-only Epic game on macOS", () => {
  const primary = () =>
    container.querySelector<HTMLButtonElement>("[data-focus-key='primary-action']")!;
  const menu = () => container.querySelector<HTMLElement>(".gd-store-choices .play-launch-menu")!;

  async function mountEpicWindowsGame(
    runnerStatus: { state: "ready" | "whisky-missing" | "unavailable"; ready: boolean },
  ) {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.title = "Death Stranding";
    detail.source = "epic";
    detail.hostPlatform = "macos";
    detail.supportedPlatforms = ["windows"];
    detail.macCompatibility = "not-native";
    detail.primaryAction = "install-epic";
    detail.installState = "not-installed";
    detail.launchable = false;
    const epicPcInstall = {
      status: vi.fn(async () => runnerStatus),
      install: vi.fn(async () => {}),
    };
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
      client: clientWithDetail(detail),
      epicPcInstall: () => epicPcInstall,
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
    await flush();
    return epicPcInstall;
  }

  it("opens a PC version row with a Ready pill and installs on click when Whisky is installed", async () => {
    const epicPcInstall = await mountEpicWindowsGame({ state: "ready", ready: true });
    expect(primary().disabled).toBe(false);
    expect(primary().textContent).toBe("Install");

    primary().click();
    await flush();

    expect(epicPcInstall.status).toHaveBeenCalledTimes(1);
    expect(menu().hidden).toBe(false);
    const row = menu().querySelector<HTMLButtonElement>("[data-epic-pc-option='default']")!;
    expect(row.disabled).toBe(false);
    expect(row.querySelector(".play-launch-option__label")?.textContent).toBe("PC version");
    expect(row.querySelector(".ws-pill")?.textContent).toBe("Ready");

    row.click();
    await flush();
    expect(epicPcInstall.install).toHaveBeenCalledWith(GAME_ID, false);
    expect(menu().hidden).toBe(true);
  });

  it("shows a disabled PC version row with a Whisky missing pill when Whisky is absent", async () => {
    const epicPcInstall = await mountEpicWindowsGame({ state: "whisky-missing", ready: false });
    primary().click();
    await flush();

    expect(menu().hidden).toBe(false);
    const row = menu().querySelector<HTMLButtonElement>("[data-epic-pc-option='default']")!;
    expect(row.disabled).toBe(true);
    expect(row.querySelector(".ws-pill")?.textContent).toBe("Whisky missing");
    row.click();
    await flush();
    expect(epicPcInstall.install).not.toHaveBeenCalled();
  });
});

describe("watching an Epic install", () => {
  const status = (
    state: "not-installed" | "installing" | "installed",
    percent = 0,
  ) => ({
    appName: "Sugar",
    state,
    percent,
    installedBytes: 0,
    totalBytes: 0,
    installPath: null,
  });
  const primaryText = (): string | null | undefined =>
    container.querySelector("[data-focus-key='primary-action']")?.textContent;

  function epicDetail(
    installState: "not-installed" | "installing" | "installed",
  ) {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.source = "epic";
    detail.primaryAction =
      installState === "installed" ? "play" : "install-epic";
    detail.installState = installState;
    return detail;
  }

  afterEach(() => {
    vi.useRealTimers();
  });

  it("follows an install from the hand-off to Play without settling early", async () => {
    const sequence = [
      status("not-installed"),
      status("not-installed"),
      status("installing", 40),
      status("installed", 100),
    ];
    let polls = 0;
    let installed = false;
    const detail = epicDetail("not-installed");
    await mountWith(detail, {
      async getDetail() {
        return installed ? epicDetail("installed") : detail;
      },
      async epicInstallStatus() {
        const next = sequence[Math.min(polls, sequence.length - 1)];
        polls += 1;
        installed = next.state === "installed";
        return next;
      },
    });
    vi.useFakeTimers();
    expect(primaryText()).toContain("Install");

    container
      .querySelector<HTMLElement>("[data-focus-key='primary-action']")
      ?.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(primaryText()).toContain("Install");

    // The launcher has not written a manifest yet: still waiting, not done.
    await vi.advanceTimersByTimeAsync(2_000);
    expect(primaryText()).toContain("Install");
    await vi.advanceTimersByTimeAsync(2_000);
    expect(polls).toBe(2);
    expect(primaryText()).toContain("Install");

    await vi.advanceTimersByTimeAsync(2_000);
    expect(primaryText()).toContain("Downloading 40%");
    expect(
      container
        .querySelector("[data-focus-key='primary-action']")
        ?.getAttribute("aria-valuenow"),
    ).toBe("40");

    await vi.advanceTimersByTimeAsync(2_000);
    expect(primaryText()).toContain("Play");
    // The watch is over: nothing keeps polling a finished install.
    await vi.advanceTimersByTimeAsync(10_000);
    expect(polls).toBe(4);
  });

  it("gives up on a download that never starts, after the grace period", async () => {
    let polls = 0;
    await mountWith(epicDetail("not-installed"), {
      async epicInstallStatus() {
        polls += 1;
        return status("not-installed");
      },
    });
    vi.useFakeTimers();
    container
      .querySelector<HTMLElement>("[data-focus-key='primary-action']")
      ?.click();
    await vi.advanceTimersByTimeAsync(4 * 60_000);
    // Four minutes in, it is still watching.
    expect(polls).toBeGreaterThan(100);
    await vi.advanceTimersByTimeAsync(2 * 60_000);
    const afterDeadline = polls;
    await vi.advanceTimersByTimeAsync(7_000);
    expect(polls).toBe(afterDeadline);
    expect(primaryText()).toContain("Install");
  });

  it("picks the progress back up when the page opens mid-download", async () => {
    vi.useFakeTimers();
    let polls = 0;
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
      client: clientWithDetail(epicDetail("installing"), {
        async epicInstallStatus() {
          polls += 1;
          return status("installing", 63);
        },
      }),
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
    await vi.advanceTimersByTimeAsync(2_000);
    expect(polls).toBeGreaterThan(0);
    expect(primaryText()).toContain("Downloading 63%");
  });

  it("updates download progress in place without rebuilding the page DOM", async () => {
    vi.useFakeTimers();
    const percents = [12, 12, 37];
    let index = 0;
    const page = createGameDetailPage({
      navigate: () => {},
      back: () => {},
      play: () => {},
      client: clientWithDetail(epicDetail("installing"), {
        async epicInstallStatus() {
          const percent = percents[Math.min(index, percents.length - 1)];
          index += 1;
          return status("installing", percent);
        },
      }),
    });
    host = new PageLifecycleHost(container, page);
    await host.activate({ page: "game", gameId: GAME_ID, from: "library" });

    const buttonBefore = container.querySelector<HTMLButtonElement>(
      "[data-focus-key='primary-action']",
    );
    const heroBefore = container.querySelector<HTMLElement>(".gd-hero");
    expect(buttonBefore).not.toBeNull();
    expect(heroBefore).not.toBeNull();

    await vi.advanceTimersByTimeAsync(2_000);
    expect(primaryText()).toContain("Downloading 12%");
    expect(
      container.querySelector("[data-focus-key='primary-action']"),
    ).toBe(buttonBefore);
    expect(container.querySelector(".gd-hero")).toBe(heroBefore);

    await vi.advanceTimersByTimeAsync(2_000);
    expect(
      container.querySelector("[data-focus-key='primary-action']"),
    ).toBe(buttonBefore);

    await vi.advanceTimersByTimeAsync(2_000);
    expect(primaryText()).toContain("Downloading 37%");
    expect(buttonBefore?.getAttribute("aria-valuenow")).toBe("37");
    expect(
      container.querySelector("[data-focus-key='primary-action']"),
    ).toBe(buttonBefore);
    expect(container.querySelector(".gd-hero")).toBe(heroBefore);
  });
});

describe("saving chosen artwork", () => {
  /** A promise the test settles by hand, to hold a save mid-flight. */
  function deferred(): { promise: Promise<void>; resolve(): void } {
    let resolve!: () => void;
    const promise = new Promise<void>((done) => {
      resolve = done;
    });
    return { promise, resolve };
  }

  /** A search that offers two tiles per row, and a recording save path. */
  function savingClient(
    calls: string[],
    gate: Promise<void>,
  ): Partial<GameDetailPageClient> {
    return {
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 2),
        };
      },
      async importWallpaper(_gameId, candidateId) {
        calls.push(`import:${candidateId}`);
        await gate;
        return [
          {
            id: `saved-${candidateId}`,
            kind: "wallpaper",
            title: candidateId,
            previewUrl: `/media/${candidateId}.jpg`,
            origin: "imported",
            selected: true,
            availableOffline: true,
          },
        ];
      },
      async selectMedia(_gameId, mediaId) {
        calls.push(`select:${mediaId}`);
        return [];
      },
      async setHomeImage(_gameId, mediaId, role) {
        calls.push(`home:${mediaId}:${role}`);
      },
    };
  }

  const tick = (key: string): void =>
    container.querySelector<HTMLElement>(`[data-focus-key='${key}']`)?.click();

  it("finishes the whole chain after the page is left, then refreshes the library", async () => {
    const calls: string[] = [];
    const gate = deferred();
    const onLibraryChanged = vi.fn();
    const notify = vi.fn();
    await openWallpaperDialog(savingClient(calls, gate.promise), {
      onLibraryChanged,
      notify,
    });

    tick("wall-cover-0");
    tick("wall-background-0");
    tick("wallpaper-apply");
    await flush();
    expect(calls).toEqual(["import:cover-0"]);

    // Navigating away aborts the page's own requests, but not this save.
    host!.deactivate();
    gate.resolve();
    await flush();

    expect(calls).toEqual([
      "import:cover-0",
      "import:background-0",
      "select:saved-background-0",
      "home:saved-cover-0:cover",
      "home:saved-background-0:background",
    ]);
    expect(onLibraryChanged).toHaveBeenCalledTimes(1);
    expect(notify).toHaveBeenCalledWith("2 wallpapers applied to this game.");
  });

  it("reports a failure after the page is left, and still refreshes the library", async () => {
    const calls: string[] = [];
    const gate = deferred();
    const onLibraryChanged = vi.fn();
    const notify = vi.fn();
    await openWallpaperDialog(
      {
        ...savingClient(calls, gate.promise),
        async selectMedia() {
          throw new Error("The disk is full.");
        },
      },
      { onLibraryChanged, notify },
    );

    tick("wall-background-0");
    tick("wallpaper-apply");
    await flush();
    host!.deactivate();
    gate.resolve();
    await flush();

    expect(calls).toEqual(["import:background-0"]);
    expect(notify).toHaveBeenCalledWith("The disk is full.");
    expect(onLibraryChanged).toHaveBeenCalledTimes(1);
  });

  it("shows the save as in progress when the page is reopened, then reloads the game", async () => {
    const calls: string[] = [];
    const gate = deferred();
    const onLibraryChanged = vi.fn();
    let loads = 0;
    await openWallpaperDialog(
      {
        ...savingClient(calls, gate.promise),
        async getDetail() {
          loads += 1;
          const detail = createFallbackGameDetail(GAME_ID);
          detail.media = [];
          return detail;
        },
      },
      { onLibraryChanged },
    );

    tick("wall-cover-0");
    tick("wallpaper-apply");
    await flush();
    host!.deactivate();
    await host!.activate({ page: "game", gameId: GAME_ID, from: "library" });
    await flush();

    expect(container.textContent).toContain("Saving wallpapers…");
    const loadsWhileSaving = loads;

    gate.resolve();
    await flush();

    // A lone cover is set as the cover, never selected as the wallpaper.
    expect(calls).toEqual(["import:cover-0", "home:saved-cover-0:cover"]);
    expect(container.textContent).not.toContain("Saving wallpapers…");
    expect(loads).toBeGreaterThan(loadsWhileSaving);
    expect(onLibraryChanged).toHaveBeenCalledTimes(1);
  });

  it("runs two saves of one game one after the other", async () => {
    const calls: string[] = [];
    const gate = deferred();
    const detail = createFallbackGameDetail(GAME_ID);
    await mountWith(detail, {
      async resetArtwork() {
        calls.push("reset:start");
        await gate.promise;
        calls.push("reset:end");
        return { title: "Test", replaced: ["cover", "landscape", "background"] };
      },
      async selectMedia(_gameId, mediaId) {
        calls.push(`select:${mediaId}`);
        return [];
      },
      async setHomeImage(_gameId, mediaId) {
        calls.push(`home:${mediaId}`);
      },
    });

    container
      .querySelector<HTMLButtonElement>("[data-focus-key='menu-artwork']")!
      .click();
    await flush();
    expect(calls).toEqual(["reset:start"]);

    // A saved wallpaper applied from the picker while the reset is still running.
    const rail = detail.media.find((item) => item.kind === "wallpaper");
    expect(rail).toBeDefined();
    container
      .querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.click();
    container
      .querySelector<HTMLElement>("[data-focus-key='menu-wallpaper']")
      ?.click();
    await flush();
    container
      .querySelector<HTMLElement>(`[data-focus-key='wall-${rail!.id}']`)
      ?.click();
    container
      .querySelector<HTMLElement>("[data-focus-key='wallpaper-apply']")
      ?.click();
    await flush();
    expect(calls).toEqual(["reset:start"]);

    gate.resolve();
    await flush();
    expect(calls).toEqual([
      "reset:start",
      "reset:end",
      `select:${rail!.id}`,
      `home:${rail!.id}`,
    ]);
  });
});

describe("game detail page store media", () => {
  const storeMedia = {
    movies: [
      {
        title: "Launch Trailer",
        thumbUrl: "/store/movie-t.jpg",
        mp4Url: "https://video.akamai.steamstatic.com/movie_max.mp4",
      },
    ],
    screenshots: [
      { thumbUrl: "/store/s1-t.jpg", fullUrl: "/store/s1.jpg" },
      { thumbUrl: "/store/s2-t.jpg", fullUrl: "/store/s2.jpg" },
    ],
  };

  const tiles = (): HTMLElement[] => [
    ...container.querySelectorAll<HTMLElement>(".gd-gallery__tile"),
  ];

  it("lists the trailer first, then the screenshots, and ignores the chosen wallpapers", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    expect(detail.media.some((item) => item.kind === "wallpaper")).toBe(true);

    await mountWith(detail, { getStoreMedia: async () => storeMedia });

    expect(tiles().map((tile) => tile.dataset.mediaKind)).toEqual([
      "video",
      "screenshot",
      "screenshot",
    ]);
    expect(tiles()[0]?.querySelector(".gd-gallery__play")).not.toBeNull();
    expect(
      tiles()[0]?.querySelector<HTMLImageElement>("img")?.getAttribute("src"),
    ).toBe("/store/movie-t.jpg");
    expect(tiles()[1]?.querySelector(".gd-gallery__play")).toBeNull();
  });

  it("starts the first trailer muted when sound is off in Settings, and with sound when it is clicked", async () => {
    await mountWith(
      createFallbackGameDetail(GAME_ID),
      { getStoreMedia: async () => storeMedia },
      { trailerSound: () => false },
    );

    // Opened like a store page: the trailer is already in the hero, muted,
    // with no play button over it.
    let video = container.querySelector<HTMLVideoElement>(".gd-hero__video");
    expect(video?.getAttribute("src")).toBe(
      "https://video.akamai.steamstatic.com/movie_max.mp4",
    );
    expect(video?.controls).toBe(true);
    expect(video?.autoplay).toBe(true);
    expect(video?.muted).toBe(true);
    expect(video?.poster).toContain("/store/movie-t.jpg");
    expect(container.querySelector<HTMLElement>(".gd-hero__play")?.hidden).toBe(true);
    expect(tiles()[0]?.classList.contains("gd-gallery__tile--selected")).toBe(true);

    // Clicking the playing tile hands the hero back to the pictures...
    tiles()[0]?.click();
    expect(container.querySelector(".gd-hero__video")).toBeNull();

    // ...and choosing it plays it with sound.
    tiles()[0]?.click();
    video = container.querySelector<HTMLVideoElement>(".gd-hero__video");
    expect(video).not.toBeNull();
    expect(video?.muted).toBe(false);
  });

  it("plays a trailer that starts on its own with sound by default", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID), {
      getStoreMedia: async () => storeMedia,
    });
    expect(container.querySelector<HTMLVideoElement>(".gd-hero__video")?.muted).toBe(false);
  });

  it("shows each tile as the arrows reach it, without a confirm press", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID), {
      getStoreMedia: async () => storeMedia,
    });

    const shot = tiles()[1]!;
    shot.dataset.navFocus = "";
    shot.focus();
    await flush();

    expect(container.querySelector(".gd-hero__video")).toBeNull();
    expect(
      container.querySelector<HTMLImageElement>(".gd-hero__image")?.getAttribute("src"),
    ).toBe("/store/s1.jpg");
  });

  it("shows a clicked screenshot full size in the hero", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID), {
      getStoreMedia: async () => storeMedia,
    });

    tiles()[2]?.click();

    expect(
      container
        .querySelector<HTMLImageElement>(".gd-hero__image")
        ?.getAttribute("src"),
    ).toBe("/store/s2.jpg");
  });

  it("cycles the screenshots in the hero when nothing is picked", async () => {
    vi.useFakeTimers();
    try {
      // A game with a wallpaper applied keeps it; the slideshow is for the rest.
      const detail = createFallbackGameDetail(GAME_ID);
      detail.media = [];
      const page = createGameDetailPage({
        navigate: () => {},
        back: () => {},
        play: () => {},
        // The trailer would take the hero; this is about the pictures.
        autoplayTrailers: () => false,
        client: clientWithDetail(detail, {
          getStoreMedia: async () => storeMedia,
        }),
      });
      host = new PageLifecycleHost(container, page);
      await host.activate({ page: "game", gameId: GAME_ID, from: "library" });
      await vi.advanceTimersByTimeAsync(0);
      const heroSrc = (): string | null | undefined =>
        container
          .querySelector<HTMLImageElement>(".gd-hero__image")
          ?.getAttribute("src");
      expect(heroSrc()).toBe("/store/s1.jpg");
      await vi.advanceTimersByTimeAsync(7_000);
      expect(heroSrc()).toBe("/store/s2.jpg");
    } finally {
      vi.useRealTimers();
    }
  });

  it("paints the page first and adds the rail when the store answers", async () => {
    let answer: (value: typeof storeMedia) => void = () => {};
    const pending = new Promise<typeof storeMedia>((resolve) => {
      answer = resolve;
    });
    await mountWith(createFallbackGameDetail(GAME_ID), {
      getStoreMedia: () => pending,
    });
    expect(container.querySelector(".gd-hero__title")).not.toBeNull();
    expect(container.querySelector(".gd-gallery")).toBeNull();

    answer(storeMedia);
    await flush();
    expect(tiles()).toHaveLength(3);
  });

  it("shows no rail when the store has nothing, or fails", async () => {
    await mountWith(createFallbackGameDetail(GAME_ID), {
      async getStoreMedia() {
        throw new Error("offline");
      },
    });
    expect(container.querySelector(".gd-gallery")).toBeNull();
    expect(container.querySelector(".gd-hero__title")).not.toBeNull();
  });
});

describe("wallpaper dialog quality badges and the 4K-only background search", () => {
  it("badges each tile with the size its source reported, and nothing when unknown", async () => {
    await openWallpaperDialog({
      async searchWallpapers(category, query) {
        const base = candidatesFor(category, 3);
        const sizes: Array<[number, number] | null> =
          category === "logo"
            ? [[800, 300], null, [1200, 400]]
            : [[3840, 2160], [1920, 1080], null];
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: base.map((candidate, index) => {
            const size = sizes[index];
            return size
              ? { ...candidate, width: size[0], height: size[1] }
              : candidate;
          }),
        };
      },
    });
    const badges = (category: WallpaperCategory): Array<string | null> =>
      rowTiles(category).map(
        (tile) =>
          tile.querySelector(".gd-wallgrid__quality")?.textContent ?? null,
      );
    expect(badges("background")).toEqual(["4K", "1080p", null]);
    expect(badges("cover")).toEqual(["4K", "1080p", null]);
    // A wordmark is never "1080p": it always shows its pixel size.
    expect(badges("logo")).toEqual(["800×300", null, "1200×400"]);
  });

  it("asks the backend for 4K only when the Background toggle is on, and remembers it", async () => {
    const asked: Array<{ category: WallpaperCategory; only4k?: boolean }> = [];
    await openWallpaperDialog({
      async searchWallpapers(category, query, _offset, _signal, options) {
        asked.push({ category, only4k: options?.only4k });
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: candidatesFor(category, 1),
        };
      },
    });
    // Off by default: nothing asks for 4K only, on any row.
    expect(asked).toHaveLength(4);
    expect(asked.every((call) => call.only4k === false)).toBe(true);

    const toggle = (): HTMLButtonElement =>
      container.querySelector<HTMLButtonElement>(
        ".gd-wallrow[data-category='background'] .gd-wallrow__toggle",
      )!;
    // Only the Background row carries the toggle.
    expect(container.querySelectorAll(".gd-wallrow__toggle")).toHaveLength(1);
    expect(toggle().getAttribute("aria-pressed")).toBe("false");

    asked.length = 0;
    toggle().click();
    await flush();
    // Only the Background row is refilled, and it asks for 4K only.
    expect(asked).toEqual([{ category: "background", only4k: true }]);
    expect(toggle().getAttribute("aria-pressed")).toBe("true");

    // Closing and reopening the dialog keeps the choice for later searches.
    container
      .querySelector<HTMLElement>("[data-focus-key='wallpaper-modal-close']")
      ?.click();
    await flush();
    container
      .querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.click();
    container
      .querySelector<HTMLElement>("[data-focus-key='menu-wallpaper']")
      ?.click();
    await flush();
    expect(toggle().getAttribute("aria-pressed")).toBe("true");

    asked.length = 0;
    toggle().click();
    await flush();
    expect(asked).toEqual([{ category: "background", only4k: false }]);
  });

  it("keeps saved logos and covers out of the Background row", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    const saved = (
      id: string,
      title: string,
      extra: Partial<(typeof detail.media)[number]> = {},
    ): (typeof detail.media)[number] => ({
      id,
      kind: "wallpaper",
      title,
      previewUrl: `game-media:${id}.jpg`,
      origin: "downloaded",
      selected: false,
      availableOffline: true,
      ...extra,
    });
    detail.media = [
      saved("bg", "A Way Out — background (4K)", {
        role: "background",
        width: 3840,
        height: 2160,
      }),
      saved("logo-old", "A Way Out — logo"),
      saved("cover-old", "A Way Out — cover"),
      saved("capsule-old", "A Way Out — capsule"),
      saved("logo-new", "Picked", { role: "logo" }),
    ];
    await mountWith(detail, {
      async searchWallpapers(category, query) {
        return {
          phase: "ready",
          category,
          query,
          message: "",
          candidates: [],
        };
      },
    });
    container
      .querySelector<HTMLElement>("[data-focus-key='more-actions']")
      ?.click();
    container
      .querySelector<HTMLElement>("[data-focus-key='menu-wallpaper']")
      ?.click();
    await flush();
    const tiles = rowTiles("background");
    expect(tiles.map((tile) => tile.getAttribute("aria-label"))).toEqual([
      "A Way Out — background (4K)",
    ]);
    // Saved media shows its quality too, when it is known.
    expect(tiles[0].querySelector(".gd-wallgrid__quality")?.textContent).toBe(
      "4K",
    );
  });
});

/** A Quicky host with one title on offer, and a way to push the installer's ticks. */
/**
 * A Quicky host: the titles it names up front, whether it can search its
 * sources, what a search finds, and the installs the page asked it to start.
 */
function fakeQuiky(
  titles: QuikyTitle[],
  options: { searchable?: boolean; hits?: QuikyTitle[]; active?: QuikyProgress[] } = {},
) {
  let onProgress: ((progress: QuikyProgress) => void) | null = null;
  const searches: string[] = [];
  const installs: string[] = [];
  const cancels: string[] = [];
  const client: QuikyClient = {
    async getStatus() {
      return {
        available: true,
        searchable: options.searchable === true,
        pluginName: "Quicky",
        version: "1",
        message: "",
        titles,
        active: options.active ?? [],
      };
    },
    async search(query) {
      searches.push(query);
      return options.hits ?? [];
    },
    async startInstall(slug) {
      installs.push(slug);
    },
    async cancelInstall(slug) {
      cancels.push(slug);
    },
    subscribe(callback) {
      onProgress = callback;
      return () => {
        onProgress = null;
      };
    },
  };
  return {
    client,
    searches,
    installs,
    cancels,
    emit: (progress: QuikyProgress) => onProgress?.(progress),
  };
}

describe("buying and installing from the game page", () => {
  const astroTitle: QuikyTitle = {
    slug: "astro-bot",
    title: "Astro Bot",
    matchTitles: [normaliseTitle("Astro Bot")],
    downloadBytes: 1,
    installed: false,
    installPath: null,
  };

  function astroDetail(primaryAction: "view-offer" | "play" = "view-offer") {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.title = "Astro Bot";
    detail.primaryAction = primaryAction;
    detail.offers = [
      {
        id: "offer_steam",
        gameId: GAME_ID,
        provider: "steam",
        providerLabel: "Steam",
        priceMinor: 2_999,
        currency: "USD",
        region: "us",
        verifiedAt: new Date().toISOString(),
        availability: "available",
        stale: false,
      },
    ];
    return detail;
  }

  it("opens a plugin game's page through the host from the same game page", async () => {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.primaryAction = "open-plugin-page";
    detail.offers = [];
    detail.pluginOffer = {
      label: "Demo deals",
      price: { currency: "EUR", amountMinor: 1_999, regularAmountMinor: null },
    };
    const openPluginPage = vi.fn(async () => undefined);
    await mountWith(detail, { openPluginPage });

    const button = container.querySelector<HTMLButtonElement>(".gd-primary-action")!;
    expect(button.disabled).toBe(false);
    expect(button.textContent).toMatch(/Buy on Demo deals/);
    expect(button.textContent).toMatch(/19[.,]99/);

    button.click();
    await flush();
    expect(openPluginPage).toHaveBeenCalledWith(GAME_ID, expect.anything());
  });

  it("offers the repack's install beside the purchase, and repaints its progress without rebuilding the hero", async () => {
    const quiky = fakeQuiky([astroTitle]);
    await mountWith(astroDetail(), {}, { quiky: quiky.client });

    // The shop is its mark, not its name: the name lives in the aria-label.
    expect(container.querySelector(".gd-offer")?.textContent).not.toMatch(/Steam/);
    expect(container.querySelector(".gd-offer")?.getAttribute("aria-label")).toMatch(/Steam/);
    expect(container.querySelector(".gd-offer .gd-offer__symbol svg")).not.toBeNull();
    expect(container.querySelector(".gd-offer")?.textContent).toMatch(/29[.,]99/);
    const install = container.querySelector<HTMLButtonElement>("[data-focus-key='quicky-install']");
    expect(install?.dataset.slug).toBe("astro-bot");
    const hero = container.querySelector(".gd-hero");

    quiky.emit({ slug: "astro-bot", phase: "downloading", percent: 42, message: "", installPath: null });

    expect(container.querySelector(".gd-hero")).toBe(hero);
    expect(container.querySelector<HTMLElement>(".gd-quicky-install__fill")?.style.width).toBe("42%");
    expect(container.querySelector(".gd-quicky-install")?.getAttribute("aria-label")).toMatch(/Astro Bot/);
  });

  it("offers no repack install for a game the machine already plays", async () => {
    await mountWith(astroDetail("play"), {}, { quiky: fakeQuiky([astroTitle]).client });

    expect(container.querySelector("[data-focus-key='quicky-install']")).toBeNull();
  });

  it("grows the hero out of the store card it was opened from", async () => {
    const animate = vi.fn((_frames: Array<{ transform: string }>, _timing?: unknown) => ({ finished: Promise.resolve() }));
    Object.defineProperty(HTMLElement.prototype, "animate", { configurable: true, value: animate });
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
      right: 1000,
      bottom: 500,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    try {
      rememberOpenOrigin({ gameId: GAME_ID, left: 100, top: 50, width: 250, height: 140 });
      await mountWith(astroDetail("play"));

      // The card's centre is (225, 120); the hero's is (500, 250); the card is a quarter as wide.
      const frames = animate.mock.calls[0]?.[0] as Array<{ transform: string }> | undefined;
      expect(frames?.[0]?.transform).toBe("translate(-275px, -130px) scale(0.25)");
    } finally {
      rect.mockRestore();
      delete (HTMLElement.prototype as { animate?: unknown }).animate;
    }
  });
});

describe("a store game on the game page", () => {
  const repack: QuikyTitle = {
    slug: "astro-bot-repack",
    title: "Astro Bot",
    matchTitles: [normaliseTitle("Astro Bot")],
    downloadBytes: 1,
    installed: false,
    installPath: null,
  };

  function storeOffer(
    id: string,
    provider: StoreOffer["provider"],
    providerLabel: string,
    priceMinor: number,
  ): StoreOffer {
    return {
      id,
      gameId: GAME_ID,
      provider,
      providerLabel,
      priceMinor,
      currency: "USD",
      region: "us",
      verifiedAt: new Date().toISOString(),
      availability: "available",
      stale: false,
    };
  }

  function storeDetail(offers: StoreOffer[]) {
    const detail = createFallbackGameDetail(GAME_ID);
    detail.title = "Astro Bot";
    detail.owned = false;
    detail.primaryAction = "view-offer";
    detail.offers = offers;
    return detail;
  }

  /** The hero's grow-in, observed: the element animation and the card's rectangle. */
  function stubOpenAnimation() {
    const animate = vi.fn((_frames: Array<{ transform: string }>, _timing?: unknown) => ({
      finished: Promise.resolve(),
    }));
    Object.defineProperty(HTMLElement.prototype, "animate", { configurable: true, value: animate });
    const rect = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({
      left: 0,
      top: 0,
      width: 1000,
      height: 500,
      right: 1000,
      bottom: 500,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    return {
      animate,
      restore() {
        rect.mockRestore();
        delete (HTMLElement.prototype as { animate?: unknown }).animate;
      },
    };
  }

  it("buys from any shop that sells it, each at its own price, the cheapest filled", async () => {
    const openOffer = vi.fn(async () => undefined);
    await mountWith(
      storeDetail([
        storeOffer("offer_steam", "steam", "Steam", 2_999),
        storeOffer("offer_gog", "gog", "GOG", 1_999),
      ]),
      { openOffer },
    );

    const rows = [...container.querySelectorAll<HTMLButtonElement>(".gd-offer")];
    expect(rows.map((row) => row.dataset.offerId)).toEqual(["offer_gog", "offer_steam"]);
    // Each button carries its shop, which the stylesheet paints in that shop's colour.
    expect(rows.map((row) => row.dataset.provider)).toEqual(["gog", "steam"]);
    // The name is in the aria-label, the button shows the shop's mark and price.
    expect(rows[0]?.textContent).not.toMatch(/GOG/);
    expect(rows[0]?.querySelector(".gd-offer__symbol svg")).not.toBeNull();
    expect(rows[0]?.textContent).toMatch(/19[.,]99/);
    expect(rows[0]?.getAttribute("aria-label")).toMatch(/Buy on GOG/);

    container.querySelector<HTMLButtonElement>("[data-offer-id='offer_steam']")?.click();
    await flush();
    expect(openOffer).toHaveBeenCalledWith("offer_steam", expect.anything());
  });

  it("says a Windows-only game once, and still lets a Mac buy it", async () => {
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.hostPlatform = "macos";
    detail.supportedPlatforms = ["windows"];
    await mountWith(detail);

    // The platform lives in Game info, not as a chip under the title.
    expect(container.querySelector("[data-chip='mac']")).toBeNull();
    expect(container.querySelector<HTMLButtonElement>(".gd-offer")?.disabled).toBe(false);
  });

  it("dims a price read some time ago, and leaves a fresh one plain", async () => {
    await mountWith(
      storeDetail([
        { ...storeOffer("offer_steam", "steam", "Steam", 2_999), stale: true },
        storeOffer("offer_gog", "gog", "GOG", 1_999),
      ]),
    );

    const rows = [...container.querySelectorAll<HTMLButtonElement>(".gd-offer")];
    expect(rows.find((row) => row.dataset.offerId === "offer_steam")?.hasAttribute("data-stale")).toBe(true);
    expect(rows.find((row) => row.dataset.offerId === "offer_gog")?.hasAttribute("data-stale")).toBe(false);
  });

  it("gives a store game no achievements or activity panel, though its data is there", async () => {
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.activity = [
      {
        id: "a1",
        actorName: "PixelNinja",
        summary: "Reached 100 hours played",
        detail: "",
        avatarUrl: "",
        occurredAt: null,
      },
    ];
    await mountWith(detail);

    expect(container.querySelector(".gd-infocard--achievements")).toBeNull();
    expect(container.querySelector(".gd-achievements")).toBeNull();
    expect(container.querySelector(".gd-activity")).toBeNull();
    // The rest of the page stands: the purchases and the game's own information.
    expect(container.querySelector(".gd-offer")).not.toBeNull();
    expect(container.querySelector(".gd-infocard--facts")).not.toBeNull();
  });

  it("searches Quicky for a store game it does not name, and installs the exact title it finds", async () => {
    const quiky = fakeQuiky([], { searchable: true, hits: [repack] });
    await mountWith(
      storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]),
      {},
      { quiky: quiky.client },
    );

    const search = container.querySelector<HTMLButtonElement>("[data-quicky-mode='search']");
    expect(search?.textContent).toMatch(/Install/);
    search?.click();

    await vi.waitFor(() => expect(quiky.installs).toEqual(["astro-bot-repack"]));
    expect(quiky.searches).toEqual(["Astro Bot"]);
  });

  it("lists looser Quicky hits beside the button, and installs only the one picked", async () => {
    const deluxe: QuikyTitle = {
      ...repack,
      slug: "astro-bot-deluxe",
      title: "Astro Bot: Deluxe Edition",
      matchTitles: [],
    };
    const quiky = fakeQuiky([], { searchable: true, hits: [deluxe] });
    await mountWith(
      storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]),
      {},
      { quiky: quiky.client },
    );

    container.querySelector<HTMLButtonElement>("[data-quicky-mode='search']")?.click();
    await vi.waitFor(() =>
      expect(container.querySelector<HTMLElement>(".gd-quicky .play-launch-menu")?.hidden).toBe(false),
    );
    expect(container.querySelector("[data-store-choice='astro-bot-deluxe']")?.textContent).toMatch(
      /Astro Bot: Deluxe Edition/,
    );
    expect(quiky.installs).toEqual([]);

    container.querySelector<HTMLButtonElement>("[data-store-choice='astro-bot-deluxe']")?.click();
    await vi.waitFor(() => expect(quiky.installs).toEqual(["astro-bot-deluxe"]));
  });

  it("lists only the real Quicky hits for Elden Ring, and installs the one picked", async () => {
    const shadow: QuikyTitle = {
      slug: "elden-ring",
      title:
        "ELDEN RING: Shadow of the Erdtree Deluxe Edition, v1.12/v1.12.1 + 9 DLCs/Bonuses",
      matchTitles: [],
      downloadBytes: 1,
      installed: false,
      installPath: null,
    };
    const nightreign: QuikyTitle = {
      slug: "elden-ring-nightreign",
      title:
        "ELDEN RING NIGHTREIGN: Deluxe Edition, v1.03/v1.03.1 + 5 DLCs/Bonuses",
      matchTitles: [],
      downloadBytes: 1,
      installed: false,
      installPath: null,
    };
    const quiky = fakeQuiky([], { searchable: true, hits: [shadow, nightreign] });
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.title = "Elden Ring";
    await mountWith(detail, {}, { quiky: quiky.client });

    const search = container.querySelector<HTMLButtonElement>("[data-quicky-mode='search']");
    expect(search?.textContent).toMatch(/Install/);
    search?.click();
    await vi.waitFor(() =>
      expect(container.querySelector<HTMLElement>(".gd-quicky .play-launch-menu")?.hidden).toBe(false),
    );
    const menu = container.querySelector<HTMLElement>(".gd-quicky .play-launch-menu")!;
    expect(menu.textContent).toContain("ELDEN RING: Shadow of the Erdtree");
    expect(menu.textContent).toContain("ELDEN RING NIGHTREIGN");
    expect(menu.textContent).not.toContain("Popular Repacks");
    expect(menu.textContent).not.toContain("Top 50");
    expect(quiky.installs).toEqual([]);

    container.querySelector<HTMLButtonElement>("[data-store-choice='elden-ring']")?.click();
    await vi.waitFor(() => expect(quiky.installs).toEqual(["elden-ring"]));

    // Picking a FitGirl repack whose title differs from the Store's short title
    // must immediately turn the button into the live progress bar and accept ticks.
    await vi.waitFor(() =>
      expect(container.querySelector<HTMLButtonElement>(".gd-quicky-install[data-slug='elden-ring']")).not.toBeNull(),
    );
    quiky.emit({
      slug: "elden-ring",
      title: shadow.title,
      gameId: detail.id,
      phase: "downloading",
      percent: 38,
      message: "Downloading 18.6 GB of 49.0 GB",
      installPath: null,
    });
    const progressButton = container.querySelector<HTMLButtonElement>(
      ".gd-quicky-install[data-slug='elden-ring']",
    )!;
    expect(progressButton.textContent).toContain("Downloading 38%");
    expect(progressButton.querySelector<HTMLElement>(".gd-quicky-install__fill")?.style.width).toBe("38%");
    expect(progressButton.title).toBe("Downloading 18.6 GB of 49.0 GB");

    // Clicking the active progress button cancels the download rather than searching again.
    progressButton.click();
    await vi.waitFor(() => expect(quiky.cancels).toEqual(["elden-ring"]));
  });

  it("reports already-installed hits instead of claiming no repack matched, and labels cached choices", async () => {
    const installedHit: QuikyTitle = {
      slug: "sekiro-shadows-die-twice",
      title: "Sekiro: Shadows Die Twice – GOTY",
      matchTitles: [],
      downloadBytes: 1,
      source: "fitgirl",
      installed: true,
      cached: false,
      installPath: "/Games/Sekiro",
    };
    const quikyInstalled = fakeQuiky([], { searchable: true, hits: [installedHit] });
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.title = "Sekiro: Shadows Die Twice";
    await mountWith(detail, {}, { quiky: quikyInstalled.client });

    container.querySelector<HTMLButtonElement>("[data-quicky-mode='search']")?.click();
    await vi.waitFor(() =>
      expect(container.querySelector(".gd-status")?.textContent).toContain("Already installed"),
    );

    const cachedHit: QuikyTitle = {
      ...installedHit,
      installed: false,
      cached: true,
      installPath: null,
    };
    const quikyCached = fakeQuiky([], { searchable: true, hits: [cachedHit] });
    await mountWith(detail, {}, { quiky: quikyCached.client });

    container.querySelector<HTMLButtonElement>("[data-quicky-mode='search']")?.click();
    await vi.waitFor(() =>
      expect(container.querySelector<HTMLElement>(".gd-quicky .play-launch-menu")?.hidden).toBe(false),
    );
    expect(container.querySelector(".gd-quicky .play-launch-menu")?.textContent).toContain(
      "Repack ready to unpack",
    );
  });

  it("rebinds to an in-flight Quicky install when reopening a game page mid-download", async () => {
    const shadow: QuikyTitle = {
      slug: "elden-ring",
      title: "ELDEN RING: Shadow of the Erdtree Deluxe Edition",
      matchTitles: [],
      downloadBytes: 0,
      source: "fitgirl",
      installed: false,
      installPath: null,
    };
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.title = "Elden Ring";
    const quiky = fakeQuiky([shadow], {
      searchable: true,
      active: [
        {
          slug: "elden-ring",
          title: shadow.title,
          gameId: detail.id,
          phase: "downloading",
          percent: 64,
          message: "Downloading 31.4 GB of 49.0 GB",
          installPath: null,
        },
      ],
    });
    await mountWith(detail, {}, { quiky: quiky.client });

    await vi.waitFor(() => {
      const button = container.querySelector<HTMLButtonElement>(
        ".gd-quicky-install[data-slug='elden-ring']",
      );
      expect(button?.textContent).toContain("Downloading 64%");
      expect(button?.querySelector<HTMLElement>(".gd-quicky-install__fill")?.style.width).toBe("64%");
    });
  });

  it("offers no Quicky search where the host cannot run one", async () => {
    const quiky = fakeQuiky([], { searchable: false });
    await mountWith(
      storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]),
      {},
      { quiky: quiky.client },
    );

    expect(container.querySelector("[data-quicky-mode='search']")).toBeNull();
  });

  it("places every buy, install, favourite and more pill directly in the actions row", async () => {
    const quiky = fakeQuiky([repack]);
    await mountWith(
      storeDetail([
        storeOffer("offer_steam", "steam", "Steam", 2_999),
        storeOffer("offer_gog", "gog", "GOG", 1_999),
      ]),
      {},
      { quiky: quiky.client },
    );

    const actions = container.querySelector(".gd-hero__actions");
    expect(actions).not.toBeNull();
    // Offers are not isolated in a full-width `.gd-offers` sub-grid: every pill
    // shares one left-aligned wrapping flex row with Quicky, Favourite and More.
    expect(container.querySelector(".gd-offers")).toBeNull();
    const direct = [...(actions?.children ?? [])].map((child) =>
      child.matches(".gd-offer")
        ? `offer:${(child as HTMLElement).dataset.provider}`
        : child.matches(".gd-quicky-install")
          ? "quicky"
          : child.matches(".gd-wishlist")
            ? "favourite"
            : child.matches(".gd-more-wrap")
              ? "more"
              : child.className,
    );
    expect(direct).toEqual(["offer:gog", "offer:steam", "quicky", "favourite", "more"]);
  });

  it("shows AppleGamingWiki compatibility with the remembered machine inside Game info", async () => {
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    detail.compatibility = {
      rating: "perfect",
      method: "crossover",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
      matchedReport: {
        device: "MacBook Pro M4 Pro 24GB",
        framerate: "60 FPS",
      },
    };
    await mountWith(detail);

    const infoPanel = container.querySelector(".gd-info");
    const pill = infoPanel?.querySelector<HTMLElement>(".gd-compat-pill");
    const meta = infoPanel?.querySelector<HTMLElement>(".gd-compat-meta");
    expect(pill?.textContent).toBe("Perfect · CrossOver");
    expect(pill?.dataset.compatRating).toBe("perfect");
    expect(meta?.textContent).toBe("60 FPS (MacBook Pro M4 Pro 24GB) · AppleGamingWiki");
  });

  it("enriches Game info with compatibility asynchronously when not pre-cached", async () => {
    const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
    await mountWith(detail, {
      getCompatibility: async () => ({
        rating: "playable",
        method: "rosetta-2",
        source: "apple-gaming-wiki",
        sourceLabel: "AppleGamingWiki",
        machineLabel: "Apple M2 · 16 GB",
      }),
    });

    await vi.waitFor(() => {
      const pill = container.querySelector<HTMLElement>(".gd-info .gd-compat-pill");
      expect(pill?.textContent).toBe("Playable · Rosetta 2");
    });
    expect(container.querySelector(".gd-info .gd-compat-meta")?.textContent).toBe(
      "Apple M2 · 16 GB · AppleGamingWiki",
    );
  });

  it("shows one pill per Switch emulator in Game info when multiple emulators report compatibility", async () => {
    const detail = storeDetail([]);
    detail.availablePlatforms = ["switch"];
    detail.compatibility = {
      rating: "perfect",
      method: "nxnative",
      source: "switch-emulators",
      sourceLabel: "nxnative · Ryubing · Citron",
      machineLabel: "Apple M4 Pro · 24 GB",
      methods: [
        { method: "nxnative", rating: "perfect" },
        { method: "citron", rating: "perfect" },
        { method: "ryujinx", rating: "runs" },
      ],
      matchedReport: {
        device: "Mac",
        method: "nxnative",
        framerate: "60 fps",
      },
    };
    await mountWith(detail);

    const pills = Array.from(
      container.querySelectorAll<HTMLElement>(".gd-info .gd-compat-pill"),
    );
    expect(pills.map((el) => el.textContent)).toEqual([
      "Perfect · nxnative",
      "Perfect · Citron",
      "Runs · Ryujinx",
    ]);
    expect(pills.map((el) => el.dataset.compatMethod)).toEqual([
      "nxnative",
      "citron",
      "ryujinx",
    ]);
    expect(container.querySelector(".gd-info .gd-compat-meta")?.textContent).toBe(
      "60 fps (Mac) · Apple M4 Pro · 24 GB",
    );
  });

  it("grows the notice out of the card when the game cannot be loaded", async () => {
    const stub = stubOpenAnimation();
    try {
      rememberOpenOrigin({ gameId: GAME_ID, left: 100, top: 50, width: 250, height: 140 });
      await mountWith(storeDetail([]), {
        getDetail: async () => {
          throw new Error("The store did not answer.");
        },
      });

      expect(container.querySelector(".gd-notice")).not.toBeNull();
      expect(stub.animate).toHaveBeenCalledTimes(1);
      const frames = stub.animate.mock.calls[0]?.[0] as Array<{ transform: string }> | undefined;
      expect(frames?.[0]?.transform).toBe("translate(-275px, -130px) scale(0.25)");
    } finally {
      stub.restore();
    }
  });

  it("keeps the card's origin through a slow load, and grows the hero when it lands", async () => {
    const stub = stubOpenAnimation();
    try {
      const detail = storeDetail([storeOffer("offer_steam", "steam", "Steam", 2_999)]);
      let land!: (value: typeof detail) => void;
      rememberOpenOrigin({ gameId: GAME_ID, left: 100, top: 50, width: 250, height: 140 });
      await mountWith(detail, {
        getDetail: () =>
          new Promise((resolve) => {
            land = resolve;
          }),
      });

      expect(container.querySelector(".gd-skeleton")).not.toBeNull();
      expect(stub.animate).not.toHaveBeenCalled();

      land(detail);
      await flush();
      expect(container.querySelector(".gd-hero")).not.toBeNull();
      expect(stub.animate).toHaveBeenCalledTimes(1);
    } finally {
      stub.restore();
    }
  });
});
