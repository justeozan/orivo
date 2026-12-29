//! Tracking a running game (or its launcher) and bringing Orivo back when it closes.
//!
//! Orivo starts games in several ways:
//! - directly owned processes (local binaries, `.app` bundles, emulators,
//!   non-stream runners, nxnative builds, Wine / Whisky / Epic-on-macOS);
//! - store-client hand-offs (`steam://`, `com.epicgames.launcher://`, GOG
//!   Galaxy, Ubisoft Connect, Microsoft Store, `.url` / `.lnk` shortcuts) and
//!   `Steam.exe -applaunch` inside Whisky, where Orivo does not own the game's
//!   final process directly.
//!
//! In every case, this module:
//! - tracks the process (plus its descendants, its install folder / command
//!   line, and — when no install folder is known — the launcher it opened);
//! - announces `starting` -> `running` -> `ended` through `game-session` and
//!   keeps an active-session snapshot so the UI always knows whether a game is
//!   currently running;
//! - confirms exit over a short debounce window so a bootstrapper or launcher
//!   handing off to the real game executable never prematurely closes the
//!   session;
//! - records play time once the session finishes and brings Orivo back to the
//!   front when no other tracked game is still running.

use crate::launcher::GameProcess;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter};

/// Lifecycle event emitted to the main window for every tracked game session.
pub const GAME_SESSION_EVENT: &str = "game-session";

/// Polling cadence while waiting for an external launcher to start a game.
const EXTERNAL_START_POLL: Duration = Duration::from_millis(750);
/// Longest wait for an external store client (Steam, Epic, etc.) to spawn the
/// game process before giving up cleanly.
const EXTERNAL_START_TIMEOUT: Duration = Duration::from_secs(120);
/// Polling cadence while an owned process or detected game is running.
const OWNED_POLL: Duration = Duration::from_millis(500);
const EXTERNAL_RUN_POLL: Duration = Duration::from_millis(1_000);
/// Confirmation window after the last matching process disappears, so a
/// launcher closing right before spawning the real game binary never triggers
/// a false exit.
const OWNED_EXIT_DEBOUNCE: Duration = Duration::from_millis(2_500);
const EXTERNAL_EXIT_DEBOUNCE: Duration = Duration::from_millis(3_000);

/// Background helpers, store clients and Wine system daemons that must never
/// be mistaken for a running game process.
const IGNORED_PROCESS_NAMES: &[&str] = &[
    // Steam client & helpers (reaper is handled explicitly via AppId=<id>)
    "steam",
    "steam.exe",
    "steam_osx",
    "steamwebhelper",
    "steamwebhelper.exe",
    "steamservice",
    "steamservice.exe",
    "steamerrorreporter",
    "steamerrorreporter.exe",
    "gameoverlayui",
    "gameoverlayui.exe",
    "fossilize_replay",
    "fos_helper",
    // Epic / GOG / Ubisoft helpers
    "epicgameslauncher",
    "epicgameslauncher.exe",
    "epicwebhelper",
    "epicwebhelper.exe",
    "eosoverlayrenderer-win64-shipping.exe",
    "eosoverlayrenderer-win32-shipping.exe",
    "galaxyclient",
    "galaxyclient.exe",
    "galaxyclient helper",
    "galaxyclientservice.exe",
    "galaxycommunication.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "ubisoftgamelauncher.exe",
    "uplaywebcore.exe",
    // Wine / Whisky background prefix daemons
    "wineserver",
    "services.exe",
    "winedevice.exe",
    "plugplay.exe",
    "svchost.exe",
    "rpcss.exe",
    "conhost.exe",
    "tabtip.exe",
    "start.exe",
    "wineboot.exe",
    "rundll32.exe",
    // Crash reporters & installers / openers
    "crashhandler",
    "crashhandler.exe",
    "crashpad_handler",
    "crashpad_handler.exe",
    "crashreporter",
    "crashreporter.exe",
    "ue4prereqsetup_x64.exe",
    "vc_redist.x64.exe",
    "dxsetup.exe",
    "unins000.exe",
    "uninstall.exe",
    "bsdtar",
    "open",
    "xdg-open",
];

/// Executable basenames too generic to match by name alone (they are still
/// matched when running from a known `install_dirs` path or as a descendant).
const GENERIC_EXECUTABLE_NAMES: &[&str] = &[
    "game",
    "game.exe",
    "launcher",
    "launcher.exe",
    "bootstrap",
    "bootstrap.exe",
    "setup",
    "setup.exe",
    "start",
    "start.exe",
    "play",
    "play.exe",
    "wine",
    "wine64",
    "wine64-preloader",
    "wine-preloader",
    "explorer.exe",
    "cmd.exe",
    "powershell.exe",
    "sh",
    "bash",
    "zsh",
    "python",
    "python3",
    "java",
    "javaw.exe",
    "electron",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum GameSessionState {
    Starting,
    Running,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameSessionEvent {
    pub game_id: String,
    pub state: GameSessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
}

/// Presentation-safe view returned by `active_game_session`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveGameSessionView {
    pub game_id: String,
    pub state: GameSessionState,
}

/// One running OS process captured by `snapshot_processes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub exe_path: Option<PathBuf>,
    pub bundle_path: Option<PathBuf>,
    pub name: String,
    pub cmdline: Option<String>,
}

/// Fallback when Orivo hands off to a launcher without knowing the game's
/// local install directory (for example GOG Galaxy, Ubisoft Connect, or a
/// launcher shortcut).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LauncherFallback {
    /// Lowercase process basenames (or bundle names) identifying the launcher.
    pub process_names: Vec<String>,
}

/// Pure specification describing how to recognize a game's process(es).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameTrackSpec {
    /// Directories whose executables (or processes whose command line points
    /// inside them) belong to this game.
    pub install_dirs: Vec<PathBuf>,
    /// Normalized lowercase substrings matched against process command lines
    /// (for example Wine relative paths `steamapps/common/hades/`).
    pub cmdline_needles: Vec<String>,
    /// Steam AppID when launched via Steam (`AppId=<id>` on Unix, plus
    /// `HKCU\Software\Valve\Steam\Apps\<id>\Running` on Windows).
    pub steam_app_id: Option<u32>,
    /// Specific non-generic executable filenames (lowercase) known for this
    /// game — used as fallback when OS permissions hide the full path (e.g.
    /// anti-cheat / elevated games on Windows).
    pub executable_names: Vec<String>,
    /// Optional launcher fallback when no game-specific directory is known.
    pub launcher_fallback: Option<LauncherFallback>,
}

impl GameTrackSpec {
    pub fn for_direct(executable: Option<&Path>, install_dir: Option<&Path>) -> Self {
        let mut spec = Self::default();
        if let Some(dir) = install_dir
            && is_specific_install_dir(dir)
        {
            spec.install_dirs.push(dir.to_path_buf());
        }
        if let Some(exe) = executable {
            if let Some(bundle) = enclosing_app_bundle(exe) {
                spec.install_dirs.push(bundle);
            }
            if let Some(name) = specific_executable_name(exe) {
                spec.executable_names.push(name);
            }
        }
        spec.dedup();
        spec
    }

    pub fn for_wine(executable: &Path, install_dir: Option<&Path>) -> Self {
        let mut spec = Self::default();
        let dir = install_dir
            .filter(|dir| is_specific_install_dir(dir))
            .or_else(|| executable.parent().filter(|parent| is_specific_install_dir(parent)));
        if let Some(dir) = dir {
            spec.install_dirs.push(dir.to_path_buf());
            if let Some(tail) = trailing_path_needle(dir, 2) {
                spec.cmdline_needles.push(tail);
            }
        }
        if let Some(name) = specific_executable_name(executable) {
            spec.executable_names.push(name);
        }
        spec.dedup();
        spec
    }

    pub fn for_steam(app_id: u32, installation_path: Option<&Path>) -> Self {
        let mut spec = Self {
            steam_app_id: Some(app_id),
            launcher_fallback: Some(LauncherFallback::steam()),
            ..Self::default()
        };
        if let Some(dir) = installation_path
            && is_specific_install_dir(dir)
        {
            spec.install_dirs.push(dir.to_path_buf());
            if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
                let needle = format!("steamapps/common/{}/", name.to_ascii_lowercase());
                spec.cmdline_needles.push(needle);
            }
        }
        spec.dedup();
        spec
    }

    pub fn for_steam_macos_whisky(_app_id: u32, game_dir: &Path, install_dir_name: &str) -> Self {
        let mut spec = Self::default();
        if is_specific_install_dir(game_dir) {
            spec.install_dirs.push(game_dir.to_path_buf());
        }
        if !install_dir_name.trim().is_empty() {
            spec.cmdline_needles.push(format!(
                "steamapps/common/{}/",
                normalize_slashes(install_dir_name)
                    .trim_matches('/')
                    .to_ascii_lowercase()
            ));
        }
        spec.dedup();
        spec
    }

    pub fn for_epic(install_location: Option<&Path>, launch_executable: Option<&str>) -> Self {
        let mut spec = Self {
            launcher_fallback: Some(LauncherFallback::epic()),
            ..Self::default()
        };
        if let Some(dir) = install_location
            && is_specific_install_dir(dir)
        {
            spec.install_dirs.push(dir.to_path_buf());
            if let Some(tail) = trailing_path_needle(dir, 2) {
                spec.cmdline_needles.push(tail);
            }
        }
        if let Some(exe) = launch_executable
            && let Some(name) = specific_executable_name(Path::new(exe))
        {
            spec.executable_names.push(name);
        }
        spec.dedup();
        spec
    }

    pub fn for_provider(provider: &str, app_ref: &str) -> Self {
        match provider {
            "epic" => {
                let app_name = app_ref.rsplit(':').next().unwrap_or(app_ref);
                let install = crate::epic_install::installations().remove(app_name);
                Self::for_epic(
                    install.as_ref().map(|i| i.install_location.as_path()),
                    install
                        .as_ref()
                        .and_then(|i| i.launch_executable.as_deref()),
                )
            }
            "gog" => Self {
                launcher_fallback: Some(LauncherFallback::gog()),
                ..Self::default()
            },
            "ubisoft" => Self {
                launcher_fallback: Some(LauncherFallback::ubisoft()),
                ..Self::default()
            },
            "microsoft-store" => {
                let mut spec = Self::default();
                let package_prefix = app_ref.split('_').next().unwrap_or(app_ref).trim();
                if package_prefix.len() >= 4 {
                    spec.cmdline_needles
                        .push(format!("windowsapps/{}", package_prefix.to_ascii_lowercase()));
                }
                spec
            }
            _ => Self::default(),
        }
    }

    pub fn for_shortcut(path: &Path) -> Self {
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("url"))
            && let Some(url) = crate::shortcut::launcher_url(path)
        {
            if let Some(link) = crate::shortcut::store_link(&url) {
                return match link {
                    crate::shortcut::StoreLink::Steam(app_id) => Self::for_steam(app_id, None),
                    crate::shortcut::StoreLink::Epic(app_name) => {
                        Self::for_provider("epic", &app_name)
                    }
                };
            }
            let scheme = url
                .split_once("://")
                .map(|(s, _)| s.to_ascii_lowercase())
                .unwrap_or_default();
            return match scheme.as_str() {
                "goggalaxy" => Self::for_provider("gog", ""),
                "uplay" => Self::for_provider("ubisoft", ""),
                "battlenet" => Self {
                    launcher_fallback: Some(LauncherFallback {
                        process_names: vec!["battle.net".into(), "battle.net.exe".into()],
                    }),
                    ..Self::default()
                },
                "origin" | "origin2" => Self {
                    launcher_fallback: Some(LauncherFallback {
                        process_names: vec![
                            "eadesktop.exe".into(),
                            "ea app".into(),
                            "origin".into(),
                            "origin.exe".into(),
                        ],
                    }),
                    ..Self::default()
                },
                "heroic" => Self {
                    launcher_fallback: Some(LauncherFallback {
                        process_names: vec!["heroic".into(), "heroic.exe".into()],
                    }),
                    ..Self::default()
                },
                "itch" => Self {
                    launcher_fallback: Some(LauncherFallback {
                        process_names: vec!["itch".into(), "itch.exe".into()],
                    }),
                    ..Self::default()
                },
                _ => Self::default(),
            };
        }
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Some(link) = crate::shortcut::read_shell_link(path)
        {
            return Self::for_direct(link.target.as_deref(), link.working_directory.as_deref());
        }
        Self::default()
    }

    pub fn has_tracking_signal(&self) -> bool {
        !self.install_dirs.is_empty()
            || !self.cmdline_needles.is_empty()
            || self.steam_app_id.is_some()
            || !self.executable_names.is_empty()
            || self.launcher_fallback.is_some()
    }

    fn has_game_specific_signal(&self) -> bool {
        !self.install_dirs.is_empty()
            || !self.cmdline_needles.is_empty()
            || self.steam_app_id.is_some()
            || !self.executable_names.is_empty()
    }

    fn dedup(&mut self) {
        let mut seen_dirs = HashSet::new();
        self.install_dirs
            .retain(|d| seen_dirs.insert(normalize_path_for_match(d)));
        let mut seen_needles = HashSet::new();
        for needle in &mut self.cmdline_needles {
            *needle = normalize_slashes(needle).to_ascii_lowercase();
        }
        self.cmdline_needles
            .retain(|n| !n.is_empty() && seen_needles.insert(n.clone()));
        let mut seen_names = HashSet::new();
        self.executable_names
            .retain(|n| !n.is_empty() && seen_names.insert(n.clone()));
    }
}

impl LauncherFallback {
    pub fn steam() -> Self {
        Self {
            process_names: vec!["steam".into(), "steam_osx".into(), "steam.exe".into()],
        }
    }

    pub fn epic() -> Self {
        Self {
            process_names: vec![
                "epicgameslauncher".into(),
                "epicgameslauncher.exe".into(),
                "epic games launcher".into(),
            ],
        }
    }

    pub fn gog() -> Self {
        Self {
            process_names: vec![
                "gog galaxy".into(),
                "galaxyclient".into(),
                "galaxyclient.exe".into(),
            ],
        }
    }

    pub fn ubisoft() -> Self {
        Self {
            process_names: vec![
                "upc.exe".into(),
                "ubisoftconnect.exe".into(),
                "ubisoftgamelauncher.exe".into(),
            ],
        }
    }

    fn matches(&self, process: &ProcessInfo) -> bool {
        let name = process_basename(process);
        if self.process_names.iter().any(|candidate| candidate == &name) {
            return true;
        }
        if let Some(bundle) = process.bundle_path.as_deref()
            && let Some(stem) = bundle.file_stem().and_then(|s| s.to_str())
        {
            let stem_lower = stem.to_ascii_lowercase();
            if self
                .process_names
                .iter()
                .any(|candidate| candidate == &stem_lower)
            {
                return true;
            }
        }
        false
    }
}

/// Pure stateful process tracker used by both owned-child and external-launcher
/// watchers. All matching and exit-debounce logic lives here so it can be
/// unit-tested deterministically without spawning real OS processes.
#[derive(Debug)]
pub struct SessionMatcher {
    spec: GameTrackSpec,
    normalized_dirs: Vec<String>,
    /// PIDs already alive before this game launched; never latched onto by
    /// loose heuristics (executable-name or launcher-child fallbacks).
    preexisting_pids: HashSet<u32>,
    /// PIDs of the store launcher that were already running before launch.
    preexisting_launcher_pids: HashSet<u32>,
    /// PIDs we have positively associated with this session (owned child +
    /// discovered descendants + matched game processes), mapped to their
    /// lowercase basename so a recycled OS PID is never confused with the game.
    tracked_pids: HashMap<u32, String>,
    /// Whether the launcher itself was started fresh by this launch (fallback
    /// only when we have no game-specific install directory / app id).
    tracked_launcher_pids: HashMap<u32, String>,
    seen_running: bool,
    missing_since: Option<Instant>,
    exit_debounce: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchStep {
    /// Still waiting for the game process to appear (external launches).
    Waiting,
    /// Game is actively running (or within its short exit-confirmation window).
    Running,
    /// Game was running and has now cleanly exited past the debounce window.
    Exited,
}

impl SessionMatcher {
    pub fn new(
        spec: GameTrackSpec,
        initial_snapshot: &[ProcessInfo],
        owned_pid: Option<u32>,
        exit_debounce: Duration,
    ) -> Self {
        let normalized_dirs = spec
            .install_dirs
            .iter()
            .map(|dir| normalize_path_for_match(dir))
            .filter(|dir| !dir.is_empty())
            .collect();
        let preexisting_pids: HashSet<u32> = initial_snapshot.iter().map(|p| p.pid).collect();
        let preexisting_launcher_pids: HashSet<u32> = spec
            .launcher_fallback
            .as_ref()
            .map(|fallback| {
                initial_snapshot
                    .iter()
                    .filter(|p| fallback.matches(p))
                    .map(|p| p.pid)
                    .collect()
            })
            .unwrap_or_default();
        let mut tracked_pids = HashMap::new();
        if let Some(pid) = owned_pid {
            let name = initial_snapshot
                .iter()
                .find(|p| p.pid == pid)
                .map(process_basename)
                .unwrap_or_default();
            tracked_pids.insert(pid, name);
        }
        Self {
            spec,
            normalized_dirs,
            preexisting_pids,
            preexisting_launcher_pids,
            tracked_pids,
            tracked_launcher_pids: HashMap::new(),
            seen_running: owned_pid.is_some(),
            missing_since: None,
            exit_debounce,
        }
    }

    /// Advance the matcher with a fresh process snapshot, whether the owned
    /// child handle (if any) is still alive, and an optional external boolean
    /// (e.g. Steam's Windows registry `Running` flag).
    pub fn poll(
        &mut self,
        now: Instant,
        owned_alive: bool,
        external_running_hint: bool,
        snapshot: &[ProcessInfo],
    ) -> MatchStep {
        let by_pid: HashMap<u32, &ProcessInfo> = snapshot.iter().map(|p| (p.pid, p)).collect();

        // 1. Prune tracked PIDs that exited (or whose PID was recycled for an
        //    unrelated executable).
        self.tracked_pids.retain(|pid, expected_name| {
            let Some(proc_info) = by_pid.get(pid) else {
                return false;
            };
            let current_name = process_basename(proc_info);
            if expected_name.is_empty() {
                *expected_name = current_name;
                return true;
            }
            *expected_name == current_name
        });
        self.tracked_launcher_pids.retain(|pid, expected_name| {
            let Some(proc_info) = by_pid.get(pid) else {
                return false;
            };
            *expected_name == process_basename(proc_info)
        });

        // 2. Discover descendants of already-tracked game PIDs (handles
        //    bootstrappers / wrappers that spawn the real game and exit).
        loop {
            let mut added = false;
            for proc_info in snapshot {
                if self.tracked_pids.contains_key(&proc_info.pid) {
                    continue;
                }
                if let Some(ppid) = proc_info.ppid
                    && self.tracked_pids.contains_key(&ppid)
                    && !is_ignored_process(proc_info)
                {
                    self.tracked_pids
                        .insert(proc_info.pid, process_basename(proc_info));
                    added = true;
                }
            }
            if !added {
                break;
            }
        }

        // 3. Match processes by game-specific signals: install dir, command
        //    line needles, Steam AppId, or specific non-generic executable name.
        for proc_info in snapshot {
            if self.tracked_pids.contains_key(&proc_info.pid) {
                continue;
            }
            if self.matches_game_process(proc_info) {
                self.tracked_pids
                    .insert(proc_info.pid, process_basename(proc_info));
            }
        }

        // 4. Launcher fallback when we have no game-specific signal at all (for
        //    example GOG Galaxy / Ubisoft Connect / shortcut without a known
        //    install directory):
        //    - If the launcher was NOT running before launch, track the newly
        //      started launcher process (and its children) until it closes.
        //    - If the launcher WAS already running before launch, track any NEW
        //      non-helper child process spawned by the launcher.
        if !self.spec.has_game_specific_signal()
            && let Some(fallback) = self.spec.launcher_fallback.as_ref()
        {
            if self.preexisting_launcher_pids.is_empty() {
                for proc_info in snapshot {
                    if !self.preexisting_pids.contains(&proc_info.pid)
                        && fallback.matches(proc_info)
                    {
                        self.tracked_launcher_pids
                            .insert(proc_info.pid, process_basename(proc_info));
                    }
                }
                // Also adopt any non-helper child launched by that fresh launcher.
                for proc_info in snapshot {
                    if !self.preexisting_pids.contains(&proc_info.pid)
                        && !self.tracked_pids.contains_key(&proc_info.pid)
                        && let Some(ppid) = proc_info.ppid
                        && self.tracked_launcher_pids.contains_key(&ppid)
                        && !is_ignored_process(proc_info)
                    {
                        self.tracked_pids
                            .insert(proc_info.pid, process_basename(proc_info));
                    }
                }
            } else {
                for proc_info in snapshot {
                    if !self.preexisting_pids.contains(&proc_info.pid)
                        && !self.tracked_pids.contains_key(&proc_info.pid)
                        && let Some(ppid) = proc_info.ppid
                        && self.preexisting_launcher_pids.contains(&ppid)
                        && !is_ignored_process(proc_info)
                    {
                        self.tracked_pids
                            .insert(proc_info.pid, process_basename(proc_info));
                    }
                }
            }
        }

        let active_now = owned_alive
            || external_running_hint
            || !self.tracked_pids.is_empty()
            || !self.tracked_launcher_pids.is_empty();

        if active_now {
            self.seen_running = true;
            self.missing_since = None;
            return MatchStep::Running;
        }

        if !self.seen_running {
            return MatchStep::Waiting;
        }

        match self.missing_since {
            None => {
                self.missing_since = Some(now);
                if self.exit_debounce.is_zero() {
                    MatchStep::Exited
                } else {
                    MatchStep::Running
                }
            }
            Some(since) if now.duration_since(since) >= self.exit_debounce => MatchStep::Exited,
            Some(_) => MatchStep::Running,
        }
    }

    fn matches_game_process(&self, proc_info: &ProcessInfo) -> bool {
        // Steam's `reaper SteamLaunch AppId=<id>` only lives for the duration
        // of that specific game; check it before generic helper filtering.
        if let Some(app_id) = self.spec.steam_app_id
            && let Some(cmdline) = proc_info.cmdline.as_deref()
            && cmdline_has_steam_app_id(cmdline, app_id)
        {
            return true;
        }

        if is_ignored_process(proc_info) {
            return false;
        }

        let exe_norm = proc_info
            .exe_path
            .as_deref()
            .map(normalize_path_for_match);
        let bundle_norm = proc_info
            .bundle_path
            .as_deref()
            .map(normalize_path_for_match);
        let cmd_norm = proc_info
            .cmdline
            .as_deref()
            .map(|c| normalize_slashes(c).to_ascii_lowercase());

        for dir in &self.normalized_dirs {
            if exe_norm
                .as_deref()
                .is_some_and(|exe| path_within_dir(exe, dir))
                || bundle_norm
                    .as_deref()
                    .is_some_and(|bundle| path_within_dir(bundle, dir))
                || cmd_norm
                    .as_deref()
                    .is_some_and(|cmd| cmdline_contains_dir(cmd, dir))
            {
                return true;
            }
        }

        if let Some(cmd) = cmd_norm.as_deref()
            && self
                .spec
                .cmdline_needles
                .iter()
                .any(|needle| cmd.contains(needle.as_str()))
        {
            return true;
        }

        // Executable-name fallback: only for newly-spawned processes (or when
        // OS security hides the full executable path on elevated/anti-cheat
        // binaries), never for generic names or processes already running
        // before launch.
        if !self.spec.executable_names.is_empty() && !self.preexisting_pids.contains(&proc_info.pid)
        {
            let name = process_basename(proc_info);
            if self
                .spec
                .executable_names
                .iter()
                .any(|candidate| candidate == &name)
            {
                return true;
            }
        }

        false
    }
}

// ---------------------------------------------------------------------------
// Active session registry & window restoration
// ---------------------------------------------------------------------------

struct ActiveSession {
    run_id: u64,
    game_id: String,
    state: GameSessionState,
    cancelled: std::sync::Arc<AtomicBool>,
}

static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

fn registry() -> &'static Mutex<Vec<ActiveSession>> {
    static REGISTRY: OnceLock<Mutex<Vec<ActiveSession>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// Snapshot of the most recent active (starting or running) tracked game
/// session, for the frontend to sync on boot.
pub fn active_session() -> Option<ActiveGameSessionView> {
    let guard = registry().lock().ok()?;
    guard.last().map(|entry| ActiveGameSessionView {
        game_id: entry.game_id.clone(),
        state: entry.state,
    })
}

fn register_session(game_id: &str, state: GameSessionState) -> (u64, std::sync::Arc<AtomicBool>) {
    let run_id = NEXT_RUN.fetch_add(1, Ordering::Relaxed);
    let cancelled = std::sync::Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = registry().lock() {
        // Supersede any stale watcher for the exact same game id so two
        // watchers cannot double-count play time or fight over state.
        for existing in guard.iter() {
            if existing.game_id == game_id {
                existing.cancelled.store(true, Ordering::Relaxed);
            }
        }
        guard.retain(|existing| existing.game_id != game_id);
        guard.push(ActiveSession {
            run_id,
            game_id: game_id.to_owned(),
            state,
            cancelled: std::sync::Arc::clone(&cancelled),
        });
    }
    (run_id, cancelled)
}

fn update_session_state(run_id: u64, state: GameSessionState) {
    if let Ok(mut guard) = registry().lock()
        && let Some(entry) = guard.iter_mut().find(|entry| entry.run_id == run_id)
    {
        entry.state = state;
    }
}

/// Remove `run_id` from the registry and return `true` if no other tracked
/// game session remains active.
fn finish_session(run_id: u64) -> bool {
    if let Ok(mut guard) = registry().lock() {
        guard.retain(|entry| entry.run_id != run_id);
        guard.is_empty()
    } else {
        true
    }
}

fn emit_session(app: &AppHandle, game_id: &str, state: GameSessionState, seconds: Option<u64>) {
    let _ = app.emit_to(
        crate::MAIN_WINDOW_LABEL,
        GAME_SESSION_EVENT,
        GameSessionEvent {
            game_id: game_id.to_owned(),
            state,
            seconds,
        },
    );
}

/// Bring Orivo back to the front after a tracked game (or stream) closes.
pub fn come_back(app: &AppHandle) {
    crate::stream_session::cover(app, false);
    #[cfg(target_os = "macos")]
    {
        let _ = app.show();
        let app_for_activate = app.clone();
        let _ = app.run_on_main_thread(move || {
            activate_self_macos();
            let _ = app_for_activate;
        });
    }
    #[cfg(desktop)]
    {
        use tauri::Manager;
        if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW_LABEL) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    #[cfg(mobile)]
    let _ = app;
}

#[cfg(target_os = "macos")]
fn activate_self_macos() {
    use objc2::{class, msg_send, runtime::AnyObject};
    // NSApplicationActivateAllWindows | NSApplicationActivateIgnoringOtherApps
    const ACTIVATE_OPTIONS: usize = (1 << 0) | (1 << 1);
    unsafe {
        let current: *mut AnyObject = msg_send![
            class!(NSRunningApplication),
            currentApplication
        ];
        if !current.is_null() {
            let _: bool = msg_send![current, activateWithOptions: ACTIVATE_OPTIONS];
        }
    }
}

// ---------------------------------------------------------------------------
// Public entry points for desktop launch watchers
// ---------------------------------------------------------------------------

/// Follow a game process Orivo spawned directly (local app/binary, emulator,
/// non-stream runner). Tracks `child`, its descendants, and `spec` (so a
/// bootstrapper/launcher that spawns the real game and exits is followed to
/// completion), records play time, notifies the WebView, and brings Orivo back
/// when the game closes.
pub fn watch_owned(
    app: AppHandle,
    game_id: String,
    mut child: GameProcess,
    spec: GameTrackSpec,
    record: fn(&AppHandle, &str, Instant),
) {
    let started = Instant::now();
    let owned_pid = child.id();
    let initial = snapshot_processes();
    let (run_id, cancelled) = register_session(&game_id, GameSessionState::Running);
    emit_session(&app, &game_id, GameSessionState::Running, None);

    thread::spawn(move || {
        let mut matcher = SessionMatcher::new(spec, &initial, owned_pid, OWNED_EXIT_DEBOUNCE);
        let mut owned_alive = true;
        loop {
            if cancelled.load(Ordering::Relaxed) {
                if owned_alive {
                    let _ = child.wait();
                }
                return;
            }
            if owned_alive {
                owned_alive = matches!(child.try_wait(), Ok(false));
            }
            let snapshot = snapshot_processes();
            let step = matcher.poll(Instant::now(), owned_alive, false, &snapshot);
            if step == MatchStep::Exited {
                break;
            }
            thread::sleep(OWNED_POLL);
        }
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        record(&app, &game_id, started);
        let seconds = Some(started.elapsed().as_secs());
        let no_other_active = finish_session(run_id);
        emit_session(&app, &game_id, GameSessionState::Ended, seconds);
        if no_other_active {
            come_back(&app);
        }
    });
}

/// Follow a game launched via an external store client or launcher (`steam://`,
/// Epic Games Launcher, `Steam.exe -applaunch` in Whisky, GOG, Ubisoft,
/// Microsoft Store, `.url`/`.lnk` shortcuts).
///
/// `prelaunch_snapshot` MUST be captured immediately *before* dispatching the
/// launch request so newly spawned game/launcher processes can be told apart
/// from anything already running.
pub fn watch_external(
    app: AppHandle,
    game_id: String,
    spec: GameTrackSpec,
    prelaunch_snapshot: Vec<ProcessInfo>,
    record: fn(&AppHandle, &str, Instant),
) {
    if !cfg!(desktop) || !spec.has_tracking_signal() {
        return;
    }
    let watch_started = Instant::now();
    let (run_id, cancelled) = register_session(&game_id, GameSessionState::Starting);
    emit_session(&app, &game_id, GameSessionState::Starting, None);

    thread::spawn(move || {
        let mut matcher = SessionMatcher::new(
            spec.clone(),
            &prelaunch_snapshot,
            None,
            EXTERNAL_EXIT_DEBOUNCE,
        );
        let mut running_since: Option<Instant> = None;

        loop {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let now = Instant::now();
            let snapshot = snapshot_processes();
            let steam_hint = spec
                .steam_app_id
                .and_then(steam_windows_app_running)
                .unwrap_or(false);

            match matcher.poll(now, false, steam_hint, &snapshot) {
                MatchStep::Waiting => {
                    if now.duration_since(watch_started) >= EXTERNAL_START_TIMEOUT {
                        let _ = finish_session(run_id);
                        emit_session(&app, &game_id, GameSessionState::Ended, None);
                        return;
                    }
                    thread::sleep(EXTERNAL_START_POLL);
                }
                MatchStep::Running => {
                    if running_since.is_none() {
                        running_since = Some(now);
                        update_session_state(run_id, GameSessionState::Running);
                        emit_session(&app, &game_id, GameSessionState::Running, None);
                    }
                    thread::sleep(EXTERNAL_RUN_POLL);
                }
                MatchStep::Exited => {
                    break;
                }
            }
        }

        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let seconds = running_since.map(|since| {
            record(&app, &game_id, since);
            since.elapsed().as_secs()
        });
        let no_other_active = finish_session(run_id);
        emit_session(&app, &game_id, GameSessionState::Ended, seconds);
        if running_since.is_some() && no_other_active {
            come_back(&app);
        }
    });
}

/// Wait for any remaining descendant / install-dir game processes after an
/// already-tracked owned process (like Wine or nxnative) has exited, then
/// finish the session and bring Orivo back if no other game is active.
pub fn register_managed_session(game_id: &str) -> (u64, std::sync::Arc<AtomicBool>) {
    register_session(game_id, GameSessionState::Running)
}

pub fn announce_managed_running(app: &AppHandle, run_id: u64, game_id: &str) {
    update_session_state(run_id, GameSessionState::Running);
    emit_session(app, game_id, GameSessionState::Running, None);
}

pub fn complete_managed_session(
    app: &AppHandle,
    run_id: u64,
    game_id: &str,
    seconds: Option<u64>,
    bring_back: bool,
) {
    let no_other_active = finish_session(run_id);
    emit_session(app, game_id, GameSessionState::Ended, seconds);
    if bring_back && no_other_active {
        come_back(app);
    }
}

/// Keep waiting after an owned launcher/Wine child has exited whenever a
/// descendant or install-dir game process is still running, confirmed past
/// `OWNED_EXIT_DEBOUNCE`.
pub fn wait_for_remaining_processes(
    matcher: &mut SessionMatcher,
    cancelled: &AtomicBool,
) {
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return;
        }
        let snapshot = snapshot_processes();
        if matcher.poll(Instant::now(), false, false, &snapshot) == MatchStep::Exited {
            return;
        }
        thread::sleep(OWNED_POLL);
    }
}

// ---------------------------------------------------------------------------
// Path & matching helpers
// ---------------------------------------------------------------------------

fn normalize_slashes(value: &str) -> String {
    value.replace('\\', "/")
}

fn normalize_path_for_match(path: &Path) -> String {
    let normalized = normalize_slashes(&path.to_string_lossy());
    let trimmed = normalized.trim_end_matches('/');
    trimmed.to_ascii_lowercase()
}

fn path_within_dir(path_norm: &str, dir_norm: &str) -> bool {
    if path_norm == dir_norm {
        return true;
    }
    path_norm
        .strip_prefix(dir_norm)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn cmdline_contains_dir(cmd_norm: &str, dir_norm: &str) -> bool {
    let mut start = 0;
    while let Some(offset) = cmd_norm[start..].find(dir_norm) {
        let idx = start + offset;
        let end = idx + dir_norm.len();
        let after = cmd_norm.as_bytes().get(end).copied();
        if matches!(after, None | Some(b'/') | Some(b' ') | Some(b'"') | Some(b'\'')) {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// Match `AppId=<id>` (case-insensitive) in a command line with strict digit
/// boundaries so `AppId=10` never matches `AppId=100`.
pub fn cmdline_has_steam_app_id(cmdline: &str, app_id: u32) -> bool {
    let needle = format!("appid={app_id}");
    let lower = cmdline.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut start = 0;
    while let Some(offset) = lower[start..].find(&needle) {
        let idx = start + offset;
        let end = idx + needle.len();
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_digit();
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

fn process_basename(process: &ProcessInfo) -> String {
    if let Some(name) = process
        .exe_path
        .as_deref()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
    {
        return name.to_ascii_lowercase();
    }
    process.name.trim().to_ascii_lowercase()
}

fn is_ignored_process(process: &ProcessInfo) -> bool {
    let name = process_basename(process);
    if IGNORED_PROCESS_NAMES.iter().any(|ignored| *ignored == name) {
        return true;
    }
    // `explorer.exe` in Wine is normally a background daemon, EXCEPT when
    // Wine runs a game directly through `explorer /desktop=Orivo,... <game>`.
    if name == "explorer.exe"
        && !process
            .cmdline
            .as_deref()
            .is_some_and(|c| c.to_ascii_lowercase().contains("/desktop=orivo"))
    {
        return true;
    }
    false
}

fn specific_executable_name(path: &Path) -> Option<String> {
    let normalized = normalize_slashes(&path.to_string_lossy());
    let name = normalized
        .rsplit('/')
        .next()?
        .trim()
        .to_ascii_lowercase();
    if name.len() < 3
        || GENERIC_EXECUTABLE_NAMES.iter().any(|g| *g == name)
        || IGNORED_PROCESS_NAMES.iter().any(|g| *g == name)
    {
        return None;
    }
    Some(name)
}

fn enclosing_app_bundle(path: &Path) -> Option<PathBuf> {
    let mut current = Some(path);
    while let Some(candidate) = current {
        if candidate
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            return Some(candidate.to_path_buf());
        }
        current = candidate.parent();
    }
    None
}

/// Refuse overly broad directories (`/`, `/Applications`, `/usr/bin`, home root)
/// so an unrelated app can never match by directory prefix.
fn is_specific_install_dir(dir: &Path) -> bool {
    let norm = normalize_path_for_match(dir);
    if norm.is_empty() || norm == "/" {
        return false;
    }
    let components: Vec<&str> = norm.split('/').filter(|part| !part.is_empty()).collect();
    if components.len() < 2 {
        return false;
    }
    // `/Applications` or `C:/Program Files` alone is too broad, whereas
    // `/Applications/Hades.app` or `C:/Games/Hades` has >= 2 specific parts.
    if matches!(
        norm.as_str(),
        "/applications" | "/usr/bin" | "/usr/local/bin" | "/tmp" | "/var/tmp"
    ) {
        return false;
    }
    true
}

fn trailing_path_needle(dir: &Path, count: usize) -> Option<String> {
    let norm = normalize_path_for_match(dir);
    let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() < count {
        return None;
    }
    let tail = parts[parts.len() - count..].join("/");
    (tail.len() >= 6).then(|| format!("{tail}/"))
}

// ---------------------------------------------------------------------------
// Cross-platform OS process enumeration
// ---------------------------------------------------------------------------

/// Capture a best-effort snapshot of currently running processes on this OS.
pub fn snapshot_processes() -> Vec<ProcessInfo> {
    #[cfg(target_os = "macos")]
    {
        macos::snapshot_processes()
    }
    #[cfg(target_os = "linux")]
    {
        linux::snapshot_processes()
    }
    #[cfg(target_os = "windows")]
    {
        windows::snapshot_processes()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "windows")]
fn steam_windows_app_running(app_id: u32) -> Option<bool> {
    windows::steam_app_running(app_id)
}

#[cfg(not(target_os = "windows"))]
fn steam_windows_app_running(_app_id: u32) -> Option<bool> {
    None
}

/// Parse macOS `KERN_PROCARGS2` raw bytes (`i32 argc`, NUL-terminated
/// `exec_path`, NUL padding, then `argc` NUL-terminated `argv` strings).
/// Stops strictly after `argc` arguments so process environment variables
/// (`envp`) are never read.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_procargs2(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 4 {
        return None;
    }
    let argc = i32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    if argc <= 0 || argc > 1024 {
        return None;
    }
    let rest = &bytes[4..];
    // Skip exec_path up to its terminating NUL.
    let exec_end = rest.iter().position(|&b| b == 0)?;
    let mut cursor = exec_end + 1;
    // Skip NUL padding between exec_path and argv[0].
    while cursor < rest.len() && rest[cursor] == 0 {
        cursor += 1;
    }
    let mut args = Vec::with_capacity((argc as usize).min(64));
    for _ in 0..argc {
        if cursor >= rest.len() {
            break;
        }
        let next_nul = rest[cursor..]
            .iter()
            .position(|&b| b == 0)
            .map(|rel| cursor + rel)
            .unwrap_or(rest.len());
        let arg = String::from_utf8_lossy(&rest[cursor..next_nul]).into_owned();
        if !arg.is_empty() {
            args.push(arg);
        }
        cursor = next_nul.saturating_add(1);
    }
    (!args.is_empty()).then(|| args.join(" "))
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{ProcessInfo, parse_macos_procargs2};
    use std::{collections::HashMap, ffi::CStr, path::PathBuf, ptr};

    const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;
    const MAX_PROCARGS_BYTES: usize = 32 * 1024;

    pub fn snapshot_processes() -> Vec<ProcessInfo> {
        let self_pid = std::process::id();
        let mut by_pid: HashMap<u32, ProcessInfo> = HashMap::new();

        for pid in list_all_pids() {
            if pid == 0 || pid == self_pid {
                continue;
            }
            let (ppid, comm) = bsd_info(pid);
            let exe_path = pid_path(pid);
            let cmdline = pid_cmdline(pid);
            let name = exe_path
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .or(comm)
                .unwrap_or_default();
            if name.is_empty() && exe_path.is_none() && cmdline.is_none() {
                continue;
            }
            by_pid.insert(
                pid,
                ProcessInfo {
                    pid,
                    ppid,
                    exe_path,
                    bundle_path: None,
                    name,
                    cmdline,
                },
            );
        }

        // Enrich with NSWorkspace running applications: gives `.app` bundleURL
        // and continues working inside the Mac App Store sandbox even when
        // BSD sysctls are restricted.
        for app in workspace_applications() {
            if app.pid == 0 || app.pid == self_pid {
                continue;
            }
            by_pid
                .entry(app.pid)
                .and_modify(|existing| {
                    if existing.bundle_path.is_none() {
                        existing.bundle_path = app.bundle_path.clone();
                    }
                    if existing.exe_path.is_none() {
                        existing.exe_path = app.exe_path.clone();
                    }
                    if existing.name.is_empty() {
                        existing.name = app.name.clone();
                    }
                })
                .or_insert(app);
        }

        by_pid.into_values().collect()
    }

    fn list_all_pids() -> Vec<u32> {
        let estimated = unsafe { libc::proc_listallpids(ptr::null_mut(), 0) };
        if estimated <= 0 {
            return Vec::new();
        }
        let capacity = (estimated as usize).saturating_add(64);
        let mut pids: Vec<libc::pid_t> = vec![0; capacity];
        let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
        let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if count <= 0 {
            return Vec::new();
        }
        pids.truncate((count as usize).min(pids.len()));
        pids.into_iter()
            .filter_map(|pid| u32::try_from(pid).ok().filter(|&p| p > 0))
            .collect()
    }

    fn bsd_info(pid: u32) -> (Option<u32>, Option<String>) {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        if read != size {
            return (None, None);
        }
        let ppid = (info.pbi_ppid > 0).then_some(info.pbi_ppid);
        let name = unsafe { CStr::from_ptr(info.pbi_name.as_ptr()) }
            .to_str()
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                unsafe { CStr::from_ptr(info.pbi_comm.as_ptr()) }
                    .to_str()
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_owned);
        (ppid, name)
    }

    fn pid_path(pid: u32) -> Option<PathBuf> {
        let mut buf = vec![0u8; PROC_PIDPATHINFO_MAXSIZE];
        let len = unsafe {
            libc::proc_pidpath(
                pid as libc::c_int,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
            )
        };
        if len <= 0 {
            return None;
        }
        let slice = &buf[..(len as usize).min(buf.len())];
        let path = String::from_utf8_lossy(slice);
        let trimmed = path.trim_end_matches('\0');
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
    }

    fn pid_cmdline(pid: u32) -> Option<String> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        let mut len: usize = 0;
        let query = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                ptr::null_mut(),
                &mut len,
                ptr::null_mut(),
                0,
            )
        };
        if query != 0 || len == 0 {
            return None;
        }
        len = len.min(MAX_PROCARGS_BYTES);
        let mut buf = vec![0u8; len];
        let read = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buf.as_mut_ptr().cast(),
                &mut len,
                ptr::null_mut(),
                0,
            )
        };
        if read != 0 || len == 0 {
            return None;
        }
        buf.truncate(len.min(buf.len()));
        parse_macos_procargs2(&buf)
    }

    fn workspace_applications() -> Vec<ProcessInfo> {
        use objc2::{class, msg_send, rc::autoreleasepool, runtime::AnyObject};
        use objc2_foundation::NSString;

        autoreleasepool(|_| {
            let mut result = Vec::new();
            unsafe {
                let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
                if workspace.is_null() {
                    return result;
                }
                let apps: *mut AnyObject = msg_send![workspace, runningApplications];
                if apps.is_null() {
                    return result;
                }
                let count: usize = msg_send![apps, count];
                for index in 0..count {
                    let app: *mut AnyObject = msg_send![apps, objectAtIndex: index];
                    if app.is_null() {
                        continue;
                    }
                    let pid: i32 = msg_send![app, processIdentifier];
                    let Ok(pid) = u32::try_from(pid) else {
                        continue;
                    };
                    let bundle_path = url_path_from_objc(msg_send![app, bundleURL]);
                    let exe_path = url_path_from_objc(msg_send![app, executableURL]);
                    let localized: *const NSString = msg_send![app, localizedName];
                    let name = if !localized.is_null() {
                        (*localized).to_string()
                    } else {
                        exe_path
                            .as_deref()
                            .and_then(|p| p.file_name())
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_owned()
                    };
                    result.push(ProcessInfo {
                        pid,
                        ppid: None,
                        exe_path,
                        bundle_path,
                        name,
                        cmdline: None,
                    });
                }
            }
            result
        })
    }

    unsafe fn url_path_from_objc(url: *mut objc2::runtime::AnyObject) -> Option<PathBuf> {
        use objc2::msg_send;
        use objc2_foundation::NSString;
        if url.is_null() {
            return None;
        }
        let path: *const NSString = unsafe { msg_send![url, path] };
        if path.is_null() {
            return None;
        }
        let text = unsafe { (*path).to_string() };
        (!text.is_empty()).then(|| PathBuf::from(text))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::ProcessInfo;
    use std::{fs, path::PathBuf};

    pub fn snapshot_processes() -> Vec<ProcessInfo> {
        let self_pid = std::process::id();
        let Ok(entries) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            if pid == 0 || pid == self_pid {
                continue;
            }
            let proc_dir = entry.path();
            let exe_path = fs::read_link(proc_dir.join("exe")).ok();
            let cmdline = fs::read(proc_dir.join("cmdline")).ok().and_then(|bytes| {
                if bytes.is_empty() {
                    return None;
                }
                let args: Vec<String> = bytes
                    .split(|&b| b == 0)
                    .filter(|part| !part.is_empty())
                    .map(|part| String::from_utf8_lossy(part).into_owned())
                    .collect();
                (!args.is_empty()).then(|| args.join(" "))
            });
            let (ppid, comm) = fs::read_to_string(proc_dir.join("stat"))
                .ok()
                .map(|stat| parse_linux_stat(&stat))
                .unwrap_or((None, None));
            let name = exe_path
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(str::to_owned)
                .or(comm)
                .unwrap_or_default();
            if name.is_empty() && exe_path.is_none() && cmdline.is_none() {
                continue;
            }
            out.push(ProcessInfo {
                pid,
                ppid,
                exe_path,
                bundle_path: None,
                name,
                cmdline,
            });
        }
        out
    }

    pub(super) fn parse_linux_stat(stat: &str) -> (Option<u32>, Option<String>) {
        let Some(open) = stat.find('(') else {
            return (None, None);
        };
        let Some(close) = stat.rfind(')') else {
            return (None, None);
        };
        let comm = (close > open + 1).then(|| stat[open + 1..close].to_owned());
        let rest = stat.get(close + 1..).unwrap_or_default();
        // Fields after `)`: state (0), ppid (1)
        let ppid = rest
            .split_whitespace()
            .nth(1)
            .and_then(|token| token.parse::<u32>().ok())
            .filter(|&p| p > 0);
        (ppid, comm)
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::ProcessInfo;
    use std::{ffi::OsString, os::windows::ffi::{OsStrExt, OsStringExt}, path::PathBuf, ptr};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Registry::{HKEY_CURRENT_USER, KEY_READ, REG_DWORD, RegCloseKey, RegOpenKeyExW, RegQueryValueExW},
            Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        },
    };

    pub fn snapshot_processes() -> Vec<ProcessInfo> {
        let self_pid = std::process::id();
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return Vec::new();
        }
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut out = Vec::new();

        if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
            loop {
                let pid = entry.th32ProcessID;
                if pid != 0 && pid != self_pid {
                    let ppid = (entry.th32ParentProcessID > 0).then_some(entry.th32ParentProcessID);
                    let name_len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let name = OsString::from_wide(&entry.szExeFile[..name_len])
                        .to_string_lossy()
                        .into_owned();
                    let exe_path = query_process_image_path(pid);
                    out.push(ProcessInfo {
                        pid,
                        ppid,
                        exe_path,
                        bundle_path: None,
                        name,
                        cmdline: None,
                    });
                }
                if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                    break;
                }
            }
        }
        unsafe { CloseHandle(snapshot) };
        out
    }

    fn query_process_image_path(pid: u32) -> Option<PathBuf> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
        unsafe { CloseHandle(handle) };
        if ok == 0 || size == 0 {
            return None;
        }
        buf.truncate(size as usize);
        Some(PathBuf::from(OsString::from_wide(&buf)))
    }

    /// Read Steam's official `HKCU\Software\Valve\Steam\Apps\<app_id>\Running`
    /// DWORD on Windows. Works even for anti-cheat or third-party-launcher
    /// Steam games whose process path is hidden or outside `steamapps`.
    pub fn steam_app_running(app_id: u32) -> Option<bool> {
        let subkey = format!("Software\\Valve\\Steam\\Apps\\{app_id}");
        let wide_subkey: Vec<u16> = std::ffi::OsStr::new(&subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let wide_value: Vec<u16> = std::ffi::OsStr::new("Running")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut key = ptr::null_mut();
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                KEY_READ,
                &mut key,
            )
        };
        if opened != ERROR_SUCCESS || key.is_null() {
            return None;
        }
        let mut value_type: u32 = 0;
        let mut data: u32 = 0;
        let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
        let queried = unsafe {
            RegQueryValueExW(
                key,
                wide_value.as_ptr(),
                ptr::null(),
                &mut value_type,
                (&mut data as *mut u32).cast(),
                &mut data_len,
            )
        };
        unsafe { RegCloseKey(key) };
        (queried == ERROR_SUCCESS && value_type == REG_DWORD).then_some(data != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc_info(
        pid: u32,
        ppid: Option<u32>,
        exe: Option<&str>,
        name: &str,
        cmdline: Option<&str>,
    ) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid,
            exe_path: exe.map(PathBuf::from),
            bundle_path: None,
            name: name.to_owned(),
            cmdline: cmdline.map(str::to_owned),
        }
    }

    #[test]
    fn steam_tracker_detects_game_in_install_dir_while_ignoring_steam_client_and_debounces_handoff()
    {
        let steam_client = proc_info(
            100,
            Some(1),
            Some("/Applications/Steam.app/Contents/MacOS/steam_osx"),
            "steam_osx",
            Some("/Applications/Steam.app/Contents/MacOS/steam_osx"),
        );
        let spec = GameTrackSpec::for_steam(
            1145360,
            Some(Path::new(
                "/Users/player/Library/Application Support/Steam/steamapps/common/Hades",
            )),
        );
        let t0 = Instant::now();
        let mut matcher = SessionMatcher::new(
            spec,
            std::slice::from_ref(&steam_client),
            None,
            Duration::from_secs(3),
        );

        // Steam client alone never counts as the game running.
        assert_eq!(
            matcher.poll(t0, false, false, std::slice::from_ref(&steam_client)),
            MatchStep::Waiting
        );

        // Game launcher starts inside install dir -> Running.
        let game = proc_info(
            200,
            Some(100),
            Some("/Users/player/Library/Application Support/Steam/steamapps/common/Hades/Hades.app/Contents/MacOS/Hades"),
            "Hades",
            None,
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(2),
                false,
                false,
                &[steam_client.clone(), game.clone()],
            ),
            MatchStep::Running
        );

        // Brief 1-second gap (e.g. launcher -> game handoff): stays Running.
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(10),
                false,
                false,
                std::slice::from_ref(&steam_client),
            ),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(11),
                false,
                false,
                &[steam_client.clone(), game],
            ),
            MatchStep::Running
        );

        // Game closes for good while Steam stays open: exits only after debounce.
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(20),
                false,
                false,
                std::slice::from_ref(&steam_client),
            ),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(22),
                false,
                false,
                std::slice::from_ref(&steam_client),
            ),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(23),
                false,
                false,
                std::slice::from_ref(&steam_client),
            ),
            MatchStep::Exited
        );
    }

    #[test]
    fn steam_tracker_matches_reaper_appid_with_strict_digit_boundary() {
        assert!(cmdline_has_steam_app_id(
            "/Users/p/reaper SteamLaunch AppId=10 -- /game",
            10
        ));
        assert!(!cmdline_has_steam_app_id(
            "/Users/p/reaper SteamLaunch AppId=100 -- /game",
            10
        ));
        assert!(!cmdline_has_steam_app_id(
            "/Users/p/reaper SteamLaunch OtherAppId=10 -- /game",
            10
        ));
    }

    #[test]
    fn owned_bootstrapper_exit_continues_tracking_spawned_descendant_until_it_exits() {
        let bootstrapper = proc_info(
            500,
            Some(1),
            Some("/Users/player/Games/Cyberpunk/REDprelauncher.exe"),
            "REDprelauncher.exe",
            None,
        );
        let spec = GameTrackSpec::for_direct(
            Some(Path::new("/Users/player/Games/Cyberpunk/REDprelauncher.exe")),
            Some(Path::new("/Users/player/Games/Cyberpunk")),
        );
        let t0 = Instant::now();
        let mut matcher = SessionMatcher::new(
            spec,
            std::slice::from_ref(&bootstrapper),
            Some(500),
            Duration::from_secs(2),
        );

        // Bootstrapper spawns the real game process (even if reparented later).
        let real_game = proc_info(501, Some(500), Some("/other/path/Cyberpunk2077"), "Cyberpunk2077", None);
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(1),
                true,
                false,
                &[bootstrapper, real_game.clone()],
            ),
            MatchStep::Running
        );

        // Bootstrapper exits; child gets reparented to PID 1. Must stay Running!
        let reparented = ProcessInfo {
            ppid: Some(1),
            ..real_game
        };
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(5),
                false,
                false,
                std::slice::from_ref(&reparented),
            ),
            MatchStep::Running
        );

        // Real game closes -> exits after debounce.
        assert_eq!(
            matcher.poll(t0 + Duration::from_secs(10), false, false, &[]),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(t0 + Duration::from_secs(12), false, false, &[]),
            MatchStep::Exited
        );
    }

    #[test]
    fn wine_and_whisky_steam_macos_match_windows_cmdline_while_ignoring_wineserver() {
        let wineserver = proc_info(
            700,
            Some(1),
            Some("/Applications/Whisky/wine/wineserver"),
            "wineserver",
            Some("wineserver"),
        );
        let steam_wine = proc_info(
            701,
            Some(1),
            Some("/Applications/Whisky/wine/wine64-preloader"),
            "wine64-preloader",
            Some(r"C:\Program Files (x86)\Steam\steam.exe -silent -applaunch 1145360"),
        );
        let spec = GameTrackSpec::for_steam_macos_whisky(
            1145360,
            Path::new("/Users/p/wine-prefixes/orivo-steam-whisky/drive_c/Program Files (x86)/Steam/steamapps/common/Hades"),
            "Hades",
        );
        let t0 = Instant::now();
        let mut matcher = SessionMatcher::new(
            spec,
            &[wineserver.clone(), steam_wine.clone()],
            None,
            Duration::from_secs(2),
        );

        // Steam.exe + wineserver alone are not the game.
        assert_eq!(
            matcher.poll(
                t0,
                false,
                false,
                &[wineserver.clone(), steam_wine.clone()],
            ),
            MatchStep::Waiting
        );

        // Game starts inside Whisky with Windows backslash path in cmdline.
        let hades_wine = proc_info(
            702,
            Some(701),
            Some("/Applications/Whisky/wine/wine64-preloader"),
            "wine64-preloader",
            Some(r"C:\Program Files (x86)\Steam\steamapps\common\Hades\x64\Hades.exe"),
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(3),
                false,
                false,
                &[wineserver.clone(), steam_wine.clone(), hades_wine],
            ),
            MatchStep::Running
        );

        // Game exits, Steam.exe and wineserver remain -> Exited after debounce.
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(10),
                false,
                false,
                &[wineserver.clone(), steam_wine.clone()],
            ),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(12),
                false,
                false,
                &[wineserver, steam_wine],
            ),
            MatchStep::Exited
        );
    }

    #[test]
    fn launcher_fallback_tracks_newly_opened_launcher_when_no_install_dir_exists() {
        let spec = GameTrackSpec::for_provider("gog", "12345");
        let t0 = Instant::now();
        let mut matcher = SessionMatcher::new(spec, &[], None, Duration::from_secs(2));

        let gog = proc_info(
            900,
            Some(1),
            Some("/Applications/GOG Galaxy.app/Contents/MacOS/GOG Galaxy"),
            "GOG Galaxy",
            None,
        );
        assert_eq!(
            matcher.poll(t0 + Duration::from_secs(1), false, false, &[gog]),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(t0 + Duration::from_secs(5), false, false, &[]),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(t0 + Duration::from_secs(7), false, false, &[]),
            MatchStep::Exited
        );
    }

    #[test]
    fn launcher_fallback_tracks_new_child_when_launcher_was_already_running() {
        let existing_gog = proc_info(
            900,
            Some(1),
            Some("/Applications/GOG Galaxy.app/Contents/MacOS/GOG Galaxy"),
            "GOG Galaxy",
            None,
        );
        let spec = GameTrackSpec::for_provider("gog", "12345");
        let t0 = Instant::now();
        let mut matcher = SessionMatcher::new(
            spec,
            std::slice::from_ref(&existing_gog),
            None,
            Duration::from_secs(2),
        );

        // Pre-existing GOG Galaxy alone does not trigger Running.
        assert_eq!(
            matcher.poll(t0, false, false, std::slice::from_ref(&existing_gog)),
            MatchStep::Waiting
        );

        // GOG spawns a new game process -> tracked even without install_dir.
        let gog_game = proc_info(901, Some(900), Some("/Games/Witcher3/witcher3"), "witcher3", None);
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(2),
                false,
                false,
                &[existing_gog.clone(), gog_game],
            ),
            MatchStep::Running
        );

        // Game closes while GOG stays open -> Exited after debounce.
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(8),
                false,
                false,
                std::slice::from_ref(&existing_gog),
            ),
            MatchStep::Running
        );
        assert_eq!(
            matcher.poll(
                t0 + Duration::from_secs(10),
                false,
                false,
                std::slice::from_ref(&existing_gog),
            ),
            MatchStep::Exited
        );
    }

    #[test]
    fn parse_macos_procargs2_extracts_only_argv_and_stops_before_envp() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&2i32.to_ne_bytes());
        buf.extend_from_slice(b"/usr/bin/wine64\0\0\0");
        buf.extend_from_slice(b"Z:\\Games\\DeathStranding\\ds.exe\0");
        buf.extend_from_slice(b"-EpicPortal\0");
        // Environment variable after argc must never be included.
        buf.extend_from_slice(b"SECRET_TOKEN=supersecret\0");

        let parsed = parse_macos_procargs2(&buf).expect("valid procargs2");
        assert_eq!(parsed, r"Z:\Games\DeathStranding\ds.exe -EpicPortal");
        assert!(!parsed.contains("SECRET_TOKEN"));
    }

    #[cfg(unix)]
    #[test]
    fn os_snapshot_detects_real_spawned_child_process_and_its_cmdline() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("2")
            .spawn()
            .expect("spawn /bin/sleep");
        let pid = child.id();
        let snapshot = snapshot_processes();
        let _ = child.kill();
        let _ = child.wait();

        let found = snapshot
            .iter()
            .find(|proc_info| proc_info.pid == pid)
            .expect("spawned child process must appear in OS snapshot");
        assert_eq!(found.ppid, Some(std::process::id()));
        assert!(
            found
                .cmdline
                .as_deref()
                .is_some_and(|cmd| cmd.contains("sleep") && cmd.contains('2')),
            "expected cmdline to contain sleep 2, got {:?}",
            found.cmdline
        );
    }
}
