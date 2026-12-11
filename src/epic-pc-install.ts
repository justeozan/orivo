/* ---------------------------------------------------------------------------
   Installing the Windows build of an Epic game on macOS (Whisky / D3DMetal).

   The WebView never sees a Wine binary path, a Whisky container, or an Epic
   auth token. It asks the Rust host only for a closed runner readiness state
   and starts downloads by opaque catalog game id.
   --------------------------------------------------------------------------- */

import { invoke } from "./host";
import { t } from "./i18n";

export type EpicPcRunnerState = "ready" | "whisky-missing" | "unavailable";

export interface EpicPcRunnerStatus {
  state: EpicPcRunnerState;
  ready: boolean;
}

export interface EpicPcInstallClient {
  status(): Promise<EpicPcRunnerStatus>;
  install(gameId: string, chooseFolder?: boolean): Promise<void>;
}

const UNAVAILABLE_STATUS: EpicPcRunnerStatus = {
  state: "unavailable",
  ready: false,
};

export function readEpicPcRunnerStatus(value: unknown): EpicPcRunnerStatus {
  if (!value || typeof value !== "object") return { ...UNAVAILABLE_STATUS };
  const raw = value as Partial<Record<keyof EpicPcRunnerStatus, unknown>>;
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

export function createEpicPcInstallClient(): EpicPcInstallClient {
  return {
    async status() {
      return readEpicPcRunnerStatus(await invoke<unknown>("get_epic_pc_runner_status"));
    },
    async install(gameId, chooseFolder = false) {
      await invoke("install_epic_pc_game", { gameId, chooseFolder });
    },
  };
}

export function epicPcStatusLabel(state: EpicPcRunnerState): string {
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
 * Fill a `.play-launch-menu` with the "PC version" row for an Epic game that
 * ships no native macOS build. Uses the existing `.play-launch-option` and
 * `.ws-pill` primitives: short label, status pill, no paragraphs.
 */
export function fillEpicPcInstallMenu(
  menu: HTMLElement,
  status: EpicPcRunnerStatus,
  pick: (chooseFolder: boolean) => void,
): void {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "play-launch-option play-launch-option--epic-pc";
  row.setAttribute("role", "menuitem");
  row.dataset.epicPcOption = "default";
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
  pill.dataset.epicPcStatus = status.state;
  pill.textContent = epicPcStatusLabel(status.state);

  row.append(meta, pill);
  if (status.ready) {
    row.addEventListener("click", () => pick(false));
  }

  const items: HTMLButtonElement[] = [row];
  if (status.ready) {
    const custom = document.createElement("button");
    custom.type = "button";
    custom.className = "play-launch-option";
    custom.setAttribute("role", "menuitem");
    custom.dataset.epicPcOption = "custom-folder";
    custom.textContent = t("app.epicPc.chooseFolder");
    custom.addEventListener("click", () => pick(true));
    items.push(custom);
  }
  menu.replaceChildren(...items);
}
