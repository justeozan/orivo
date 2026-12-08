/* ---------------------------------------------------------------------------
   Settings › Plugins › Switch, Dolphin and Custom emulator.

   Drawn by docs/DESIGN.md §4.4: one line per emulator, its state a pill, its
   action a verb. Install runs inside Orivo (emulators_install) and the line
   shows a bar until it is done; Find points Orivo at a copy already on the
   computer. Add games, in the header, imports that emulator's game files.

   The host keeps every path (emulator_commands.rs): the page is told names,
   versions and states, and names an emulator by its id.
   --------------------------------------------------------------------------- */

import { t } from "./i18n";
import { icon, type IconName } from "./icons";
import type { CardStatus } from "./plugins-model";

export type ManagedId = "lichii" | "fritchii" | "dolphin";
export type SwitchEmulator = "lichii" | "fritchii";

export interface ManagedView {
  id: ManagedId;
  label: string;
  ready: boolean;
  version: string | null;
  folder: string | null;
  installable: boolean;
}

export interface CustomView {
  id: string;
  name: string;
  arguments: string;
  program: string;
  ready: boolean;
}

export interface EmulatorsView {
  supported: boolean;
  switchEmulator: SwitchEmulator;
  managed: ManagedView[];
  custom: CustomView[];
  installing: ManagedId | null;
}

export type InstallMessage =
  | { type: "started"; id: ManagedId }
  | { type: "progress"; id: ManagedId; received: number; total: number | null }
  | { type: "unpacking"; id: ManagedId }
  | { type: "finished"; id: ManagedId; ok: boolean; message: string | null; version: string | null };

export interface InstallState {
  phase: "downloading" | "unpacking" | "failed";
  received: number;
  total: number | null;
  message: string | null;
}

/** Fold one host message into the installs. Pure, so it is tested alone. */
export function applyInstallMessage(
  installs: Readonly<Record<string, InstallState>>,
  message: InstallMessage,
): Record<string, InstallState> {
  const next = { ...installs };
  switch (message.type) {
    case "started":
      next[message.id] = { phase: "downloading", received: 0, total: null, message: null };
      break;
    case "progress":
      next[message.id] = { phase: "downloading", received: message.received, total: message.total, message: null };
      break;
    case "unpacking":
      next[message.id] = { ...(next[message.id] ?? { received: 0, total: null, message: null }), phase: "unpacking" };
      break;
    case "finished":
      if (message.ok) delete next[message.id];
      else next[message.id] = { phase: "failed", received: 0, total: null, message: message.message };
      break;
  }
  return next;
}

/** An install's pill: its percentage, megabytes when the size is unknown, or its stage. */
export function installPill(state: InstallState): string {
  if (state.phase === "unpacking") return t("emulators.unpacking");
  if (state.phase === "failed") return t("emulators.failed");
  if (state.total && state.total > 0) {
    return t("emulators.progress", { percent: Math.min(100, Math.floor((state.received / state.total) * 100)) });
  }
  if (state.received > 0) return t("emulators.progressMb", { received: Math.round(state.received / 1_048_576) });
  return t("emulators.installing");
}

/** An emulator at rest: Ready with its version, or Missing. */
export function readyPill(view: ManagedView): string {
  if (!view.ready) return t("emulators.missing");
  return view.version ?? t("emulators.ready");
}

export function managed(view: EmulatorsView | null, id: ManagedId): ManagedView | null {
  return view?.managed.find((entry) => entry.id === id) ?? null;
}

/** The Switch card: the default emulator, ready or not. */
export function switchCardStatus(view: EmulatorsView | null): CardStatus | null {
  const chosen = managed(view, view?.switchEmulator ?? "lichii");
  if (!chosen) return null;
  return chosen.ready ? { text: t("emulators.ready"), tone: "ok" } : { text: t("emulators.missing"), tone: "muted" };
}

export function switchCardLine(view: EmulatorsView | null): string {
  const chosen = managed(view, view?.switchEmulator ?? "lichii");
  if (!chosen) return "";
  return chosen.version ? `${chosen.label} · ${chosen.version}` : chosen.label;
}

export function dolphinCardStatus(view: EmulatorsView | null): CardStatus | null {
  const dolphin = managed(view, "dolphin");
  if (!dolphin) return null;
  return dolphin.ready ? { text: t("emulators.ready"), tone: "ok" } : { text: t("emulators.missing"), tone: "muted" };
}

export function customCardLine(view: EmulatorsView | null): string {
  const names = view?.custom.map((entry) => entry.name) ?? [];
  return names.length ? names.join(", ") : t("emulators.custom.empty");
}

/** Only Lichii and Fritchii ask first: an emulator of a console still on sale. */
export function needsConfirmation(id: ManagedId): boolean {
  return id !== "dolphin";
}

/* ---------------------------------------------------------------------------
   The view
   --------------------------------------------------------------------------- */

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
type Listen = <T>(event: string, handler: (event: { payload: T }) => void) => Promise<unknown>;

export interface EmulatorPanelsDeps {
  invoke: Invoke;
  listen: Listen;
  toast: (message: string) => void;
  /** Games were added: the library reloads. */
  libraryChanged: () => void;
  /** The emulators were read again: the cards say how they stand. */
  statusChanged: (view: EmulatorsView | null) => void;
}

export interface EmulatorPanelRoots {
  switchBody: HTMLElement;
  dolphinBody: HTMLElement;
  customBody: HTMLElement;
}

export interface EmulatorPanels {
  /** Read the emulators again (a panel was opened, or Settings was). */
  refresh(): Promise<void>;
  view(): EmulatorsView | null;
}

export function mountEmulatorPanels(roots: EmulatorPanelRoots, deps: EmulatorPanelsDeps): EmulatorPanels {
  let view: EmulatorsView | null = null;
  let installs: Record<string, InstallState> = {};
  const headerOf = (root: HTMLElement): HTMLElement | null =>
    root.closest(".plugin-detail")?.querySelector<HTMLElement>(".plugin-detail__actions") ?? null;

  const set = (next: EmulatorsView | null): void => {
    view = next;
    if (next?.installing && !installs[next.installing]) {
      installs = applyInstallMessage(installs, { type: "started", id: next.installing });
    }
    render();
    deps.statusChanged(view);
  };

  const refresh = async (): Promise<void> => {
    try {
      set(await deps.invoke<EmulatorsView>("emulators_status"));
    } catch {
      set(null);
    }
  };

  // Each command's name is written out where it is called, so the IPC
  // contract test can see it.
  const call = async (request: Promise<EmulatorsView | null>): Promise<void> => {
    try {
      const next = await request;
      if (next) set(next);
    } catch (error) {
      deps.toast(String(error));
    }
  };

  void deps.listen<InstallMessage>("emulator-install", ({ payload }) => {
    installs = applyInstallMessage(installs, payload);
    if (payload.type === "finished") {
      if (payload.ok) {
        const label = managed(view, payload.id)?.label ?? payload.id;
        deps.toast(t("emulators.installed", { name: label }));
      }
      void refresh();
    } else {
      scheduleRender();
    }
  });

  let queued = false;
  const scheduleRender = (): void => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      render();
    });
  };

  const install = async (entry: ManagedView): Promise<void> => {
    const confirmation = needsConfirmation(entry.id)
      ? {
          confirmTitle: t("emulators.confirm.title", { name: entry.label }),
          confirmBody: t("emulators.confirm.body", { name: entry.label }),
        }
      : {};
    try {
      // Resolves false when the player said no: nothing changes then.
      await deps.invoke<boolean>("emulators_install", { id: entry.id, ...confirmation });
    } catch (error) {
      deps.toast(String(error));
    }
  };

  const addGames = async (id: "switch" | "dolphin"): Promise<void> => {
    try {
      const imported = await deps.invoke<{ importedIds: string[] } | null>("import_emulator_games", { id });
      if (imported?.importedIds.length) deps.libraryChanged();
    } catch (error) {
      deps.toast(String(error));
    }
  };

  function render(): void {
    renderSwitch();
    renderDolphin();
    renderCustom();
  }

  function renderSwitch(): void {
    const header = headerOf(roots.switchBody);
    header?.replaceChildren();
    if (!view?.supported) {
      roots.switchBody.replaceChildren();
      return;
    }
    const add = button(t("emulators.addGames"), "primary");
    add.addEventListener("click", () => void addGames("switch"));
    header?.append(add);

    const rows = element("div", "plugin-fields");
    const choice = element("div", "plugin-field");
    choice.append(element("span", "plugin-field__label", t("emulators.default")));
    const group = element("div", "settings-segmented");
    group.setAttribute("role", "group");
    for (const id of ["lichii", "fritchii"] as const) {
      const option = element("button", "settings-segmented__option", managed(view, id)?.label ?? id);
      option.type = "button";
      option.dataset.emulatorDefault = id;
      option.setAttribute("aria-pressed", String(view.switchEmulator === id));
      option.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_set_switch", { emulator: id })));
      group.append(option);
    }
    choice.append(group);
    rows.append(choice);
    for (const id of ["lichii", "fritchii"] as const) {
      const entry = managed(view, id);
      if (entry) rows.append(managedRow(entry));
    }
    roots.switchBody.replaceChildren(rows);
  }

  function renderDolphin(): void {
    const header = headerOf(roots.dolphinBody);
    header?.replaceChildren();
    const entry = managed(view, "dolphin");
    if (!view?.supported || !entry) {
      roots.dolphinBody.replaceChildren();
      return;
    }
    const add = button(t("emulators.addGames"), "primary");
    add.disabled = !entry.ready;
    add.addEventListener("click", () => void addGames("dolphin"));
    header?.append(add);
    const rows = element("div", "plugin-fields");
    rows.append(managedRow(entry));
    roots.dolphinBody.replaceChildren(rows);
  }

  /** One emulator: name, pill, then Install or Update, Find, and Remove once there. */
  function managedRow(entry: ManagedView): HTMLElement {
    const busy = Boolean(view?.installing) || Object.values(installs).some((state) => state.phase !== "failed");
    const state = installs[entry.id];
    const row = element("div", "plugin-field nxnative-check");
    row.dataset.emulator = entry.id;
    const label = element("span", "plugin-field__label", entry.label);
    if (entry.folder) label.title = entry.folder;
    row.append(label);
    const running = state && state.phase !== "failed";
    const pill = running
      ? element("span", "ws-pill nxnative-pill--busy", installPill(state))
      : state?.phase === "failed"
        ? element("span", "ws-pill nxnative-pill--error", installPill(state))
        : element("span", entry.ready ? "ws-pill ws-pill--on" : "ws-pill", readyPill(entry));
    row.append(pill);

    const actions = element("span", "nxnative-check__actions");
    if (!running) {
      if (entry.installable) {
        // Installed by Orivo: Update fetches the latest release over it.
        const verb = entry.ready && entry.version ? t("emulators.reinstall") : t("emulators.install");
        const go = button(verb, entry.ready ? "quiet" : "primary");
        go.disabled = busy;
        go.addEventListener("click", () => void install(entry));
        actions.append(go);
      } else if (!entry.ready) {
        actions.title = t("emulators.notForThisComputer");
      }
      const find = iconButton("folder", t("emulators.locateTitle"));
      find.disabled = busy;
      find.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_locate", { id: entry.id })));
      actions.append(find);
      if (entry.ready) {
        const remove = iconButton("trash", t("emulators.forget"));
        remove.disabled = busy;
        remove.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_forget", { id: entry.id })));
        actions.append(remove);
      }
    }
    row.append(actions);

    if (state) {
      const under = element("div", "nxnative-check__under");
      if (state.phase === "downloading" && state.total) {
        const bar = element("progress", "nxnative-progress");
        bar.max = state.total;
        bar.value = state.received;
        under.append(bar);
      } else if (running) {
        under.append(element("div", "nxnative-indeterminate"));
      } else if (state.message) {
        under.append(element("p", "nxnative-live nxnative-live--error", state.message));
      }
      row.append(under);
    }
    return row;
  }

  function renderCustom(): void {
    const header = headerOf(roots.customBody);
    header?.replaceChildren();
    if (!view?.supported) {
      roots.customBody.replaceChildren();
      return;
    }
    const add = button(t("emulators.custom.add"), "primary");
    add.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_add_custom", {})));
    header?.append(add);
    const list = element("div", "emulators-custom");
    for (const entry of view.custom) list.append(customEntry(entry));
    roots.customBody.replaceChildren(list);
  }

  function customEntry(entry: CustomView): HTMLElement {
    const details = element("details", "plugin-more");
    details.dataset.customEmulator = entry.id;
    const summary = element("summary", "nxnative-game__summary");
    summary.append(
      element("strong", "", entry.name),
      element("span", entry.ready ? "ws-pill ws-pill--on" : "ws-pill", entry.ready ? t("emulators.ready") : t("emulators.missing")),
    );
    details.append(summary);

    const fields = element("div", "plugin-fields");
    const nameInput = input(entry.name);
    const argumentsInput = input(entry.arguments);
    argumentsInput.title = t("emulators.custom.argumentsTitle", { rom: "{rom}" });
    argumentsInput.spellcheck = false;
    const save = (): void =>
      void call(deps.invoke<EmulatorsView | null>("emulators_update_custom", { id: entry.id, name: nameInput.value, arguments: argumentsInput.value }));
    nameInput.addEventListener("change", save);
    argumentsInput.addEventListener("change", save);
    fields.append(
      field(t("emulators.custom.nameLabel"), nameInput),
      field(t("emulators.custom.arguments"), argumentsInput),
    );
    const program = element("span", "plugin-field__inputs");
    program.append(element("span", "ws-pill", entry.program));
    const change = button(t("emulators.custom.change"));
    change.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_locate_custom", { id: entry.id })));
    const remove = iconButton("trash", t("emulators.custom.remove"));
    remove.addEventListener("click", () => void call(deps.invoke<EmulatorsView | null>("emulators_remove_custom", { id: entry.id })));
    program.append(change, remove);
    fields.append(field(t("emulators.custom.program"), program));
    details.append(fields);
    return details;
  }

  return {
    refresh,
    view: () => view,
  };
}

function field(label: string, control: HTMLElement): HTMLElement {
  const row = element("label", "plugin-field");
  row.append(element("span", "plugin-field__label", label), control);
  return row;
}

function input(value: string): HTMLInputElement {
  const node = element("input", "plugin-input");
  node.type = "text";
  node.autocomplete = "off";
  node.value = value;
  return node;
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", text = ""): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text) node.textContent = text;
  return node;
}

function button(label: string, kind: "primary" | "quiet" = "quiet"): HTMLButtonElement {
  const node = element("button", kind === "primary" ? "plugin-install-button" : "settings-button settings-button--quiet", label);
  node.type = "button";
  return node;
}

function iconButton(name: IconName, label: string): HTMLButtonElement {
  const node = element("button", "settings-button settings-button--quiet nxnative-icon-button");
  node.type = "button";
  node.title = label;
  node.setAttribute("aria-label", label);
  node.innerHTML = icon(name);
  return node;
}
