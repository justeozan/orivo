import { afterEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));

import {
  createEpicPcInstallClient,
  fillEpicPcInstallMenu,
  readEpicPcRunnerStatus,
} from "./epic-pc-install";
import { currentLanguage, setLanguage } from "./i18n";

describe("epic PC install menu (macOS)", () => {
  const initialLang = currentLanguage();
  afterEach(() => {
    setLanguage(initialLang);
    tauri.invoke.mockReset();
  });

  it("reads closed runner status responses and falls back to unavailable on malformed input", () => {
    expect(readEpicPcRunnerStatus({ state: "ready", ready: true })).toEqual({
      state: "ready",
      ready: true,
    });
    expect(readEpicPcRunnerStatus({ state: "whisky-missing", ready: false })).toEqual({
      state: "whisky-missing",
      ready: false,
    });
    expect(readEpicPcRunnerStatus({ state: "whisky-missing", ready: true })).toEqual({
      state: "whisky-missing",
      ready: false,
    });
    expect(readEpicPcRunnerStatus({ state: "unknown", ready: true })).toEqual({
      state: "unavailable",
      ready: false,
    });
    expect(readEpicPcRunnerStatus(null)).toEqual({
      state: "unavailable",
      ready: false,
    });
  });

  it("calls the host commands by opaque game id only", async () => {
    tauri.invoke.mockResolvedValueOnce({ state: "ready", ready: true });
    tauri.invoke.mockResolvedValueOnce({ status: "Downloading", handoff: null });
    const client = createEpicPcInstallClient();
    await expect(client.status()).resolves.toEqual({ state: "ready", ready: true });
    await client.install("epic:DeathStranding", true);
    expect(tauri.invoke.mock.calls).toEqual([
      ["get_epic_pc_runner_status"],
      ["install_epic_pc_game", { gameId: "epic:DeathStranding", chooseFolder: true }],
    ]);
  });

  it("renders a PC version row with a Ready pill when Whisky is installed", () => {
    setLanguage("en");
    const menu = document.createElement("div");
    const pick = vi.fn();
    fillEpicPcInstallMenu(menu, { state: "ready", ready: true }, pick);

    const rows = menu.querySelectorAll<HTMLButtonElement>("button[role='menuitem']");
    expect(rows).toHaveLength(2);
    expect(rows[0].disabled).toBe(false);
    expect(rows[0].querySelector(".play-launch-option__label")?.textContent).toBe("PC version");
    expect(rows[0].querySelector(".play-launch-option__detail")?.textContent).toBe("Whisky · D3DMetal");
    const pill = rows[0].querySelector(".ws-pill");
    expect(pill?.textContent).toBe("Ready");
    expect(pill?.classList.contains("ws-pill--on")).toBe(true);

    rows[0].click();
    rows[1].click();
    expect(pick.mock.calls).toEqual([[false], [true]]);
  });

  it("disables the PC version row with a Whisky missing pill when Whisky is absent", () => {
    setLanguage("fr");
    const menu = document.createElement("div");
    const pick = vi.fn();
    fillEpicPcInstallMenu(menu, { state: "whisky-missing", ready: false }, pick);

    const rows = menu.querySelectorAll<HTMLButtonElement>("button[role='menuitem']");
    expect(rows).toHaveLength(1);
    expect(rows[0].disabled).toBe(true);
    expect(rows[0].querySelector(".play-launch-option__label")?.textContent).toBe("Version PC");
    const pill = rows[0].querySelector(".ws-pill");
    expect(pill?.textContent).toBe("Whisky absent");
    expect(pill?.classList.contains("ws-pill--on")).toBe(false);
    expect(rows[0].title).toBe("Installe Whisky et ses bibliothèques Wine");

    rows[0].click();
    expect(pick).not.toHaveBeenCalled();
  });
});
