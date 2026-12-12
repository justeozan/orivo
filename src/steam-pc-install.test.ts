import { describe, expect, it, vi } from "vitest";
import {
  fillSteamPcInstallMenu,
  readSteamPcInstallProgress,
  readSteamPcRunnerStatus,
} from "./steam-pc-install";

describe("Steam PC install menu on macOS", () => {
  it("normalises runner status and defaults unknown payloads to unavailable", () => {
    expect(readSteamPcRunnerStatus({ state: "ready", ready: true })).toEqual({
      state: "ready",
      ready: true,
    });
    expect(readSteamPcRunnerStatus({ state: "whisky-missing", ready: true })).toEqual({
      state: "whisky-missing",
      ready: false,
    });
    expect(readSteamPcRunnerStatus({ state: "bogus" })).toEqual({
      state: "unavailable",
      ready: false,
    });
    expect(readSteamPcRunnerStatus(null)).toEqual({
      state: "unavailable",
      ready: false,
    });
  });

  it("normalises live download progress and clamps percentage bounds", () => {
    expect(
      readSteamPcInstallProgress({
        state: "installing",
        percent: 42.6,
        installedBytes: 1000,
        totalBytes: 2500,
      }),
    ).toEqual({
      state: "installing",
      percent: 43,
      installedBytes: 1000,
      totalBytes: 2500,
    });
    expect(readSteamPcInstallProgress({ state: "installing", percent: 150 })).toEqual({
      state: "installing",
      percent: 100,
      installedBytes: 0,
      totalBytes: 0,
    });
    expect(readSteamPcInstallProgress(null)).toEqual({
      state: "not-installed",
      percent: 0,
      installedBytes: 0,
      totalBytes: 0,
    });
  });

  it("enables the PC version row when Whisky is ready and disables it when missing", () => {
    const menu = document.createElement("div");
    const onPick = vi.fn();

    fillSteamPcInstallMenu(menu, { state: "ready", ready: true }, onPick);
    const readyRow = menu.querySelector<HTMLButtonElement>("[data-steam-pc-option='default']")!;
    expect(readyRow.disabled).toBe(false);
    readyRow.click();
    expect(onPick).toHaveBeenCalledTimes(1);

    fillSteamPcInstallMenu(menu, { state: "whisky-missing", ready: false }, onPick);
    const missingRow = menu.querySelector<HTMLButtonElement>("[data-steam-pc-option='default']")!;
    expect(missingRow.disabled).toBe(true);
    expect(missingRow.querySelector("[data-steam-pc-status='whisky-missing']")).not.toBeNull();
  });
});
