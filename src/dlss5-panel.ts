/* ---------------------------------------------------------------------------
   Settings › Plugins › DLSS 5 Neural Rendering, built on dlss5-metal.

   Drawn by docs/DESIGN.md §4.4: compact labels, status pills, verb buttons,
   no paragraphs. Reuses the same section/field/pill layout as nxnative-panel.

     - Setup: prerequisite checklist + one-click Install (clones dlss5-metal,
       fetches nvngx_dlssnr.dll from RTX Remix 1.6.1, extracts the small model,
       compiles NROverlay.app) + Change folder;
     - Rendering: internal resolution, style, strength, exact vs approximate
       pipeline, face protection, HUD protection;
     - Games: per-game auto-on-Play toggle + live Start / Stop button.

   The host keeps every path. The page sees check states, folder names,
   library game rows and setup log lines, never a raw path.
   --------------------------------------------------------------------------- */

import { t, type MessageKey } from "./i18n";
import { icon, type IconName } from "./icons";

export type Dlss5CheckState = "ok" | "missing" | "outdated";

export interface Dlss5Check {
  id: string;
  state: Dlss5CheckState;
  found: string | null;
}

export type Dlss5Style = "standard" | "natural" | "cinematic";

export interface Dlss5Config {
  internalHeight: number;
  style: Dlss5Style;
  strength: string;
  approximate: boolean;
  nrRate: number;
  faceProtection: boolean;
  hudProtection: boolean;
}

export interface Dlss5GameRow {
  gameId: string;
  title: string;
  enabled: boolean;
  targetApp: string;
}

export interface Dlss5Status {
  supported: boolean;
  checkout: string | null;
  checks: Dlss5Check[];
  ready: boolean;
  settingUp: boolean;
  running: boolean;
  activeGameId: string | null;
  activeApp: string | null;
  chipName: string | null;
  hasNeuralAccelerators: boolean;
  config: Dlss5Config;
  games: Dlss5GameRow[];
}

export type Dlss5SetupEvent =
  | { type: "started" }
  | { type: "step"; step: string }
  | { type: "line"; line: string }
  | { type: "finished"; ok: boolean; message: string | null };

export interface Dlss5SetupLog {
  running: boolean;
  step: string;
  lines: string[];
  ok: boolean | null;
  error: string | null;
}

export const IDLE_SETUP_LOG: Readonly<Dlss5SetupLog> = Object.freeze({
  running: false,
  step: "",
  lines: [],
  ok: null,
  error: null,
});

export const MAX_SETUP_LINES = 400;

export function applySetupEvent(log: Dlss5SetupLog, event: Dlss5SetupEvent): Dlss5SetupLog {
  switch (event.type) {
    case "started":
      return { running: true, step: t("dlss5.installing"), lines: [], ok: null, error: null };
    case "step":
      return { ...log, running: true, step: event.step };
    case "line": {
      const lines = [...log.lines, event.line].slice(-MAX_SETUP_LINES);
      return { ...log, running: true, lines };
    }
    case "finished":
      return {
        ...log,
        running: false,
        ok: event.ok,
        error: event.message,
      };
  }
}

export function missingDlss5Checks(status: Dlss5Status): Dlss5Check[] {
  return status.checks.filter((check) => check.state !== "ok");
}

export function dlss5HeightLabel(height: number): string {
  return height === 0 ? t("dlss5.heightNative") : `${height}p`;
}

const HEIGHT_PRESETS = [540, 720, 1080, 1440, 0] as const;
const STRENGTH_PRESETS = ["0.5", "0.75", "1", "1.5"] as const;
const STYLE_PRESETS: readonly Dlss5Style[] = ["standard", "natural", "cinematic"];

type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;
type Listen = <T>(event: string, handler: (event: { payload: T }) => void) => Promise<unknown>;

export interface Dlss5PanelDeps {
  invoke: Invoke;
  listen: Listen;
  toast: (message: string) => void;
  removed: () => void;
  statusChanged?: (status: Dlss5Status | null) => void;
}

export interface Dlss5Panel {
  open(): void;
}

export function mountDlss5Panel(root: HTMLElement, deps: Dlss5PanelDeps): Dlss5Panel {
  let status: Dlss5Status | null = null;
  let loading = false;
  let setupLog: Dlss5SetupLog = { ...IDLE_SETUP_LOG };
  let logsOpen = false;
  const headerActions = root.closest(".plugin-detail")?.querySelector<HTMLElement>(".plugin-detail__actions") ?? null;

  const refresh = async (): Promise<void> => {
    loading = true;
    render();
    try {
      status = await deps.invoke<Dlss5Status>("dlss5_status");
      if (status.settingUp && !setupLog.running) {
        setupLog = { ...setupLog, running: true };
      }
    } catch (error) {
      deps.toast(String(error));
    } finally {
      loading = false;
      render();
      deps.statusChanged?.(status);
    }
  };

  let renderQueued = false;
  const scheduleRender = (): void => {
    if (renderQueued) return;
    renderQueued = true;
    requestAnimationFrame(() => {
      renderQueued = false;
      render();
    });
  };

  void deps.listen<Dlss5SetupEvent>("dlss5-setup", ({ payload }) => {
    setupLog = applySetupEvent(setupLog, payload);
    if (payload.type === "finished") {
      if (payload.ok) {
        deps.toast(t("dlss5.setupDone"));
      } else {
        logsOpen = true;
        deps.toast(t("dlss5.setupFailed", { message: payload.message ?? "" }));
      }
      void refresh();
    }
    scheduleRender();
  });

  const startSetup = (): void => {
    setupLog = applySetupEvent(setupLog, { type: "started" });
    if (status) status = { ...status, settingUp: true };
    render();
    void deps.invoke("dlss5_run_setup").catch((error) => {
      setupLog = { ...setupLog, running: false, ok: false, error: String(error) };
      if (status) status = { ...status, settingUp: false };
      deps.toast(String(error));
      render();
    });
  };

  const chooseCheckout = async (): Promise<void> => {
    try {
      const picked = await deps.invoke<string | null>("dlss5_choose_checkout");
      if (picked) await refresh();
    } catch (error) {
      deps.toast(String(error));
    }
  };

  const saveConfig = async (next: Dlss5Config): Promise<void> => {
    if (status) {
      status = { ...status, config: next };
      render();
    }
    try {
      const saved = await deps.invoke<Dlss5Config>("dlss5_set_config", { config: next });
      if (status) {
        status = { ...status, config: saved };
        render();
        deps.statusChanged?.(status);
      }
    } catch {
      deps.toast(t("dlss5.saveFailed"));
      void refresh();
    }
  };

  const toggleGame = async (game: Dlss5GameRow, enabled: boolean): Promise<void> => {
    if (status) {
      status = {
        ...status,
        games: status.games.map((g) => (g.gameId === game.gameId ? { ...g, enabled } : g)),
      };
      render();
    }
    try {
      await deps.invoke("dlss5_set_game", {
        gameId: game.gameId,
        enabled,
        targetApp: null,
      });
    } catch {
      deps.toast(t("dlss5.saveFailed"));
      void refresh();
    }
  };

  const startOverlay = async (gameId: string): Promise<void> => {
    try {
      const target = await deps.invoke<string>("dlss5_start_overlay", { gameId });
      deps.toast(t("dlss5.startedToast", { target }));
      await refresh();
    } catch (error) {
      deps.toast(String(error));
    }
  };

  const stopOverlay = async (): Promise<void> => {
    try {
      await deps.invoke("dlss5_stop_overlay");
      deps.toast(t("dlss5.stoppedToast"));
      await refresh();
    } catch (error) {
      deps.toast(String(error));
    }
  };

  const remove = async (): Promise<void> => {
    try {
      await deps.invoke("dlss5_remove");
      status = null;
      deps.removed();
    } catch (error) {
      deps.toast(String(error));
    }
  };

  function render(): void {
    const body = element("div", "nxnative-panel");
    headerActions?.replaceChildren();

    if (!status || !status.supported) {
      const text = !status ? (loading ? t("dlss5.loading") : "") : t("dlss5.unsupported");
      body.append(element("p", "nxnative-note", text));
      root.replaceChildren(body);
      return;
    }

    renderHeaderActions(status);
    body.append(renderSetup(status));
    body.append(renderSettings(status));
    body.append(renderGames(status));
    root.replaceChildren(body);
    for (const log of root.querySelectorAll<HTMLElement>(".nxnative-log")) log.scrollTop = log.scrollHeight;
  }

  function renderHeaderActions(current: Dlss5Status): void {
    if (!headerActions) return;
    const busy = current.settingUp || setupLog.running;
    const trash = iconButton("trash", t("dlss5.remove"));
    trash.disabled = busy;
    trash.addEventListener("click", () => void remove());
    headerActions.append(trash);

    if (current.running) {
      const stop = button(t("dlss5.stop"), "primary");
      stop.addEventListener("click", () => void stopOverlay());
      headerActions.append(stop);
    } else if (!current.ready) {
      const install = button(busy ? t("dlss5.installing") : t("dlss5.install"), "primary");
      install.disabled = busy;
      install.addEventListener("click", () => startSetup());
      headerActions.append(install);
    }
  }

  function renderSetup(current: Dlss5Status): HTMLElement {
    const section = element("section", "nxnative-section");
    const todo = missingDlss5Checks(current);
    const busy = current.settingUp || setupLog.running;

    const head = element("div", "nxnative-head");
    head.append(element("span", "plugin-field__label", t("dlss5.requirements")));
    if (current.chipName) {
      head.append(
        element(
          "span",
          current.hasNeuralAccelerators ? "ws-pill ws-pill--on" : "ws-pill",
          `${current.chipName} · ${t(current.hasNeuralAccelerators ? "dlss5.chipM5" : "dlss5.chipMetal")}`,
        ),
      );
    }
    head.append(
      element(
        "span",
        current.running
          ? "ws-pill ws-pill--on"
          : busy
            ? "ws-pill nxnative-pill--busy"
            : todo.length
              ? "ws-pill"
              : "ws-pill ws-pill--on",
        current.running
          ? `${t("dlss5.state.running")}${current.activeApp ? ` · ${current.activeApp}` : ""}`
          : busy
            ? t("dlss5.installing")
            : todo.length
              ? t("dlss5.count", { done: current.checks.length - todo.length, total: current.checks.length })
              : t("dlss5.state.ok"),
      ),
    );
    const folderBtn = button(t("dlss5.chooseCheckout"));
    folderBtn.disabled = busy;
    folderBtn.addEventListener("click", () => void chooseCheckout());
    head.append(folderBtn);

    const again = iconButton("refresh", t("dlss5.recheck"));
    again.disabled = loading || busy;
    again.addEventListener("click", () => void refresh());
    head.append(again);
    section.append(head);

    const shown = current.checks.filter((check) => check.id === "overlay" || check.id === "model" || check.state !== "ok");
    if (shown.length > 0) {
      const rows = element("div", "plugin-fields");
      for (const check of shown) {
        const row = element("div", "plugin-field nxnative-check");
        row.dataset.dlss5Check = check.id;
        const label = element("span", "plugin-field__label", t(`dlss5.check.${check.id}` as MessageKey));
        if (check.found) label.title = check.found;
        row.append(label);
        const pillText =
          check.state === "ok"
            ? check.found ?? t("dlss5.state.ok")
            : check.state === "outdated"
              ? check.found ?? t("dlss5.state.outdated")
              : t("dlss5.state.missing");
        row.append(element("span", check.state === "ok" ? "ws-pill ws-pill--on" : "ws-pill", pillText));
        row.append(element("span", "nxnative-check__actions"));
        rows.append(row);
      }
      section.append(rows);
    }

    if (busy || setupLog.lines.length > 0 || setupLog.error) {
      const under = element("div", "nxnative-check__under");
      if (busy) {
        under.append(element("div", "nxnative-indeterminate"));
        if (setupLog.step) under.append(element("p", "nxnative-live", setupLog.step));
      }
      const last = setupLog.lines[setupLog.lines.length - 1];
      if (last) under.append(element("p", "nxnative-live", last));
      if (setupLog.error) under.append(element("p", "nxnative-live nxnative-live--error", setupLog.error));
      if (setupLog.lines.length > 0) {
        const toggle = button(t("dlss5.logs"));
        toggle.addEventListener("click", () => {
          logsOpen = !logsOpen;
          render();
        });
        under.append(toggle);
        if (logsOpen) {
          under.append(element("pre", "nxnative-log", setupLog.lines.join("\n")));
        }
      }
      section.append(under);
    }

    return section;
  }

  function renderSettings(current: Dlss5Status): HTMLElement {
    const section = element("section", "nxnative-section");
    const head = element("div", "nxnative-head");
    head.append(element("span", "plugin-field__label", t("dlss5.settings")));
    section.append(head);

    const cfg = current.config;
    const fields = element("div", "plugin-fields nxnative-settings");

    // Internal resolution
    fields.append(
      selectRow(
        t("dlss5.internalHeight"),
        HEIGHT_PRESETS.map((h) => [String(h), dlss5HeightLabel(h)]),
        String(cfg.internalHeight),
        (val) => void saveConfig({ ...cfg, internalHeight: Number(val) }),
      ),
    );

    // Style
    fields.append(
      selectRow(
        t("dlss5.style"),
        STYLE_PRESETS.map((s) => [s, t(`dlss5.style.${s}` as MessageKey)]),
        cfg.style,
        (val) => void saveConfig({ ...cfg, style: val as Dlss5Style }),
      ),
    );

    // Strength
    fields.append(
      selectRow(
        t("dlss5.strength"),
        STRENGTH_PRESETS.map((s) => [s, `${s}×`]),
        cfg.strength,
        (val) => void saveConfig({ ...cfg, strength: val }),
      ),
    );

    // Exact vs approximate mode
    fields.append(
      selectRow(
        t("dlss5.mode"),
        [
          ["exact", t("dlss5.mode.exact")],
          ["approximate", t("dlss5.mode.approximate")],
        ],
        cfg.approximate ? "approximate" : "exact",
        (val) => void saveConfig({ ...cfg, approximate: val === "approximate" }),
      ),
    );

    // Face protection
    fields.append(
      toggleRow(t("dlss5.faceProtection"), cfg.faceProtection, (checked) =>
        void saveConfig({ ...cfg, faceProtection: checked }),
      ),
    );

    // HUD protection
    fields.append(
      toggleRow(t("dlss5.hudProtection"), cfg.hudProtection, (checked) =>
        void saveConfig({ ...cfg, hudProtection: checked }),
      ),
    );

    // Shortcuts reference
    const shortcuts = element("div", "plugin-field");
    shortcuts.append(
      element("span", "plugin-field__label", t("dlss5.shortcuts")),
      element("span", "ws-pill", t("dlss5.shortcutsValue")),
    );
    fields.append(shortcuts);

    section.append(fields);
    return section;
  }

  function renderGames(current: Dlss5Status): HTMLElement {
    const section = element("section", "nxnative-section");
    const head = element("div", "nxnative-head");
    head.append(element("span", "plugin-field__label", t("dlss5.games")));
    section.append(head);

    if (current.games.length === 0) {
      section.append(element("p", "nxnative-note", t("dlss5.noGames")));
      return section;
    }

    const rows = element("div", "plugin-fields");
    for (const game of current.games) {
      const row = element("div", "plugin-field nxnative-check");
      row.dataset.dlss5Game = game.gameId;

      const label = element("span", "plugin-field__label", game.title);
      label.title = game.targetApp;
      row.append(label);

      const autoBtn = button(game.enabled ? t("dlss5.autoOnPlay") : t("dlss5.off"), game.enabled ? "primary" : undefined);
      autoBtn.setAttribute("aria-pressed", String(game.enabled));
      autoBtn.addEventListener("click", () => void toggleGame(game, !game.enabled));

      const isActive = current.running && current.activeGameId === game.gameId;
      const runBtn = button(isActive ? t("dlss5.stop") : t("dlss5.start"), isActive ? "primary" : undefined);
      runBtn.disabled = !current.ready;
      runBtn.addEventListener("click", () => {
        if (isActive) void stopOverlay();
        else void startOverlay(game.gameId);
      });

      row.append(element("span", "ws-pill", game.targetApp));
      const actions = element("span", "nxnative-check__actions");
      actions.append(autoBtn, runBtn);
      row.append(actions);
      rows.append(row);
    }

    section.append(rows);
    return section;
  }

  return {
    open() {
      void refresh();
    },
  };
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(label: string, tone?: "primary"): HTMLButtonElement {
  const node = document.createElement("button");
  node.type = "button";
  node.className = tone === "primary" ? "plugin-install-button plugin-install-button--primary" : "plugin-install-button";
  node.textContent = label;
  return node;
}

function iconButton(glyph: IconName, label: string): HTMLButtonElement {
  const node = document.createElement("button");
  node.type = "button";
  node.className = "plugin-install-button nxnative-icon-button";
  node.title = label;
  node.setAttribute("aria-label", label);
  node.innerHTML = icon(glyph);
  return node;
}

function selectRow(
  label: string,
  options: ReadonlyArray<readonly [string, string]>,
  current: string,
  onChange: (value: string) => void,
): HTMLElement {
  const row = element("label", "plugin-field");
  row.append(element("span", "plugin-field__label", label));
  const select = document.createElement("select");
  select.className = "settings-select";
  for (const [value, text] of options) {
    const opt = document.createElement("option");
    opt.value = value;
    opt.textContent = text;
    if (value === current) opt.selected = true;
    select.append(opt);
  }
  select.addEventListener("change", () => onChange(select.value));
  row.append(select);
  return row;
}

function toggleRow(label: string, value: boolean, onChange: (checked: boolean) => void): HTMLElement {
  const row = element("div", "plugin-field");
  row.append(element("span", "plugin-field__label", label));
  const btn = button(value ? t("dlss5.on") : t("dlss5.off"), value ? "primary" : undefined);
  btn.setAttribute("aria-pressed", String(value));
  btn.addEventListener("click", () => onChange(!value));
  row.append(btn);
  return row;
}
