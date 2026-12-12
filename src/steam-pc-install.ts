/* ---------------------------------------------------------------------------
   Installing the Windows build of a Steam game on macOS (Whisky / D3DMetal).

   The WebView never sees a Wine binary path, a Whisky container, or a Steam
   session token. It asks the Rust host only for a closed runner readiness
   state and starts/tracks/removes installs by opaque catalog game id.
   --------------------------------------------------------------------------- */

import { invoke } from "./host";
import { t } from "./i18n";

export type SteamPcRunnerState = "ready" | "whisky-missing" | "unavailable";

export interface SteamPcRunnerStatus {
  state: SteamPcRunnerState;
  ready: boolean;
}

export interface SteamPcInstallProgress {
  state: "installed" | "installing" | "not-installed";
  percent: number;
  installedBytes: number;
  totalBytes: number;
}

export interface SteamPcInstallClient {
  status(): Promise<SteamPcRunnerStatus>;
  install(gameId: string): Promise<void>;
  installStatus(gameId: string): Promise<SteamPcInstallProgress>;
  uninstall(gameId: string): Promise<void>;
}

const UNAVAILABLE_STATUS: SteamPcRunnerStatus = {
  state: "unavailable",
  ready: false,
};

export function readSteamPcRunnerStatus(value: unknown): SteamPcRunnerStatus {
  if (!value || typeof value !== "object") return { ...UNAVAILABLE_STATUS };
  const raw = value as Partial<Record<keyof SteamPcRunnerStatus, unknown>>;
  if (
    raw.state !== "ready" &&
    raw.state !== "whisky-missing" &&
    raw.state !== "unavailable"
  ) {
    return { ...UNAVAILABLE_STATUS };
  }
  return {
    state: raw.state,
    ready: raw.state === "ready" && raw.ready === true,
  };
}

export function readSteamPcInstallProgress(value: unknown): SteamPcInstallProgress {
  if (!value || typeof value !== "object") {
    return { state: "not-installed", percent: 0, installedBytes: 0, totalBytes: 0 };
  }
  const raw = value as Partial<Record<keyof SteamPcInstallProgress, unknown>>;
  const state =
    raw.state === "installed" || raw.state === "installing" ? raw.state : "not-installed";
  const percent =
    typeof raw.percent === "number" && Number.isFinite(raw.percent)
      ? Math.max(0, Math.min(100, Math.round(raw.percent)))
      : 0;
  const installedBytes =
    typeof raw.installedBytes === "number" && Number.isFinite(raw.installedBytes)
      ? Math.max(0, raw.installedBytes)
      : 0;
  const totalBytes =
    typeof raw.totalBytes === "number" && Number.isFinite(raw.totalBytes)
      ? Math.max(0, raw.totalBytes)
      : 0;
  return { state, percent, installedBytes, totalBytes };
}

export function createSteamPcInstallClient(): SteamPcInstallClient {
  return {
    async status() {
      return readSteamPcRunnerStatus(await invoke<unknown>("get_steam_pc_runner_status"));
    },
    async install(gameId) {
      await invoke("install_steam_pc_game", { gameId });
    },
    async installStatus(gameId) {
      return readSteamPcInstallProgress(
        await invoke<unknown>("get_steam_pc_install_status", { gameId }),
      );
    },
    async uninstall(gameId) {
      await invoke("uninstall_steam_pc_game", { gameId });
    },
  };
}

export function steamPcStatusLabel(state: SteamPcRunnerState): string {
  switch (state) {
    case "ready":
      return t("app.epicPc.status.ready");
    case "whisky-missing":
      return t("app.epicPc.status.whiskyMissing");
    case "unavailable":
      return t("app.epicPc.status.unavailable");
  }
}

/**
 * Fill a `.play-launch-menu` with the "PC version" row for a Windows-only
 * Steam game on macOS. Reuses `.play-launch-option` and `.ws-pill`.
 */
export function fillSteamPcInstallMenu(
  menu: HTMLElement,
  status: SteamPcRunnerStatus,
  pick: () => void,
): void {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "play-launch-option play-launch-option--epic-pc";
  row.setAttribute("role", "menuitem");
  row.dataset.steamPcOption = "default";
  row.disabled = !status.ready;
  if (status.state === "whisky-missing") {
    row.title = t("app.epicPc.whiskyHint");
  }

  const meta = document.createElement("span");
  meta.className = "play-launch-option__meta";
  const label = document.createElement("span");
  label.className = "play-launch-option__label";
  label.textContent = t("app.epicPc.rowLabel");
  const runner = document.createElement("small");
  runner.className = "play-launch-option__detail";
  runner.textContent = t("app.epicPc.runner");
  meta.append(label, runner);

  const pill = document.createElement("span");
  pill.className = status.ready ? "ws-pill ws-pill--on" : "ws-pill";
  pill.dataset.steamPcStatus = status.state;
  pill.textContent = steamPcStatusLabel(status.state);

  row.append(meta, pill);
  if (status.ready) {
    row.addEventListener("click", () => pick());
  }
  menu.replaceChildren(row);
}
