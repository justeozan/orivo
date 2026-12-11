//! Process and window half of the DLSS 5 Neural Rendering plugin.
//!
//! Powered by [dlss5-metal](https://github.com/Laurent00TT/dlss5-metal). Paths
//! stay on this side, as everywhere else in Orivo: the checkout path lives in
//! `dlss5.json` beside `catalog.json`, while the WebView sees check states,
//! folder names, library game rows and overlay status.
//!
//! Only non-sandboxed macOS builds can run `NROverlay.app` or compile MLX
//! kernels; other targets and the Mac App Store edition report
//! `supported: false` and never show the plugin.

use crate::{
    AppState,
    catalog::{Catalog, Game, GameSource, LaunchTarget},
    dlss5::{self, Check, Dlss5Config, SystemProbe},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    thread,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};

const SETTINGS_FILE: &str = "dlss5.json";
/// Where Orivo clones `dlss5-metal` by default inside its app data directory.
const MANAGED_CHECKOUT: &str = "dlss5-metal";
const SETUP_EVENT: &str = "dlss5-setup";

const SUPPORTED: bool = cfg!(all(target_os = "macos", not(feature = "app-store")));

static SETTING_UP: Mutex<bool> = Mutex::new(false);
static ACTIVE_OVERLAY: Mutex<Option<ActiveOverlay>> = Mutex::new(None);

#[derive(Debug, Clone)]
struct ActiveOverlay {
    game_id: Option<String>,
    app_target: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GameEntry {
    #[serde(default)]
    enabled: bool,
    /// Optional explicit process / bundle name passed to `NROverlay --app`.
    #[serde(default)]
    target_app: Option<String>,
    /// Optional window title substring passed to `NROverlay --title`.
    #[serde(default)]
    target_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default)]
    checkout: Option<PathBuf>,
    #[serde(default)]
    removed: bool,
    #[serde(default)]
    config: Option<Dlss5Config>,
    #[serde(default)]
    games: BTreeMap<String, GameEntry>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            checkout: None,
            removed: false,
            config: None,
            games: BTreeMap::new(),
        }
    }
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(SETTINGS_FILE))
}

fn managed_checkout_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(MANAGED_CHECKOUT))
}

fn load_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_settings(app: &AppHandle, settings: &Settings) -> Result<(), String> {
    let path = settings_path(app).ok_or("The app data folder is unavailable.")?;
    let bytes = serde_json::to_vec_pretty(settings).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(path, bytes).map_err(|error| error.to_string())
}

fn resolve_checkout(app: &AppHandle, settings: &Settings) -> Option<PathBuf> {
    let probe = SystemProbe;
    if let Some(saved) = settings.checkout.as_ref()
        && dlss5::is_checkout(&probe, saved)
    {
        return Some(saved.clone());
    }
    let managed = managed_checkout_path(app)?;
    dlss5::is_checkout(&probe, &managed).then_some(managed)
}

fn effective_config(settings: &Settings, has_neural_accelerators: bool) -> Dlss5Config {
    settings
        .config
        .as_ref()
        .map(Dlss5Config::normalised)
        .unwrap_or_else(|| Dlss5Config::default_for_hardware(has_neural_accelerators))
}

fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| MANAGED_CHECKOUT.into())
}

fn macos_version() -> Option<String> {
    let output = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn is_overlay_process_running() -> bool {
    if !SUPPORTED {
        return false;
    }
    Command::new("/usr/bin/pgrep")
        .args(["-f", "NROverlay.app/Contents/MacOS/NROverlay"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn stop_overlay_process() {
    if !SUPPORTED {
        return;
    }
    let _ = Command::new("/usr/bin/pkill")
        .args(["-f", "NROverlay.app/Contents/MacOS/NROverlay"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    for _ in 0..20 {
        if !is_overlay_process_running() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    if let Ok(mut active) = ACTIVE_OVERLAY.lock() {
        *active = None;
    }
}

fn resolve_game_target(
    catalog: &Catalog,
    wine_prefix_root: &Path,
    settings: &Settings,
    game: &Game,
) -> Option<dlss5::OverlayTarget> {
    if let Some(entry) = settings.games.get(&game.id)
        && let Some(explicit) = entry.target_app.as_deref().map(str::trim)
        && !explicit.is_empty()
    {
        let title = entry
            .target_title
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        // Upgrade older Whisky/Wine entries that saved `Foo.exe`: ScreenCaptureKit
        // exposes Whisky/Wine windows under the `wine` process with the game title.
        if explicit.to_ascii_lowercase().ends_with(".exe") {
            let fallback_title = title.or_else(|| {
                let t = game.title.trim();
                (!t.is_empty()).then(|| t.to_owned())
            });
            return Some(dlss5::OverlayTarget {
                app: "wine".into(),
                title: fallback_title,
            });
        }
        return Some(dlss5::OverlayTarget {
            app: explicit.to_owned(),
            title,
        });
    }

    let wine_exe = match &game.launch_target {
        LaunchTarget::Runner {
            profile_id,
            game_ref,
            ..
        } => catalog
            .wine_inventory_entry(profile_id, game_ref)
            .map(|entry| entry.executable_path.as_path()),
        _ => None,
    };

    let epic_app_name = (game.source == GameSource::Epic)
        .then_some(game.source_id.as_deref())
        .flatten();

    dlss5::infer_overlay_target(
        game.executable_path.as_deref(),
        wine_exe,
        epic_app_name,
        Some(wine_prefix_root),
        &game.title,
    )
}

fn is_installed_on_mac(game: &Game, catalog: &Catalog, wine_prefix_root: &Path) -> bool {
    if game.hidden {
        return false;
    }
    if game.executable_path.is_some() {
        return true;
    }
    if matches!(game.launch_target, LaunchTarget::Runner { .. }) {
        return true;
    }
    if game.source == GameSource::Epic
        && let Some(app_name) = game.source_id.as_deref()
    {
        if game
            .extra
            .get("orivo_source_installed")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            return true;
        }
        if dlss5::find_epic_whisky_executable(wine_prefix_root, app_name, &game.title).is_some() {
            return true;
        }
    }
    if matches!(game.launch_target, LaunchTarget::Steam { .. }) {
        return true;
    }
    let _ = catalog;
    false
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dlss5GameRow {
    pub game_id: String,
    pub title: String,
    pub enabled: bool,
    pub target_app: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dlss5Status {
    pub supported: bool,
    pub checkout: Option<String>,
    pub checks: Vec<Check>,
    pub ready: bool,
    pub setting_up: bool,
    pub running: bool,
    pub active_game_id: Option<String>,
    pub active_app: Option<String>,
    pub chip_name: Option<String>,
    pub has_neural_accelerators: bool,
    pub config: Dlss5Config,
    pub games: Vec<Dlss5GameRow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum SetupEvent {
    Started,
    Step { step: String },
    Line { line: String },
    Finished { ok: bool, message: Option<String> },
}

#[tauri::command]
pub fn dlss5_installed(app: AppHandle) -> bool {
    SUPPORTED && !load_settings(&app).removed
}

#[tauri::command]
pub async fn dlss5_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Dlss5Status, String> {
    if !SUPPORTED {
        return Ok(Dlss5Status {
            supported: false,
            checkout: None,
            checks: Vec::new(),
            ready: false,
            setting_up: false,
            running: false,
            active_game_id: None,
            active_app: None,
            chip_name: None,
            has_neural_accelerators: false,
            config: Dlss5Config::default(),
            games: Vec::new(),
        });
    }
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?
        .clone();
    let wine_prefix_root = state.wine_prefix_root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use crate::dlss5::Probe;
        let settings = load_settings(&app);
        let probe = SystemProbe;
        let chip_name = probe.chip_name();
        let has_neural_accelerators = dlss5::chip_has_neural_accelerators(chip_name.as_deref());
        let checkout = resolve_checkout(&app, &settings);
        let os_version = macos_version();
        let checks = dlss5::doctor(&probe, os_version.as_deref(), checkout.as_deref());
        let ready = dlss5::is_ready(&checks);
        let running = is_overlay_process_running();
        let (active_game_id, active_app) = if running {
            ACTIVE_OVERLAY
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .map(|a| (a.game_id, Some(a.app_target)))
                .unwrap_or((None, None))
        } else {
            if let Ok(mut guard) = ACTIVE_OVERLAY.lock() {
                *guard = None;
            }
            (None, None)
        };
        let mut games: Vec<Dlss5GameRow> = catalog
            .games
            .iter()
            .filter(|game| is_installed_on_mac(game, &catalog, &wine_prefix_root))
            .filter_map(|game| {
                let target =
                    resolve_game_target(&catalog, &wine_prefix_root, &settings, game)?;
                let enabled = settings
                    .games
                    .get(&game.id)
                    .is_some_and(|entry| entry.enabled);
                Some(Dlss5GameRow {
                    game_id: game.id.clone(),
                    title: game.title.clone(),
                    enabled,
                    target_app: target.display_label(),
                })
            })
            .collect();
        games.sort_by(|a, b| {
            b.enabled
                .cmp(&a.enabled)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        });
        Dlss5Status {
            supported: true,
            checkout: checkout.as_deref().map(folder_name),
            checks,
            ready,
            setting_up: SETTING_UP.lock().is_ok_and(|g| *g),
            running,
            active_game_id,
            active_app,
            chip_name,
            has_neural_accelerators,
            config: effective_config(&settings, has_neural_accelerators),
            games,
        }
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn dlss5_choose_checkout(app: AppHandle) -> Result<Option<String>, String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    #[cfg(desktop)]
    {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose your dlss5-metal folder")
            .pick_folder()
        else {
            return Ok(None);
        };
        if !dlss5::is_checkout(&SystemProbe, &folder) {
            return Err(format!(
                "This folder has no {} and {}. Choose a dlss5-metal checkout.",
                dlss5::SETUP_SCRIPT,
                dlss5::BUILD_SCRIPT
            ));
        }
        let mut settings = load_settings(&app);
        settings.checkout = Some(folder.clone());
        save_settings(&app, &settings)?;
        Ok(Some(folder_name(&folder)))
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("DLSS 5 requires the Mac download of Orivo.".into())
    }
}

#[tauri::command]
pub fn dlss5_set_config(app: AppHandle, config: Dlss5Config) -> Result<Dlss5Config, String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    let normalised = config.normalised();
    let mut settings = load_settings(&app);
    settings.config = Some(normalised.clone());
    save_settings(&app, &settings)?;
    Ok(normalised)
}

#[tauri::command]
pub fn dlss5_set_game(
    app: AppHandle,
    game_id: String,
    enabled: bool,
    target_app: Option<String>,
) -> Result<(), String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    let mut settings = load_settings(&app);
    let entry = settings.games.entry(game_id).or_default();
    entry.enabled = enabled;
    if let Some(target) = target_app {
        let trimmed = target.trim();
        entry.target_app = (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    save_settings(&app, &settings)
}

/// Start `NROverlay.app` for a specific game right now.
#[tauri::command]
pub async fn dlss5_start_overlay(
    app: AppHandle,
    game_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?
        .clone();
    let wine_prefix_root = state.wine_prefix_root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let game = catalog
            .games
            .iter()
            .find(|g| g.id == game_id)
            .ok_or_else(|| "Game not found in the library.".to_string())?;
        let settings = load_settings(&app);
        let target = resolve_game_target(&catalog, &wine_prefix_root, &settings, game)
            .ok_or_else(|| "Could not determine the game's window process name.".to_string())?;
        start_overlay_inner(&app, &settings, Some(game_id), &target)?;
        Ok(target.display_label())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn dlss5_stop_overlay() -> Result<(), String> {
    if !SUPPORTED {
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(stop_overlay_process)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn dlss5_remove(app: AppHandle) -> Result<(), String> {
    if !SUPPORTED {
        return Ok(());
    }
    stop_overlay_process();
    let mut settings = load_settings(&app);
    settings.removed = true;
    save_settings(&app, &settings)
}

#[tauri::command]
pub fn dlss5_restore(app: AppHandle) -> Result<(), String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    let mut settings = load_settings(&app);
    settings.removed = false;
    save_settings(&app, &settings)
}

/// Clone `dlss5-metal`, run `setup.sh`, extract `NeuralRendering-Small`, and
/// compile `NROverlay.app`, streaming progress through `"dlss5-setup"`.
#[tauri::command]
pub fn dlss5_run_setup(app: AppHandle) -> Result<(), String> {
    if !SUPPORTED {
        return Err("DLSS 5 requires the Mac download of Orivo.".into());
    }
    {
        let mut busy = SETTING_UP
            .lock()
            .map_err(|_| "Setup lock poisoned.".to_string())?;
        if *busy {
            return Err("DLSS 5 setup is already running.".into());
        }
        *busy = true;
    }
    let _ = app.emit(SETUP_EVENT, SetupEvent::Started);
    thread::spawn(move || {
        let outcome = run_setup_pipeline(&app);
        if let Ok(mut busy) = SETTING_UP.lock() {
            *busy = false;
        }
        match outcome {
            Ok(()) => {
                let _ = app.emit(
                    SETUP_EVENT,
                    SetupEvent::Finished {
                        ok: true,
                        message: None,
                    },
                );
            }
            Err(message) => {
                let _ = app.emit(
                    SETUP_EVENT,
                    SetupEvent::Finished {
                        ok: false,
                        message: Some(message),
                    },
                );
            }
        }
    });
    Ok(())
}

/// Called from `launch_game` in `lib.rs` right after a game launches. Starts
/// `NROverlay.app` automatically when DLSS 5 is installed, ready, and enabled
/// for this game. Never fails the game launch itself.
pub fn maybe_start_for_game(app: &AppHandle, state: &AppState, game_id: &str) {
    if !SUPPORTED {
        return;
    }
    let settings = load_settings(app);
    if settings.removed {
        return;
    }
    let enabled = settings
        .games
        .get(game_id)
        .is_some_and(|entry| entry.enabled);
    if !enabled {
        return;
    }
    let Ok(catalog) = state.catalog.read() else {
        return;
    };
    let Some(game) = catalog.games.iter().find(|g| g.id == game_id).cloned() else {
        return;
    };
    let wine_prefix_root = state.wine_prefix_root.clone();
    let Some(target) = resolve_game_target(&catalog, &wine_prefix_root, &settings, &game) else {
        return;
    };
    drop(catalog);
    let app_clone = app.clone();
    let gid = game_id.to_owned();
    thread::spawn(move || {
        let _ = start_overlay_inner(&app_clone, &settings, Some(gid), &target);
    });
}

fn start_overlay_inner(
    app: &AppHandle,
    settings: &Settings,
    game_id: Option<String>,
    target: &dlss5::OverlayTarget,
) -> Result<(), String> {
    use crate::dlss5::Probe;
    let probe = SystemProbe;
    let checkout = resolve_checkout(app, settings)
        .ok_or_else(|| "dlss5-metal is not installed yet. Run Install first.".to_string())?;
    let overlay_app = checkout.join(dlss5::OVERLAY_APP_RELATIVE_PATH);
    let overlay_bin = checkout.join(dlss5::OVERLAY_BIN_RELATIVE_PATH);
    let model_path = checkout.join(dlss5::MODEL_RELATIVE_PATH);
    if !overlay_bin.is_file() {
        return Err("NROverlay.app has not been built yet. Run Install first.".into());
    }
    if !model_path.exists() {
        return Err("NeuralRendering-Small.dlssmodel is missing. Run Install first.".into());
    }

    let log_dir = checkout.join("logs/overlay");
    let _ = fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("live.log");
    if log_path.metadata().is_ok_and(|m| m.len() > 0) {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = fs::rename(&log_path, log_dir.join(format!("live-{stamp}.log")));
    }

    stop_overlay_process();

    let has_na = dlss5::chip_has_neural_accelerators(probe.chip_name().as_deref());
    let config = effective_config(settings, has_na);
    let args = dlss5::build_overlay_args(target, &model_path, &log_path, &config);

    let status = Command::new("/usr/bin/open")
        .arg("-n")
        .arg(&overlay_app)
        .arg("--args")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("Could not start NROverlay: {error}"))?;

    if !status.success() {
        return Err(format!("NROverlay failed to open (exit {}).", status));
    }

    if let Ok(mut active) = ACTIVE_OVERLAY.lock() {
        *active = Some(ActiveOverlay {
            game_id,
            app_target: target.display_label(),
        });
    }
    Ok(())
}

fn augmented_path() -> String {
    let base = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    format!("/opt/homebrew/bin:/usr/local/bin:{base}")
}

fn stream_command(
    app: &AppHandle,
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("PATH", augmented_path())
        .env("DLSS5_LANG", "en")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .map_err(|error| format!("Failed to start {program}: {error}"))?;

    let app_out = app.clone();
    let out_handle = child.stdout.take().map(|stdout| {
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let _ = app_out.emit(SETUP_EVENT, SetupEvent::Line { line });
            }
        })
    });
    let app_err = app.clone();
    let err_handle = child.stderr.take().map(|stderr| {
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let _ = app_err.emit(SETUP_EVENT, SetupEvent::Line { line });
            }
        })
    });

    let status = child
        .wait()
        .map_err(|error| format!("Failed waiting for {program}: {error}"))?;
    if let Some(h) = out_handle {
        let _ = h.join();
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }
    if !status.success() {
        return Err(format!("{program} exited with status {status}"));
    }
    Ok(())
}

fn run_setup_pipeline(app: &AppHandle) -> Result<(), String> {
    let probe = SystemProbe;
    let mut settings = load_settings(app);
    let checkout = match resolve_checkout(app, &settings) {
        Some(existing) => existing,
        None => {
            let target = managed_checkout_path(app)
                .ok_or_else(|| "The app data folder is unavailable.".to_string())?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let _ = app.emit(
                SETUP_EVENT,
                SetupEvent::Step {
                    step: "Cloning dlss5-metal…".into(),
                },
            );
            stream_command(
                app,
                "/usr/bin/git",
                &[
                    "clone",
                    "--depth",
                    "1",
                    dlss5::REPOSITORY_URL,
                    &target.to_string_lossy(),
                ],
                None,
            )?;
            settings.checkout = Some(target.clone());
            save_settings(app, &settings)?;
            target
        }
    };

    for step in ["deps", "source", "python", "dll"] {
        let _ = app.emit(
            SETUP_EVENT,
            SetupEvent::Step {
                step: format!("setup.sh {step}…"),
            },
        );
        stream_command(
            app,
            "/bin/bash",
            &[dlss5::SETUP_SCRIPT, step],
            Some(&checkout),
        )?;
    }

    if !dlss5::has_model(&probe, &checkout) {
        let _ = app.emit(
            SETUP_EVENT,
            SetupEvent::Step {
                step: "Extracting NeuralRendering-Small.dlssmodel…".into(),
            },
        );
        let models_dir = checkout.join("models");
        fs::create_dir_all(&models_dir).map_err(|e| e.to_string())?;
        let extractor = checkout.join(".venv/bin/mlxdlss-weights");
        stream_command(
            app,
            &extractor.to_string_lossy(),
            &["all", "vendor/nvidia/nvngx_dlssnr.dll", "models/"],
            Some(&checkout),
        )?;
    }

    if !dlss5::has_overlay(&probe, &checkout) {
        let _ = app.emit(
            SETUP_EVENT,
            SetupEvent::Step {
                step: "Building NROverlay.app (MLX Metal kernels)…".into(),
            },
        );
        stream_command(app, "/bin/bash", &[dlss5::BUILD_SCRIPT], Some(&checkout))?;
    }

    Ok(())
}
