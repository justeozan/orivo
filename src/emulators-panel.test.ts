import { describe, expect, it, vi } from "vitest";
import {
  applyInstallMessage,
  customCardLine,
  dolphinCardStatus,
  installPill,
  mountEmulatorPanels,
  needsConfirmation,
  readyPill,
  switchCardLine,
  switchCardStatus,
  type EmulatorsView,
  type InstallState,
} from "./emulators-panel";
import { optionLabel, renderGameEmulator, type GameEmulatorView } from "./game-emulator";

const view = (overrides: Partial<EmulatorsView> = {}): EmulatorsView => ({
  supported: true,
  switchEmulator: "lichii",
  managed: [
    { id: "lichii", label: "Lichii", ready: true, version: "build-457", folder: "lichii", installable: true },
    { id: "fritchii", label: "Fritchii", ready: false, version: null, folder: null, installable: true },
    { id: "dolphin", label: "Dolphin", ready: false, version: null, folder: null, installable: true },
  ],
  custom: [],
  installing: null,
  ...overrides,
});

describe("installs", () => {
  it("follow a download to its end, and keep a failure on its line", () => {
    let installs: Record<string, InstallState> = {};
    installs = applyInstallMessage(installs, { type: "started", id: "dolphin" });
    expect(installs.dolphin.phase).toBe("downloading");
    installs = applyInstallMessage(installs, { type: "progress", id: "dolphin", received: 50, total: 200 });
    expect(installPill(installs.dolphin)).toBe("25%");
    installs = applyInstallMessage(installs, { type: "unpacking", id: "dolphin" });
    expect(installs.dolphin.phase).toBe("unpacking");
    installs = applyInstallMessage(installs, { type: "finished", id: "dolphin", ok: true, message: null, version: "2609b" });
    expect(installs.dolphin).toBeUndefined();

    installs = applyInstallMessage(installs, { type: "started", id: "lichii" });
    installs = applyInstallMessage(installs, { type: "finished", id: "lichii", ok: false, message: "GitHub could not be reached", version: null });
    expect(installs.lichii).toMatchObject({ phase: "failed", message: "GitHub could not be reached" });
  });

  it("show megabytes when the size is not known", () => {
    expect(installPill({ phase: "downloading", received: 10 * 1_048_576, total: null, message: null })).toBe("10 MB");
  });

  it("ask first only for the Switch emulators", () => {
    expect(needsConfirmation("lichii")).toBe(true);
    expect(needsConfirmation("fritchii")).toBe(true);
    expect(needsConfirmation("dolphin")).toBe(false);
  });
});

describe("cards", () => {
  it("say how the default Switch emulator and Dolphin stand", () => {
    expect(switchCardStatus(view())).toEqual({ text: "Ready", tone: "ok" });
    expect(switchCardLine(view())).toBe("Lichii · build-457");
    expect(switchCardStatus(view({ switchEmulator: "fritchii" }))?.tone).toBe("muted");
    expect(dolphinCardStatus(view())?.text).toBe("Missing");
    expect(readyPill(view().managed[0])).toBe("build-457");
    expect(customCardLine(view())).toBe("None yet");
    expect(customCardLine(view({ custom: [{ id: "a", name: "PCSX2", arguments: "", program: "pcsx2.exe", ready: true }] }))).toBe("PCSX2");
  });
});

describe("panels", () => {
  const mount = (status: EmulatorsView, invoke = vi.fn()) => {
    document.body.innerHTML = `
      <section class="plugin-detail"><div class="plugin-detail__actions"></div><div id="s"></div></section>
      <section class="plugin-detail"><div class="plugin-detail__actions"></div><div id="d"></div></section>
      <section class="plugin-detail"><div class="plugin-detail__actions"></div><div id="c"></div></section>`;
    invoke.mockImplementation(async (command: string) => (command === "emulators_status" ? status : true));
    const panels = mountEmulatorPanels(
      {
        switchBody: document.querySelector<HTMLElement>("#s")!,
        dolphinBody: document.querySelector<HTMLElement>("#d")!,
        customBody: document.querySelector<HTMLElement>("#c")!,
      },
      { invoke, listen: async () => undefined, toast: vi.fn(), libraryChanged: vi.fn(), statusChanged: vi.fn() },
    );
    return { panels, invoke };
  };

  it("install Lichii only after the host's question, with the words in the player's language", async () => {
    const { panels, invoke } = mount(view());
    await panels.refresh();
    const row = document.querySelector<HTMLElement>('[data-emulator="fritchii"]')!;
    row.querySelector<HTMLButtonElement>(".plugin-install-button")!.click();
    expect(invoke).toHaveBeenCalledWith(
      "emulators_install",
      expect.objectContaining({ id: "fritchii", confirmTitle: "Install Fritchii?", confirmBody: expect.stringContaining("Nintendo") }),
    );
  });

  it("install Dolphin in one press", async () => {
    const { panels, invoke } = mount(view());
    await panels.refresh();
    document.querySelector<HTMLElement>('[data-emulator="dolphin"] .plugin-install-button')!.click();
    expect(invoke).toHaveBeenCalledWith("emulators_install", { id: "dolphin" });
  });

  it("draw nothing where the host does not run emulators", async () => {
    const { panels } = mount(view({ supported: false }));
    await panels.refresh();
    expect(document.querySelector("[data-emulator]")).toBeNull();
  });
});

describe("a game's emulator", () => {
  const game: GameEmulatorView = {
    choice: "auto",
    resolved: "Fritchii",
    missing: null,
    rom: "oot.nup",
    romPicked: false,
    options: [
      { id: "auto", label: "" },
      { id: "bundled", label: "Fritchii" },
      { id: "lichii", label: "Lichii" },
      { id: "none", label: "" },
    ],
  };

  it("names what Automatic picks", () => {
    expect(optionLabel(game.options[0], game)).toBe("Automatic · Fritchii");
    expect(optionLabel(game.options[1], game)).toBe("Included · Fritchii");
    expect(optionLabel(game.options[3], game)).toBe("None");
  });

  it("sends the chosen id and redraws with the answer", async () => {
    const slot = document.createElement("section");
    document.body.replaceChildren(slot);
    const set = vi.fn(async () => ({ ...game, choice: "lichii", resolved: "Lichii" }));
    renderGameEmulator(slot, "oot", game, { get: vi.fn(), set, chooseRom: vi.fn() }, vi.fn());
    const select = slot.querySelector("select")!;
    select.value = "lichii";
    select.dispatchEvent(new Event("change"));
    expect(set).toHaveBeenCalledWith("oot", "lichii");
    await Promise.resolve();
    await Promise.resolve();
    expect(slot.querySelector("select")!.value).toBe("lichii");
  });
});
