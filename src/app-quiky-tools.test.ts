import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppRoute } from "./contracts";
import type { AppPage } from "./page-lifecycle";
import { mountApp } from "./app";

/**
 * Settings › Plugins › Quiky: missing host tools show a same-row Install button
 * that invokes `install_quiky_tool` and flips the row and plugin status to ready.
 */
const tauri = vi.hoisted(() => ({
  invoke: vi.fn<(command: string, args?: Record<string, unknown>) => Promise<unknown>>(),
  listeners: new Map<string, Array<(event: { payload: unknown }) => void>>(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, handler: (payload: { payload: unknown }) => void) => {
    const list = tauri.listeners.get(event) ?? [];
    list.push(handler);
    tauri.listeners.set(event, list);
    return Promise.resolve(() => {
      const current = tauri.listeners.get(event) ?? [];
      tauri.listeners.set(
        event,
        current.filter((item) => item !== handler),
      );
    });
  },
}));
vi.mock("@tauri-apps/api/app", () => ({
  getVersion: () => Promise.resolve("0.4.4"),
  getTauriVersion: () => Promise.resolve("2.11.5"),
}));
vi.mock("@tauri-apps/api/path", () => ({
  appCacheDir: () => Promise.resolve("/cache"),
  join: (...parts: string[]) => Promise.resolve(parts.join("/")),
}));
vi.mock("@tauri-apps/plugin-updater", () => ({ check: () => Promise.resolve(null) }));

function stubPage(): AppPage {
  return {
    mount() {},
    activate(_activation: { route: AppRoute }) {},
    deactivate() {
      return null;
    },
  };
}

async function settle(): Promise<void> {
  for (let index = 0; index < 6; index += 1) {
    await new Promise((resolve) => setTimeout(resolve, 0));
  }
}

let detachShell: (() => void) | null = null;
let root: HTMLElement;

beforeEach(() => {
  window.location.hash = "";
  window.matchMedia ??= (() => ({ matches: false })) as unknown as typeof window.matchMedia;
  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  tauri.invoke.mockReset();
  tauri.listeners.clear();
});

afterEach(() => {
  detachShell?.();
  detachShell = null;
  delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  window.location.hash = "";
});

describe("Settings › Plugins › Quiky tools", () => {
  it("installs innoextract from the same row and flips the plugin status to Working", async () => {
    tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_platform_features") return {};
      if (command === "get_plugin_catalog" || command === "refresh_plugin_registry") {
        return {
          installed: [
            {
              id: "com.orivo.quiky",
              name: "Quiky",
              version: "0.2.1",
              state: "ready",
              message: "",
              trusted: false,
              extensions: ["installer"],
              removable: true,
              updateTo: null,
              rollbackTo: null,
            },
          ],
          available: [],
        };
      }
      if (command === "get_quiky_status") {
        return {
          available: true,
          searchable: true,
          pluginName: "Quiky",
          version: "0.2.1",
          message: "",
          titles: [],
          active: [],
          tools: { wine: "Whisky", aria2: true, innoextract: false },
        };
      }
      if (command === "install_quiky_tool") {
        expect(args).toEqual({ tool: "innoextract" });
        return { wine: "Whisky", aria2: true, innoextract: true };
      }
      if (command === "get_quiky_logs") {
        return ["1797459507 [extracting] mario 5% FitGirl extract: fg-01.bin"];
      }
      return undefined;
    });

    document.body.replaceChildren();
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage(), gameDetailPage: stubPage() });
    window.location.hash = "#/settings/plugins";
    await settle();

    // Open Quiky's detail panel.
    const quikyCard = root.querySelector<HTMLButtonElement>('[data-plugin-open="plugin:com.orivo.quiky"]');
    expect(quikyCard).not.toBeNull();
    quikyCard!.click();
    await settle();

    const logBody = root.querySelector<HTMLElement>(".quiky-logs__body");
    expect(logBody).not.toBeNull();
    expect(logBody!.textContent).toContain("FitGirl extract: fg-01.bin");

    // Live log event updates the panel immediately in place.
    for (const handler of tauri.listeners.get("quiky-install-log") ?? []) {
      handler({ payload: "1797459582 [extracting] mario 20% FitGirl extract: fg-02.bin" });
    }
    expect(root.querySelector<HTMLElement>(".quiky-logs__body")?.textContent).toContain(
      "FitGirl extract: fg-02.bin",
    );

    const installBtn = root.querySelector<HTMLButtonElement>('[data-plugin-install-tool="innoextract"]');
    expect(installBtn).not.toBeNull();
    expect(installBtn!.textContent).toBe("Install");
    expect(installBtn!.closest(".plugin-fact")?.textContent).toContain("innoextract");
    expect(root.querySelector("#plugin-managed-panel")?.textContent).toContain("Missing tools");

    installBtn!.click();
    await settle();

    expect(tauri.invoke).toHaveBeenCalledWith("install_quiky_tool", { tool: "innoextract" });
    expect(root.querySelector('[data-plugin-install-tool="innoextract"]')).toBeNull();
    expect(root.querySelector("#plugin-managed-panel")?.textContent).toContain("Working");
    expect(root.querySelector("#plugin-managed-panel")?.textContent).not.toContain("Missing tools");
  });

  it("hides macOS-only tools on Windows and installs aria2 to reach Working", async () => {
    tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_platform_features") return {};
      if (command === "get_plugin_catalog" || command === "refresh_plugin_registry") {
        return {
          installed: [
            {
              id: "com.orivo.quiky",
              name: "Quiky",
              version: "0.2.1",
              state: "ready",
              message: "",
              trusted: false,
              extensions: ["installer"],
              removable: true,
              updateTo: null,
              rollbackTo: null,
            },
          ],
          available: [],
        };
      }
      if (command === "get_quiky_status") {
        return {
          available: true,
          searchable: true,
          pluginName: "Quiky",
          version: "0.2.1",
          message: "",
          titles: [],
          active: [],
          tools: {
            wine: null,
            aria2: false,
            innoextract: false,
            wineRequired: false,
            innoextractRequired: false,
          },
        };
      }
      if (command === "install_quiky_tool") {
        expect(args).toEqual({ tool: "aria2" });
        return {
          wine: null,
          aria2: true,
          innoextract: false,
          wineRequired: false,
          innoextractRequired: false,
        };
      }
      if (command === "get_quiky_logs") return [];
      return undefined;
    });

    document.body.replaceChildren();
    root = document.createElement("div");
    document.body.append(root);
    detachShell = mountApp(root, { storePage: stubPage(), gameDetailPage: stubPage() });
    window.location.hash = "#/settings/plugins";
    await settle();

    const quikyCard = root.querySelector<HTMLButtonElement>('[data-plugin-open="plugin:com.orivo.quiky"]');
    expect(quikyCard).not.toBeNull();
    quikyCard!.click();
    await settle();

    const panelText = root.querySelector("#plugin-managed-panel")?.textContent ?? "";
    expect(panelText).not.toContain("innoextract");
    expect(panelText).not.toContain("Wine / Whisky");
    expect(panelText).toContain("aria2");
    expect(panelText).toContain("Missing tools");

    const installBtn = root.querySelector<HTMLButtonElement>('[data-plugin-install-tool="aria2"]');
    expect(installBtn).not.toBeNull();
    installBtn!.click();
    await settle();

    expect(tauri.invoke).toHaveBeenCalledWith("install_quiky_tool", { tool: "aria2" });
    expect(root.querySelector('[data-plugin-install-tool="aria2"]')).toBeNull();
    expect(root.querySelector("#plugin-managed-panel")?.textContent).toContain("Working");
    expect(root.querySelector("#plugin-managed-panel")?.textContent).not.toContain("Missing tools");
  });
});
