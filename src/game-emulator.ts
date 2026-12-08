/* ---------------------------------------------------------------------------
   A game's emulator, on its page: which one Play starts it with, and which
   file is the game. Two rows, a select and a button (docs/DESIGN.md §4.4).

   Drawn only for a card the host says can take one (a game file, an emulator,
   or any local file once a custom emulator exists). The host resolves and
   keeps the choice (emulator_commands.rs); the page sends an id.
   --------------------------------------------------------------------------- */

import { t } from "./i18n";

export interface GameEmulatorOption {
  id: string;
  label: string;
}

export interface GameEmulatorView {
  choice: string;
  resolved: string | null;
  missing: string | null;
  rom: string | null;
  romPicked: boolean;
  options: GameEmulatorOption[];
}

export interface GameEmulatorClient {
  get(gameId: string): Promise<GameEmulatorView | null>;
  set(gameId: string, choice: string): Promise<GameEmulatorView | null>;
  chooseRom(gameId: string, clear: boolean): Promise<GameEmulatorView | null>;
}

/** What one entry of the select reads. Automatic names what it picks now. */
export function optionLabel(option: GameEmulatorOption, view: GameEmulatorView): string {
  switch (option.id) {
    case "auto":
      return view.choice === "auto" && view.resolved
        ? t("emulators.game.autoNamed", { name: view.resolved })
        : t("emulators.game.auto");
    case "none":
      return t("emulators.game.none");
    case "bundled":
      return t("emulators.game.bundled", { name: option.label });
    default:
      return option.label;
  }
}

/** Fills `slot` with the game's two rows, and keeps them current as they change. */
export function renderGameEmulator(
  slot: HTMLElement,
  gameId: string,
  view: GameEmulatorView,
  client: GameEmulatorClient,
  toast: (message: string) => void,
): void {
  const update = (next: Promise<GameEmulatorView | null>): void => {
    void next
      .then((fresh) => {
        if (fresh && slot.isConnected) renderGameEmulator(slot, gameId, fresh, client, toast);
      })
      .catch((error) => toast(String(error)));
  };

  slot.replaceChildren();
  slot.hidden = false;
  slot.append(element("h2", "gd-panel__title", t("emulators.emulator")));
  const list = element("dl", "gd-info__list");

  const select = element("select", "settings-select gd-emulator__select");
  select.setAttribute("aria-label", t("emulators.emulator"));
  for (const option of view.options) {
    const entry = element("option", "", optionLabel(option, view));
    entry.value = option.id;
    select.append(entry);
  }
  select.value = view.choice;
  select.addEventListener("change", () => update(client.set(gameId, select.value)));
  const choice = element("dd", "gd-info__value");
  choice.append(select);
  if (view.missing) {
    choice.append(element("span", "gd-emulator__missing", view.missing));
  }
  list.append(element("dt", "gd-info__term", t("emulators.emulator")), choice);

  const file = element("dd", "gd-info__value gd-emulator__file");
  file.append(element("span", "gd-emulator__rom", view.rom ?? "—"));
  const choose = element("button", "settings-button settings-button--quiet", t("emulators.game.choose"));
  choose.type = "button";
  choose.addEventListener("click", () => update(client.chooseRom(gameId, false)));
  file.append(choose);
  if (view.romPicked) {
    const reset = element("button", "settings-button settings-button--quiet", t("emulators.game.reset"));
    reset.type = "button";
    reset.addEventListener("click", () => update(client.chooseRom(gameId, true)));
    file.append(reset);
  }
  list.append(element("dt", "gd-info__term", t("emulators.game.file")), file);
  slot.append(list);
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", text = ""): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}
