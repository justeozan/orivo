import { afterEach, describe, expect, it, vi } from "vitest";
import type { GameCompatibility } from "./contracts";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import {
  fetchGamesCompatibility,
  formatCompatibilityBadge,
  formatCompatibilityMeta,
  formatCompatibilityTooltip,
  normalizeGameCompatibility,
} from "./compatibility";

const mockedInvoke = vi.mocked(invoke);

afterEach(() => {
  mockedInvoke.mockReset();
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
});

describe("compatibility formatting", () => {
  it("formats perfect native builds as Native and translation layers with rating + method", () => {
    const nativePerfect: GameCompatibility = {
      rating: "perfect",
      method: "native",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
    };
    expect(formatCompatibilityBadge(nativePerfect)).toBe("Native");

    const crossoverPerfect: GameCompatibility = {
      rating: "perfect",
      method: "crossover",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
    };
    expect(formatCompatibilityBadge(crossoverPerfect)).toBe("Perfect · CrossOver");

    const rosettaPlayable: GameCompatibility = {
      rating: "playable",
      method: "rosetta-2",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M2 · 16 GB",
    };
    expect(formatCompatibilityBadge(rosettaPlayable)).toBe("Playable · Rosetta 2");

    const unplayable: GameCompatibility = {
      rating: "unplayable",
      method: "crossover",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
    };
    expect(formatCompatibilityBadge(unplayable)).toBe("Unplayable");
  });

  it("formats concise Game info meta and full tooltip with matched device report", () => {
    const compat: GameCompatibility = {
      rating: "perfect",
      method: "native",
      source: "apple-gaming-wiki",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
      methods: [
        { method: "native", rating: "perfect" },
        { method: "crossover", rating: "playable" },
      ],
      matchedReport: {
        device: "MacBook Pro M4 Pro 24GB",
        framerate: "69 FPS",
        resolution: "2304x1296",
        settings: "High",
      },
    };
    expect(formatCompatibilityMeta(compat)).toBe(
      "69 FPS (MacBook Pro M4 Pro 24GB) · AppleGamingWiki",
    );
    expect(formatCompatibilityTooltip(compat)).toContain("Apple M4 Pro · 24 GB");
    expect(formatCompatibilityTooltip(compat)).toContain("69 FPS, 2304x1296, High");
    expect(formatCompatibilityTooltip(compat)).toContain("CrossOver: Playable");
    expect(formatCompatibilityTooltip(compat)).toContain("AppleGamingWiki");
  });

  it("rejects malformed IPC compatibility payloads", () => {
    expect(normalizeGameCompatibility(null)).toBeNull();
    expect(normalizeGameCompatibility({ rating: "godlike", method: "native" })).toBeNull();
    expect(
      normalizeGameCompatibility({
        rating: "playable",
        method: "wine",
        source: "apple-gaming-wiki",
        sourceLabel: "AppleGamingWiki",
        machineLabel: "Apple M4 Pro · 24 GB",
      }),
    ).toMatchObject({
      rating: "playable",
      method: "wine",
      sourceLabel: "AppleGamingWiki",
      machineLabel: "Apple M4 Pro · 24 GB",
    });
  });

  it("invokes fetch_game_compatibility on the Tauri host", async () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    mockedInvoke.mockResolvedValueOnce({
      "steam:1091500": {
        rating: "perfect",
        method: "native",
        source: "apple-gaming-wiki",
        sourceLabel: "AppleGamingWiki",
        machineLabel: "Apple M4 Pro · 24 GB",
      },
    });

    const results = await fetchGamesCompatibility([
      { id: "steam:1091500", title: "Cyberpunk 2077", supportedPlatforms: ["windows", "macos"] },
    ]);
    expect(mockedInvoke).toHaveBeenCalledWith("fetch_game_compatibility", {
      games: [
        {
          id: "steam:1091500",
          title: "Cyberpunk 2077",
          supportedPlatforms: ["windows", "macos"],
        },
      ],
    });
    expect(results["steam:1091500"]?.rating).toBe("perfect");
    expect(results["steam:1091500"]?.machineLabel).toBe("Apple M4 Pro · 24 GB");
  });

  it("normalizes and formats Switch emulator compatibility payloads and forwards availablePlatforms", async () => {
    const parsed = normalizeGameCompatibility({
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
    });
    expect(parsed).not.toBeNull();
    expect(formatCompatibilityBadge(parsed!)).toBe("Perfect · nxnative");
    expect(formatCompatibilityMeta(parsed!)).toBe("60 fps (Mac) · Apple M4 Pro · 24 GB");
    expect(formatCompatibilityTooltip(parsed!)).toContain("Citron: Perfect, Ryujinx: Runs");

    expect(
      formatCompatibilityBadge({
        rating: "unplayable",
        method: "ryujinx",
        source: "switch-emulators",
        sourceLabel: "Ryubing",
        machineLabel: "Apple M4 Pro · 24 GB",
      }),
    ).toBe("Unplayable · Ryujinx");

    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
    mockedInvoke.mockResolvedValueOnce({});
    await fetchGamesCompatibility([
      {
        id: "store:zelda-tears-of-the-kingdom",
        title: "The Legend of Zelda: Tears of the Kingdom",
        supportedPlatforms: [],
        availablePlatforms: ["switch"],
      },
    ]);
    expect(mockedInvoke).toHaveBeenCalledWith("fetch_game_compatibility", {
      games: [
        {
          id: "store:zelda-tears-of-the-kingdom",
          title: "The Legend of Zelda: Tears of the Kingdom",
          supportedPlatforms: [],
          availablePlatforms: ["switch"],
        },
      ],
    });
  });
});
