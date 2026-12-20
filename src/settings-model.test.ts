import { describe, expect, it } from "vitest";
import {
  DEFAULT_PREFERENCES,
  EMPTY_WALLPAPER_CREDENTIALS,
  formatDataSize,
  hasWallpaperKey,
  normaliseDataUsage,
  normalisePreferences,
  normaliseProviderStatuses,
  providerHealthLabel,
  normaliseWallpaperCredentials,
} from "./settings-model";

describe("settings model", () => {
  it("accepts only closed preference values", () => {
    expect(
      normalisePreferences({
        startPage: "store",
        storeRegion: "fr",
        motion: "reduced",
        showShowcaseGames: true,
        debugSampleSocial: true,
      }),
    ).toEqual({
      startPage: "store",
      language: "system",
      storeRegion: "fr",
      motion: "reduced",
      // Absent from the record, so Orivo gets out of a started game's way.
      onGameStart: "step-aside",
      streamAnimation: "water",
      deckSide: "left",
      showShowcaseGames: true,
      debugSampleSocial: true,
      // Absent from the record and so false: a beta surface is opt-in, and so
      // is putting the hand-written shelf back in front of the live one.
      betaFeatures: false,
      showEditorialGames: false,
      trailerAutoplayOff: false,
      trailerMuted: false,
    });
    expect(normalisePreferences({ startPage: "downloads", storeRegion: "zz", motion: "fast" })).toEqual(
      DEFAULT_PREFERENCES,
    );
    expect(normalisePreferences({ motion: "system" })).toEqual({
      ...DEFAULT_PREFERENCES,
      motion: "system",
    });
  });

  it("animates everything unless a stored choice says otherwise", () => {
    expect(DEFAULT_PREFERENCES.motion).toBe("full");
    // No preference on file reads as the default...
    expect(normalisePreferences({}).motion).toBe("full");
    // ...but a choice already made is kept, whichever it was.
    expect(normalisePreferences({ motion: "system" }).motion).toBe("system");
    expect(normalisePreferences({ motion: "reduced" }).motion).toBe("reduced");
  });

  it("reads what Orivo does when a game starts, and nothing it does not know", () => {
    expect(DEFAULT_PREFERENCES.onGameStart).toBe("step-aside");
    expect(normalisePreferences({ onGameStart: "stay" }).onGameStart).toBe("stay");
    // The host speaks camelCase, but a snake_case record is read the same way
    // every other preference is.
    expect(normalisePreferences({ on_game_start: "stay" }).onGameStart).toBe("stay");
    expect(normalisePreferences({ onGameStart: "quit" }).onGameStart).toBe("step-aside");
  });

  it("reads the chosen stream launch animation and rejects unknown values", () => {
    expect(DEFAULT_PREFERENCES.streamAnimation).toBe("water");
    expect(normalisePreferences({ streamAnimation: "wormhole" }).streamAnimation).toBe("wormhole");
    expect(normalisePreferences({ stream_animation: "weave" }).streamAnimation).toBe("weave");
    expect(normalisePreferences({ streamAnimation: "lava" }).streamAnimation).toBe("water");
  });

  it("reads the chosen phone card stack side and rejects unknown values", () => {
    expect(DEFAULT_PREFERENCES.deckSide).toBe("left");
    expect(normalisePreferences({ deckSide: "right" }).deckSide).toBe("right");
    expect(normalisePreferences({ deck_side: "right" }).deckSide).toBe("right");
    expect(normalisePreferences({ deckSide: "center" }).deckSide).toBe("left");
  });

  it("normalises data usage without exposing paths", () => {
    expect(
      normaliseDataUsage({
        derivedCacheBytes: 2_048,
        derivedCacheEntries: 4,
        refreshedAt: "2026-08-01T08:00:00Z",
        path: "/private/cache",
      }),
    ).toEqual({
      derivedCacheBytes: 2_048,
      derivedCacheEntries: 4,
      refreshedAt: "2026-08-01T08:00:00Z",
    });
    expect(formatDataSize(2_048)).toBe("2.0 KB");
  });

  it("normalises wallpaper credentials and strips non-string values", () => {
    expect(
      normaliseWallpaperCredentials({
        igdbClientId: "twitch-client",
        igdb_client_secret: "secret",
        googleApiKey: 42,
        googleCseId: "",
        searchTermCover: '"{name}" cover',
        search_term_logo: 7,
        path: "/private/credentials",
      }),
    ).toEqual({
      ...EMPTY_WALLPAPER_CREDENTIALS,
      igdbClientId: "twitch-client",
      igdbClientSecret: "secret",
      // A term the user saved survives; a non-string one falls back to empty,
      // which means "use Orivo's default term" rather than "search for nothing".
      searchTermCover: '"{name}" cover',
      searchTermLogo: "",
    });
    expect(normaliseWallpaperCredentials(null)).toEqual(EMPTY_WALLPAPER_CREDENTIALS);
  });

  it("says 'Soon' for every feed with no data, whatever the reason", () => {
    // Two different reasons — no authorised feed configured, and no public feed
    // to configure — but the same thing to read: not yet. Neither is a fault.
    expect(providerHealthLabel("unavailable")).toBe("Soon");
    expect(providerHealthLabel("not-configured")).toBe("Soon");
    // A feed that does answer still says so.
    expect(providerHealthLabel("available")).toBe("Available");
    expect(providerHealthLabel("degraded")).toBe("Degraded");
  });

  it("deduplicates and validates provider status records", () => {
    expect(
      normaliseProviderStatuses([
        { provider: "steam", label: "Steam", health: "available", message: "Ready" },
        { provider: "steam", label: "Steam", health: "degraded", message: "Later value" },
        { provider: "unknown", health: "available" },
      ]),
    ).toEqual([
      {
        provider: "steam",
        label: "Steam",
        health: "degraded",
        message: "Later value",
        refreshedAt: null,
      },
    ]);
  });

  it("counts a wallpaper key only when a key is actually set", () => {
    expect(hasWallpaperKey(EMPTY_WALLPAPER_CREDENTIALS)).toBe(false);
    // A customised search term is tuning, not access: treating it as a key
    // would retire the offer of help before any help was given.
    expect(
      hasWallpaperKey({ ...EMPTY_WALLPAPER_CREDENTIALS, searchTermCover: '"{name}" cover' }),
    ).toBe(false);
    expect(hasWallpaperKey({ ...EMPTY_WALLPAPER_CREDENTIALS, steamgriddbApiKey: "  " })).toBe(
      false,
    );
    expect(hasWallpaperKey({ ...EMPTY_WALLPAPER_CREDENTIALS, steamgriddbApiKey: "key" })).toBe(
      true,
    );
    expect(hasWallpaperKey({ ...EMPTY_WALLPAPER_CREDENTIALS, igdbClientId: "id" })).toBe(true);
  });
});
