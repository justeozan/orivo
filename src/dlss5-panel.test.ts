import { describe, expect, it, vi } from "vitest";
import {
  applySetupEvent,
  dlss5HeightLabel,
  IDLE_SETUP_LOG,
  MAX_SETUP_LINES,
  missingDlss5Checks,
  mountDlss5Panel,
  type Dlss5Status,
} from "./dlss5-panel";
import { dlss5CardStatus } from "./plugins-model";
import { pluginCategory } from "./plugin-cards";

function sampleStatus(overrides: Partial<Dlss5Status> = {}): Dlss5Status {
  return {
    supported: true,
    checkout: "dlss5-metal",
    checks: [
      { id: "apple-silicon", state: "ok", found: "Apple M4 Pro" },
      { id: "macos", state: "ok", found: "27.2.1" },
      { id: "xcode", state: "ok", found: "27.2" },
      { id: "build-tools", state: "ok", found: "cmake, ninja, uv" },
      { id: "checkout", state: "ok", found: "dlss5-metal" },
      { id: "model", state: "ok", found: "NeuralRendering-Small" },
      { id: "overlay", state: "ok", found: "NROverlay.app" },
    ],
    ready: true,
    settingUp: false,
    running: false,
    activeGameId: null,
    activeApp: null,
    chipName: "Apple M4 Pro",
    hasNeuralAccelerators: false,
    config: {
      internalHeight: 720,
      style: "standard",
      strength: "1",
      approximate: false,
      nrRate: 6,
      faceProtection: true,
      hudProtection: false,
    },
    games: [
      {
        gameId: "epic:Boga",
        title: "Death Stranding",
        enabled: true,
        targetApp: "DeathStranding.exe",
      },
    ],
    ...overrides,
  };
}

describe("dlss5 pure helpers", () => {
  it("classifies dlss5 under visuals", () => {
    expect(pluginCategory("dlss5", "DLSS 5 Neural Rendering")).toBe("visuals");
  });

  it("caps setup log lines and records completion", () => {
    let log = applySetupEvent(IDLE_SETUP_LOG, { type: "started" });
    for (let i = 0; i < MAX_SETUP_LINES + 25; i++) {
      log = applySetupEvent(log, { type: "line", line: `line-${i}` });
    }
    expect(log.lines).toHaveLength(MAX_SETUP_LINES);
    expect(log.lines[0]).toBe("line-25");
    log = applySetupEvent(log, { type: "finished", ok: true, message: null });
    expect(log.running).toBe(false);
    expect(log.ok).toBe(true);
  });

  it("formats internal heights and card statuses", () => {
    expect(dlss5HeightLabel(720)).toBe("720p");
    expect(dlss5HeightLabel(0)).toBe("Native");

    const ready = sampleStatus();
    expect(missingDlss5Checks(ready)).toHaveLength(0);
    expect(dlss5CardStatus(ready)?.tone).toBe("ok");

    const running = sampleStatus({ running: true, activeApp: "DeathStranding.exe" });
    expect(dlss5CardStatus(running)?.text).toBe("Active");

    const missing = sampleStatus({
      ready: false,
      checks: [
        { id: "apple-silicon", state: "ok", found: "Apple M4 Pro" },
        { id: "model", state: "missing", found: null },
        { id: "overlay", state: "missing", found: null },
      ],
    });
    expect(missingDlss5Checks(missing)).toHaveLength(2);
    expect(dlss5CardStatus(missing)?.tone).toBe("warn");
  });
});

describe("mountDlss5Panel", () => {
  it("renders Death Stranding and invokes start/toggle commands", async () => {
    const shell = document.createElement("section");
    shell.className = "plugin-detail";
    const actions = document.createElement("div");
    actions.className = "plugin-detail__actions";
    const body = document.createElement("div");
    shell.append(actions, body);

    const status = sampleStatus();
    const invoke = vi.fn(async (command: string) => {
      if (command === "dlss5_status") return status;
      if (command === "dlss5_start_overlay") return "DeathStranding.exe";
      return null;
    });
    const listen = vi.fn(async () => () => {});
    const toast = vi.fn();
    const removed = vi.fn();

    const panel = mountDlss5Panel(body, {
      invoke: invoke as <T>(command: string, args?: Record<string, unknown>) => Promise<T>,
      listen,
      toast,
      removed,
    });
    panel.open();
    await vi.waitFor(() => {
      expect(body.querySelector("[data-dlss5-game='epic:Boga']")).not.toBeNull();
    });

    expect(body.textContent).toContain("Apple M4 Pro · M5 recommended");

    const row = body.querySelector<HTMLElement>("[data-dlss5-game='epic:Boga']")!;
    const buttons = row.querySelectorAll("button");
    expect(buttons).toHaveLength(2);
    buttons[1].click();
    await vi.waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("dlss5_start_overlay", { gameId: "epic:Boga" });
    });
  });
});
