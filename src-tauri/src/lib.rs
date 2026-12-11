// Quiky is the only caller of a few installer helpers; the App Store edition
// leaves it out, and those helpers with it.
#![cfg_attr(feature = "app-store", allow(dead_code))]
mod about;
mod android_games;
mod artwork_backfill;
mod catalog;
mod compatibility;
mod console_runner;
mod console_saf;
mod crash_reporting;
mod emulator_commands;
mod emulators;
mod epic_android;
mod epic_download;
mod epic_install;
mod epic_macos;
mod folder_access;
mod game_artwork;
mod game_detail;
mod game_folder;
mod game_media;
mod gamestream;
mod launcher;
mod ios_app;
mod moonlight_android;
mod moved_games;
mod nxnative;
mod nxnative_commands;
// Ignored by default: `cargo test -- --ignored --nocapture perf_bench` prints the
// numbers docs/performance.md records. It never runs in the default `cargo test`
// gate, so a busy CI runner can't turn a timing into a false failure.
#[cfg(test)]
mod perf_bench;
mod plugin_compile_cache;
mod plugin_health;
mod plugin_index;
mod plugin_installer;
mod plugin_official_releases;
// `pub`, not `mod`: the developer SDK (`sdk/orivo-plugin-sdk`) links this crate
// as an rlib so its manifest validator and host simulator call the same
// policy and invocation code Orivo runs, instead of a second copy that could
// drift from it. Nothing else changes: every other item in both modules kept
// the visibility it already had.
mod console_commands;
pub mod plugin_manifest;
mod plugin_registry;
pub mod plugin_runtime;
mod platform;
mod playport;
mod plugin_scheduler;
mod plugin_store_tabs;
mod plugin_update;
mod preferences;
// Quiky is not part of the App Store edition at all: not hidden, not built.
#[cfg(not(feature = "app-store"))]
mod quiky_installer;
mod runner_commands;
mod runner_host;
mod shortcut;
// Tests only: the official Ryujinx runner is a WebAssembly component in
// `plugins/ryujinx/`, not Rust in this binary. What lives here is the proof that
// the shipped component goes through the host's real path — install, profile,
// grant, import, process — and nothing a release build executes.
#[cfg(test)]
mod ryujinx_plugin;
mod source_epic;
mod source_gog;
mod source_instant_gaming;
mod source_microsoft;
mod source_review;
mod source_ubisoft;
mod sources;
mod steam;
mod steam_account;
mod store;
mod store_choices;
mod store_media;
mod stream_session;
mod wallpaper_credentials;
mod wallpaper_search;
mod wine_runner;
mod winlator_runner;
mod winlator_saf;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use catalog::{
    Catalog, CatalogError, Game, GameSource, LaunchTarget, WHISKY_RUNNER_ID,
    WINE_STAGING_RUNNER_ID, WINLATOR_RUNNER_ID, WineGameCompatibility, WineGameInventoryEntry,
    WineGraphicsBackend, WineGraphicsOptions, WineProfile, WinlatorDistribution, WinlatorProfile,
    WinlatorShortcutInventoryEntry, is_console_runner_id, is_wine_runner_id,
};
use futures_util::StreamExt;
use game_detail::{
    GameDetailError, GameDetailService, GameDetailView, WishlistMutationView, media_source_url,
};
use plugin_manifest::HostCompatibility;
use plugin_registry::{PLUGINS_DIRECTORY, PluginRegistry, RunnerPluginView};
use plugin_runtime::PluginRuntime;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{
    AppHandle, Emitter, Manager, State, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
    webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent},
};

/// What follows the game's title when its iPhone app was deleted. src/sentry.ts
/// matches this suffix to skip the report: the player is told on the card and
/// it goes back to Install, so nothing is broken. Change both together.
const NOT_ON_DEVICE_SUFFIX: &str = "is no longer on this device. Press Install to get it again.";
const CATALOG_FILE: &str = "catalog.json";
/// Enough distinct backups of one source schema to survive repeated recovery
/// attempts without letting a loop fill the data directory.
const MAX_CATALOG_BACKUPS_PER_SCHEMA: u32 = 32;
const MEDIA_DIRECTORY: &str = "media";
/// Wishlist and media selections live outside `catalog.json`: they are user
/// state, not owned-library facts, and must survive a catalog migration.
const GAME_STATE_FILE: &str = "game-state.json";
/// An open-ended range request never streams a whole video into memory. The
/// WebView simply asks for the next window when it needs more.
const MAX_MEDIA_RANGE_CHUNK_BYTES: u64 = 8 * 1_024 * 1_024;
const MEDIA_MAGIC_PROBE_BYTES: usize = 16;
const WINE_PREFIXES_DIRECTORY: &str = "wine-prefixes";
/// The single Orivo-managed Wine profile that every local Windows `.exe` game
/// is associated with automatically. It is provisioned without the setup
/// wizard so users never have to add a game via Wine by hand. Its id is a
/// fixed opaque token so the profile — and its host-owned prefix — is found
/// and reused across restarts instead of being recreated.
const AUTO_WINE_PROFILE_ID: &str = "orivo-auto-wine";
const AUTO_WINE_PROFILE_NAME: &str = "Jeux Windows (.exe)";
/// The single Orivo-managed Winlator profile that adopts the shortcuts Winlator
/// exported for a frontend. Like the Wine default it is provisioned without a
/// wizard and keyed by a fixed opaque token so it is reused across restarts.
/// The full "Add an emulator" flow, which will let a user point at another
/// folder and pick a distribution, is a separate change.
const AUTO_WINLATOR_PROFILE_ID: &str = "orivo-auto-winlator";
const AUTO_WINLATOR_PROFILE_NAME: &str = "Jeux Windows (Winlator)";
/// One adoption pass commits its cards in pages of this size, mirroring the
/// bounded `discover-page` half of the runner contract.
const WINLATOR_ADOPTION_PAGE_SIZE: usize = 50;
/// The background Wine auto-apply pass commits at most this many pending
/// `.exe` games per catalog mutation lease, for the same reason.
const WINE_AUTO_APPLY_PAGE_SIZE: usize = 50;
const MAX_WINE_SETUP_SESSIONS: usize = 12;
const MAX_WINE_SCAN_JOBS: usize = 12;
const MAX_WINE_IMPORT_SELECTION: usize = 2_000;
// Store copy improves a library entry, but must never make a large first sync
// wait for every public app-details request. Missing entries are retried on a
// later sync because only successfully enriched records receive the marker.
const STEAM_STORE_METADATA_SYNC_BUDGET: Duration = Duration::from_secs(8);
const MAX_MEDIA_FILE_BYTES: u64 = 20 * 1_024 * 1_024;
const MAX_MEDIA_CACHE_BYTES_PER_OPERATION: u64 = 128 * 1_024 * 1_024;
const STEAM_AUTH_WINDOW_LABEL: &str = "steam-auth";
/// Every application event is addressed to this one window. A broadcast would
/// also reach the capability-free Steam sign-in WebView, which has no business
/// seeing an account identifier or a launch status.
const MAIN_WINDOW_LABEL: &str = "main";
const STEAM_EXPLORE_URL: &str = "https://store.steampowered.com/explore/";
const STEAM_ACCOUNT_CONNECTED_EVENT: &str = "steam-account-authenticated";
const STEAM_ACCOUNT_LOGIN_CANCELLED_EVENT: &str = "steam-account-login-cancelled";
const STEAM_ACCOUNT_LOGIN_FAILED_EVENT: &str = "steam-account-login-failed";
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const STEAM_ACCOUNT_LOGIN_PENDING_EVENT: &str = "steam-account-login-pending";
const SOURCE_ACCOUNT_CONNECTED_EVENT: &str = "source-account-authenticated";
const SOURCE_ACCOUNT_LOGIN_CANCELLED_EVENT: &str = "source-account-login-cancelled";
const SOURCE_ACCOUNT_LOGIN_FAILED_EVENT: &str = "source-account-login-failed";
const SOURCE_LIBRARY_SYNCED_EVENT: &str = "source-library-synced";
/// Carries how many games a games-folder scan just added.
const GAME_FOLDER_SCANNED_EVENT: &str = "game-folder-scanned";
/// A game's last-played date or play time just changed. It carries nothing: the
/// WebView pulls the library again, which is what the Activity shelves read.
const GAME_PLAY_RECORDED_EVENT: &str = "game-play-recorded";
/// A session shorter than this is a start that failed (a crash on the splash, a
/// launcher that handed off and quit), not time the player spent in the game.
const MIN_RECORDED_SESSION: Duration = Duration::from_secs(10);
/// Progress of an artwork search over a batch of games: one event when it
/// starts, then one per game as it finishes.
const GAME_ARTWORK_PROGRESS_EVENT: &str = "game-artwork-progress";
/// The record of the chosen games folder, kept beside the catalog.
const GAME_FOLDER_RECORD: &str = "game-folder.json";
const GAME_FOLDER_FIRST_SCAN_DELAY: Duration = Duration::from_secs(5);
const GAME_FOLDER_SCAN_INTERVAL: Duration = Duration::from_secs(180);
/// Scans can be asked for from several places at once; only one runs.
/// One games-folder scan at a time. The periodic scan skips its turn when one
/// is running; a scan the player asked for waits for it, so its answer is
/// never lost.
static GAME_FOLDER_SCAN: Mutex<()> = Mutex::new(());
/// Every read-modify-write of the games-folder record.
static GAME_FOLDER_RECORD_LOCK: Mutex<()> = Mutex::new(());
/// A first sign-in involves a password, a second factor and often a consent
/// screen, so the window is given room before Orivo gives up on it.
const SOURCE_CONNECT_TIMEOUT: Duration = Duration::from_secs(300);
/// A re-sync should find an existing session immediately. Waiting minutes here
/// would only hide a session that has actually lapsed.
const SOURCE_RESYNC_TIMEOUT: Duration = Duration::from_secs(75);
const SOURCE_POLL_INTERVAL: Duration = Duration::from_millis(400);
const SOURCE_SESSION_RETRY_INTERVAL: Duration = Duration::from_secs(2);
/// Filling in missing artwork is an enhancement, never something a sync waits
/// on. Whatever the budget does not reach is picked up by the next sync.
const SOURCE_ARTWORK_BUDGET: Duration = Duration::from_secs(25);
const MAX_SOURCE_ARTWORK_LOOKUPS: usize = 400;
const MAX_CONCURRENT_SOURCE_ARTWORK_LOOKUPS: usize = 4;
/// Repeated in-page failures mean the store is unreachable from this window,
/// not that the next attempt will land.
const MAX_SOURCE_SESSION_FAILURES: u32 = 3;
/// How long the in-page library request may take once it has started.
const SOURCE_SESSION_SCRIPT_TIMEOUT: Duration = Duration::from_secs(30);
/// Delay between `eval_with_callback` retries on mobile where the WebView
/// may need extra time to finish rendering after a redirect.
#[cfg(target_os = "android")]
const MOBILE_EVAL_RETRY_INTERVAL: Duration = Duration::from_millis(800);
#[cfg(target_os = "android")]
const MOBILE_EVAL_MAX_RETRIES: u32 = 8;
const SOURCE_EVAL_TIMEOUT: Duration = Duration::from_secs(5);
const SOURCE_EVAL_POLL_INTERVAL: Duration = Duration::from_millis(25);
const WINE_LAUNCH_STATUS_EVENT: &str = "wine-launch-status";
/// The background pass runs after the library has painted, and it imports
/// nothing by itself. This is how the user learns there is something to look at.
const WINLATOR_SHORTCUTS_WAITING_EVENT: &str = "winlator-shortcuts-waiting";
const WINE_EARLY_EXIT_WINDOW: Duration = Duration::from_secs(8);
static MEDIA_CACHE_WRITE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
/// The detail projection is derived state built once during setup. Keeping the
/// handle here lets every catalog write refresh it through one choke point,
/// including the background workers that only own catalog handles.
static DETAIL_PROJECTION: OnceLock<Arc<GameDetailService>> = OnceLock::new();

// This runs only in the dedicated, capability-free Steam authentication
// window. It returns two short strings rather than the page HTML, and the
// callback keeps both inside Rust so the main WebView never receives a token.
const STEAM_LOGIN_EXTRACTION_SCRIPT: &str = r#"
(() => {
  const context = window.g_rgAppContextData || {};
  let steamId = typeof context.steamid === 'string' ? context.steamid : '';
  let accessToken = typeof context.webapi_token === 'string' ? context.webapi_token : '';
  if (!steamId || !accessToken) {
    const html = document.documentElement ? document.documentElement.innerHTML : '';
    const read = (name) => {
      const expression = new RegExp('(?:&quot;|\\")' + name + '(?:&quot;|\\")\\s*:\\s*(?:&quot;|\\")([^&\\"<]+)');
      const match = expression.exec(html);
      return match ? match[1] : '';
    };
    steamId = steamId || read('steamid');
    accessToken = accessToken || read('webapi_token');
  }
  return JSON.stringify({ steamId, accessToken });
})()
"#;

/// The Android counterpart of the script above. It cannot answer an eval
/// callback, so it hands the login to the navigation handler instead. Kept
/// beside its sibling because both read the exact same two Store values.
#[cfg(target_os = "android")]
const STEAM_ANDROID_RELAY_SCRIPT: &str = r#"
(() => {
  if (window.__orivoSteamRelay) {
    return;
  }
  window.__orivoSteamRelay = true;
  const relay = () => {
    const context = window.g_rgAppContextData || {};
    let steamId = typeof context.steamid === 'string' ? context.steamid : '';
    let accessToken = typeof context.webapi_token === 'string' ? context.webapi_token : '';
    if (!steamId || !accessToken) {
      const html = document.documentElement ? document.documentElement.innerHTML : '';
      const read = (name) => {
        const expression = new RegExp('(?:&quot;|\\")' + name + '(?:&quot;|\\")\\s*:\\s*(?:&quot;|\\")([^&\\"<]+)');
        const match = expression.exec(html);
        return match ? match[1] : '';
      };
      steamId = steamId || read('steamid');
      accessToken = accessToken || read('webapi_token');
    }
    if (!steamId || !accessToken) {
      return false;
    }
    location.replace(
      'https://orivo.invalid/steam-login?steamid=' +
        encodeURIComponent(steamId) +
        '&token=' +
        encodeURIComponent(accessToken)
    );
    return true;
  };
  let attempts = 0;
  const timer = setInterval(() => {
    attempts += 1;
    if (relay() || attempts >= 40) {
      clearInterval(timer);
    }
  }, 250);
})()
"#;

/// The backend deliberately owns every executable path and launch argument.
/// The WebView only ever sees presentation data and can ask to launch a stable
/// game id, never an arbitrary system command.
struct AppState {
    catalog_path: PathBuf,
    /// A host-owned root for every Wine prefix. A profile stores only a child
    /// generated by Orivo, never a prefix supplied by a WebView or plugin.
    wine_prefix_root: PathBuf,
    /// The directory is only read when the user opens an extension surface.
    /// Startup never scans or compiles third-party plugin contents.
    plugin_root: PathBuf,
    /// One bounded discovery worker is enough. Repeated UI clicks must not
    /// compile the same third-party components concurrently.
    plugin_discovery_in_flight: Arc<AtomicBool>,
    catalog: Arc<RwLock<Catalog>>,
    /// Serializes catalog mutations without forcing readers (launch and rail
    /// rendering) to wait for an atomic disk write.
    catalog_mutation: Arc<Mutex<()>>,
    /// The active dedicated Steam sign-in window. It only tracks whether the
    /// one-time token extraction was consumed; no credential is held here.
    steam_auth_settled: Mutex<Option<Arc<AtomicBool>>>,
    /// One in-flight sign-in per connected store, keyed by the credential
    /// namespace its window belongs to. It holds the outcome slot the command
    /// awaits, never a provider secret.
    source_logins: Mutex<BTreeMap<String, Arc<SourceLoginSession>>>,
    /// Ephemeral setup grants hold native-picker selections until a profile is
    /// explicitly created. The WebView sees only opaque ids and labels.
    wine_setups: Arc<Mutex<BTreeMap<String, WineSetupSession>>>,
    /// Winlator adoption runs once per launch, in the background, and can be
    /// stopped. It is state rather than a fire-and-forget spawn because two
    /// passes walking the same folder would fight over one catalog write.
    winlator_adoption: Arc<WinlatorAdoption>,
    /// The Wine auto-apply pass runs once per launch, in the background, in
    /// pages — the same reason `winlator_adoption` is state and not a bare
    /// spawn.
    wine_auto_apply: Arc<WineAutoApply>,
    /// The last folder scan, waiting for the user to say which of it they want.
    /// It holds host-private paths and fingerprints; the WebView sees only the
    /// opaque references and titles projected out of it.
    winlator_preview: Mutex<Option<WinlatorImportPreview>>,
    /// The token the next Winlator scan gets. Monotonic, so a reused one is a
    /// list that has been replaced.
    winlator_preview_token: AtomicU64,
    /// A console ROM scan the user has not acted on yet. Same rule as the
    /// Winlator one — the WebView sees opaque references and the import
    /// re-derives everything from the folder — plus a token, because two connects
    /// can overlap, and a flag, because hashing a folder is bounded but not fast.
    console_preview: console_commands::ConsoleImportState,
    /// Long-running scans are owned by Rust and polled through safe, bounded
    /// view models. Cancelling a job never touches the persistent library.
    wine_scan_jobs: Mutex<BTreeMap<String, Arc<WineScanJob>>>,
    wine_operation_sequence: AtomicU64,
}

/// Native-picker values that are intentionally short lived. Neither field is
/// ever serialised for the WebView; a setup id is the only browser-visible
/// handle until the user confirms profile creation.
#[derive(Debug, Clone)]
struct WineSetupSession {
    /// Only a binary that has passed the explicit, user-confirmed probe is
    /// eligible for profile creation.
    wine_binary: Option<PathBuf>,
    /// Discovery can identify a conventional candidate without running it.
    /// It stays separate until the user asks the host to validate it.
    detected_wine_binary: Option<PathBuf>,
    game_directories: BTreeMap<String, PathBuf>,
    detection: Arc<WineDetectionJob>,
}

impl WineSetupSession {
    fn new() -> Self {
        Self {
            wine_binary: None,
            detected_wine_binary: None,
            game_directories: BTreeMap::new(),
            detection: Arc::new(WineDetectionJob {
                cancelled: Arc::new(AtomicBool::new(false)),
                state: Mutex::new(WineDetectionState {
                    phase: WineDetectionPhase::Detecting,
                    message: "Looking for a Wine-Staging installation…".into(),
                }),
            }),
        }
    }
}

#[derive(Debug)]
struct WineDetectionJob {
    cancelled: Arc<AtomicBool>,
    state: Mutex<WineDetectionState>,
}

#[derive(Debug, Clone)]
struct WineDetectionState {
    phase: WineDetectionPhase,
    message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WineDetectionPhase {
    Detecting,
    Ready,
    Unavailable,
    Cancelled,
    Failed,
}

#[derive(Debug)]
struct WineScanJob {
    profile_id: String,
    cancelled: Arc<AtomicBool>,
    state: Mutex<WineScanJobState>,
}

#[derive(Debug, Clone)]
struct WineScanJobState {
    phase: WineScanPhase,
    scanned_files: usize,
    candidates: Vec<wine_runner::ScannedWineGame>,
    message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WineScanPhase {
    Scanning,
    Ready,
    Cancelled,
    Failed,
}

struct PluginDiscoveryLease(Arc<AtomicBool>);

impl Drop for PluginDiscoveryLease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameView {
    id: String,
    title: String,
    description: String,
    metadata: String,
    /// The studio, on its own rather than inside the mixed `metadata` bag, so
    /// the hero can print a company where a company belongs. Empty when no
    /// store named one.
    developer: String,
    genre: String,
    source: String,
    /// The runner the card's own way of starting goes through — Moonlight,
    /// Wine, Ryujinx, an emulator — as its opaque runner id, or empty for a
    /// store's client or a game started directly. The Library's Source mode
    /// files a game by it: forty games streamed through Moonlight are not
    /// "local" in any way a player would recognise.
    runner: String,
    /// The consoles this game is for, as closed tokens: an emulator profile's
    /// system, `switch` for Ryujinx, `xbox` for an Xbox entitlement. Empty for
    /// a computer game, whose platforms are `supported_platforms`.
    systems: Vec<String>,
    hero_url: Option<String>,
    cover_url: Option<String>,
    landscape_url: Option<String>,
    /// The game's own wordmark on transparency, drawn in place of the hero
    /// title. Empty when no store published one, and the title text stands.
    logo_url: String,
    last_played_at: String,
    play_time_seconds: u64,
    launchable: bool,
    /// Every way this game can be started, the card's own first. One entry is
    /// the ordinary case and the UI launches it without asking; two is a game
    /// that is both installed here and streamable from another machine, and the
    /// choice is the player's to make at the moment they press Play.
    launch_options: Vec<LaunchOptionView>,
    host_platform: String,
    supported_platforms: Vec<String>,
    compatible_with_host: Option<bool>,
    /// A local Windows executable is not dispatched through macOS's generic
    /// direct launcher. The UI can instead offer a profile-scoped Wine
    /// association using only this existing catalog id.
    wine_attachable: bool,
    /// Whether the store's own client has this game on this machine. The same
    /// three-way answer the detail page uses: `unknown` for a store with no
    /// local client to ask, which is not the same as "not installed".
    install_state: game_detail::InstallStateView,
    /// 0-100, set only while a download is running.
    install_percent: Option<u8>,
    mac_compatibility: game_detail::MacCompatibilityView,
    /// The game's files are no longer where the card says, and no search
    /// found where they went: the card is shown as not installed.
    missing: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LibraryState {
    games: Vec<GameView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportResponse {
    games: Vec<GameView>,
    /// The card to select: the last game added.
    imported_id: Option<String>,
    /// Every card added, in the order the files were picked.
    imported_ids: Vec<String>,
    /// Picked files that could not become a card, and why the first one failed.
    failed: usize,
    failure: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SteamAccountSyncResponse {
    total_games: usize,
    imported_games: usize,
    updated_games: usize,
    installed_games: usize,
}

#[derive(Debug, Serialize)]
struct LaunchResult {
    status: String,
    /// Set on a launch, absent on an install or a retry. The WebView decides
    /// when Orivo gets out of the game's way, and that hangs on who brings the
    /// game's window up.
    #[serde(skip_serializing_if = "Option::is_none")]
    handoff: Option<LaunchHandoff>,
}

/// Who puts a launched game on screen.
///
/// A store's client can take the foreground the moment it is asked — on macOS
/// `open` activates Steam well before Steam starts anything — so for those,
/// Orivo losing focus says nothing about the game yet. A process Orivo started
/// itself is the first thing to take the foreground after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum LaunchHandoff {
    /// Orivo started the game's own process: directly, through Wine, or
    /// through a runner.
    Process,
    /// The store's client was asked to start it.
    Client,
    /// Orivo started the game and watches for its window: a `game-window`
    /// event says when it is on screen, or that the game ended before
    /// (`nxnative_commands::watch_console_start`).
    Window,
    /// A stream: `stream-session` events say each step, when the picture is
    /// up and when the stream is over (`stream_session`).
    Stream,
}

/// The launch service hands Steam and the connected stores a URI, and starts
/// everything else itself.
fn launch_handoff(target: &LaunchTarget) -> LaunchHandoff {
    match target {
        LaunchTarget::Steam { .. } | LaunchTarget::Provider { .. } => LaunchHandoff::Client,
        LaunchTarget::Direct | LaunchTarget::Runner { .. } => LaunchHandoff::Process,
    }
}

/// A Wine process may fail only after it has been created (for example while
/// the runtime loads D3D). The host watches a short startup window and sends
/// a path-free lifecycle update so the UI can offer Retry without waiting for
/// the game process or blocking navigation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineLaunchStatusEvent {
    game_id: String,
    phase: &'static str,
    message: String,
}

/// Public state for the built-in runner. This deliberately has no plugin
/// package path, Wine path, prefix path, or directory grant in it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineRunnerStatusView {
    state: &'static str,
    available: bool,
    message: String,
    version: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineSetupView {
    setup_id: String,
    wine_label: Option<String>,
    detected_wine_label: Option<String>,
    detection_state: &'static str,
    detection_message: String,
    directories: Vec<WineDirectoryView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineDirectoryView {
    id: String,
    label: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineProfileView {
    id: String,
    display_name: String,
    enabled: bool,
    wine_label: String,
    directories: Vec<WineDirectoryView>,
    last_import_at: Option<u64>,
    last_import_summary: String,
    graphics_backend: &'static str,
    graphics_summary: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineSettingsView {
    runner: WineRunnerStatusView,
    profiles: Vec<WineProfileView>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineProfileCreatedView {
    profile_id: String,
    profile: WineProfileView,
}

/// The association creates a separate, opaque Runner card. Returning only
/// that id lets the WebView retain its selection without ever deriving or
/// receiving the executable path behind it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineAssociationView {
    game_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineScanJobView {
    job_id: String,
    profile_id: String,
    state: &'static str,
    scanned_files: usize,
    found_games: usize,
    message: String,
    complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineScanPageView {
    games: Vec<WineScanGameView>,
    next_cursor: Option<String>,
    complete: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineScanGameView {
    game_ref: String,
    title: String,
    directory_label: String,
    already_imported: bool,
    launchable: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
struct WinlatorShortcutsWaitingEvent {
    pending: usize,
    changed: usize,
}

/// What the WebView learns about the folder: whether one is connected, what to
/// call it, what is in it, and one sentence. Never a URI, never a path — and
/// never a card, because the answer to this is the user choosing.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WinlatorExportFolderView {
    connected: bool,
    /// Which scan this list came from. The WebView hands it back with the
    /// references it chose, so an answer can never land on another snapshot.
    token: u64,
    folder_label: Option<String>,
    found: Vec<WinlatorShortcutView>,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WinlatorShortcutView {
    game_ref: String,
    title: String,
    /// The file itself, and the folders between the connected one and it. A
    /// `Name=` line is not an identity, so these are what the user is actually
    /// asked to recognise. Relative to the grant: the absolute path stays
    /// host-private.
    file_name: String,
    folder_path: String,
    duplicate_title: source_review::SourceTitleCollision,
    already_imported: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WinlatorImportResponse {
    imported_ids: Vec<String>,
    skipped_refs: Vec<String>,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WineImportResponse {
    imported_ids: Vec<String>,
    updated_ids: Vec<String>,
    skipped_refs: Vec<String>,
}

impl AppState {
    fn load(app: &AppHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let catalog_path = resolved_catalog_path(app)?;
        let app_data = app.path().app_data_dir()?;
        let plugin_root = app_data.join(PLUGINS_DIRECTORY);
        let wine_prefix_root = app_data.join(WINE_PREFIXES_DIRECTORY);
        // The game-state document is re-keyed with the catalog it belongs to,
        // before `GameStateStore` reads it during setup.
        let mut catalog =
            match load_or_migrate_catalog(&catalog_path, &app_data.join(GAME_STATE_FILE)) {
                Ok(catalog) => catalog,
                // Propagating this with `?` would make Tauri panic inside the
                // setup callback, which on macOS is a Cocoa callback that
                // cannot unwind: the process aborts with a SIGABRT and the
                // user never learns why. Say it, leave the file alone, exit.
                Err(error) => exit_with_startup_failure(
                    "library",
                    &startup_catalog_failure_message(&*error),
                ),
            };

        // Imported artwork is copied once into the app cache. That keeps the
        // browser's asset protocol tightly scoped and means a moved source
        // folder cannot break the selected game's visual state.
        if hydrate_catalog_media(app, &mut catalog)? {
            catalog.save_atomically(&catalog_path)?;
        }

        // Bringing every local Windows .exe under the managed default Wine
        // profile deliberately does *not* happen here any more. Once a managed
        // profile already exists this is a canonicalise-and-hash per pending
        // `.exe`; when none exists yet it is a disk probe for Wine-Staging —
        // either way, work with no business between the process starting and
        // the first frame. `spawn_wine_auto_apply` runs it once the shell is on
        // screen, the same way `spawn_winlator_adoption` runs Winlator's side of
        // this below.

        Ok(Self {
            catalog_path,
            wine_prefix_root,
            plugin_root,
            plugin_discovery_in_flight: Arc::new(AtomicBool::new(false)),
            catalog: Arc::new(RwLock::new(catalog)),
            catalog_mutation: Arc::new(Mutex::new(())),
            steam_auth_settled: Mutex::new(None),
            source_logins: Mutex::new(BTreeMap::new()),
            wine_setups: Arc::new(Mutex::new(BTreeMap::new())),
            winlator_adoption: Arc::new(WinlatorAdoption::default()),
            wine_auto_apply: Arc::new(WineAutoApply::default()),
            winlator_preview: Mutex::new(None),
            winlator_preview_token: AtomicU64::new(0),
            console_preview: console_commands::ConsoleImportState::default(),
            wine_scan_jobs: Mutex::new(BTreeMap::new()),
            wine_operation_sequence: AtomicU64::new(0),
        })
    }
}

/// Android has no ambient credential store: `keyring` resolves to whatever
/// `keyring-core` was told to use, and without this the first save fails with
/// "No default store has been set". The store needs the app's JNI context, so
/// it is built on the Android main thread once the activity exists.
#[cfg(target_os = "android")]
fn set_android_credential_store() {
    use jni::objects::GlobalRef;

    tauri::wry::prelude::dispatch(|env, activity, _webview| {
        // The NDK context owns the global ref for the whole process, so the
        // reference must outlive this closure and may only be handed over once.
        static CONTEXT: OnceLock<GlobalRef> = OnceLock::new();
        if CONTEXT.get().is_none() {
            let (Ok(context), Ok(vm)) = (env.new_global_ref(activity), env.get_java_vm()) else {
                eprintln!("android credential store: no JNI context");
                return;
            };
            let raw_context = context.as_obj().as_raw().cast();
            if CONTEXT.set(context).is_ok() {
                unsafe {
                    ndk_context::initialize_android_context(
                        vm.get_java_vm_pointer().cast(),
                        raw_context,
                    );
                }
            }
        }
        match android_native_keyring_store::Store::new() {
            Ok(store) => {
                keyring_core::set_default_store(store);
                eprintln!("[android] credential store ready");
            }
            Err(error) => eprintln!("[android] credential store unavailable: {error}"),
        }
    });
}

/// `keyring`'s bootstrap (`v1.rs::set_credential_store`) installs a default
/// store on macOS, Windows and Linux but deliberately skips iOS, so without
/// this every `Entry::new` fails with "No default store has been set" — the
/// same failure Android installs its own store for. Unlike Android the Apple
/// "protected data" store needs no external context, so it is built directly.
/// Must run before the first `keyring::Entry::new`.
#[cfg(target_os = "ios")]
fn set_ios_credential_store() {
    match apple_native_keyring_store::protected::Store::new() {
        Ok(store) => {
            keyring_core::set_default_store(store);
            eprintln!("[ios] credential store ready");
        }
        Err(error) => eprintln!("[ios] credential store unavailable: {error}"),
    }
}

/// Android gives an activity one content view. The sign-in webview is stacked
/// on top of the main one, so keeping a reference to the webview that was
/// showing first is what lets Orivo hand control back to it.
#[cfg(target_os = "android")]
static MAIN_ANDROID_WEBVIEW: OnceLock<jni::objects::GlobalRef> = OnceLock::new();

#[cfg(target_os = "android")]
fn remember_android_main_webview() {
    if MAIN_ANDROID_WEBVIEW.get().is_some() {
        return;
    }
    tauri::wry::prelude::dispatch(|env, _activity, webview| {
        if webview.is_null() || MAIN_ANDROID_WEBVIEW.get().is_some() {
            return;
        }
        match env.new_global_ref(webview) {
            Ok(reference) => {
                let _ = MAIN_ANDROID_WEBVIEW.set(reference);
            }
            Err(error) => eprintln!("[android] could not hold on to the main webview: {error}"),
        }
    });
}

/// Take the sign-in webview off screen. Closing the window is not enough: the
/// runtime has no way to remove a webview from an Android activity, so the view
/// itself has to go, and the one underneath becomes current again.
#[cfg(target_os = "android")]
fn restore_android_main_webview() {
    let Some(main_webview) = MAIN_ANDROID_WEBVIEW.get().cloned() else {
        return;
    };
    tauri::wry::prelude::dispatch(move |env, _activity, sign_in_webview| {
        if sign_in_webview.is_null()
            || env
                .is_same_object(sign_in_webview, &main_webview)
                .unwrap_or(false)
        {
            return;
        }
        let parent = env
            .call_method(
                sign_in_webview,
                "getParent",
                "()Landroid/view/ViewParent;",
                &[],
            )
            .and_then(|parent| parent.l());
        match parent {
            Ok(parent) if !parent.is_null() => {
                if let Err(error) = env.call_method(
                    &parent,
                    "removeView",
                    "(Landroid/view/View;)V",
                    &[sign_in_webview.into()],
                ) {
                    eprintln!("[android] could not take the sign-in webview off screen: {error}");
                    return;
                }
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("[android] could not reach the sign-in webview: {error}");
                return;
            }
        }
        // wry routes eval and url reads to whichever webview was created last,
        // so the one left on screen has to be named as the current one.
        tauri::wry::prelude::set_current_webview(main_webview.clone());
    });
}

/// Orivo is a wide, rail-based library: portrait leaves every row too narrow to
/// read. The lock lives here rather than in the manifest because `gen/android`
/// is regenerated from Tauri's templates and is not tracked.
#[cfg(target_os = "android")]
fn lock_android_landscape() {
    /// `ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE`: landscape only, but
    /// both ways up, so the device can still be held either way round.
    const SCREEN_ORIENTATION_SENSOR_LANDSCAPE: i32 = 6;

    tauri::wry::prelude::dispatch(|env, activity, _webview| {
        if let Err(error) = env.call_method(
            activity,
            "setRequestedOrientation",
            "(I)V",
            &[SCREEN_ORIENTATION_SENSOR_LANDSCAPE.into()],
        ) {
            eprintln!("[android] could not lock landscape: {error}");
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Tauri's dev+mobile protocol handler builds its rustls client as soon as the
    // WebView asks for a dev-server asset, and skips its own provider install
    // because devUrl is http. Without a provider installed by then reqwest (built
    // with rustls-no-provider) panics and aborts the app.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    // Held to the end of `run` so the client stays alive for the whole session.
    let _crash_reporting = crash_reporting::init();
    let builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());
    // The updater downloads and verifies signed releases; `process` is what
    // lets the frontend relaunch into the version it just installed. The App
    // Store edition is updated by the App Store and carries neither.
    #[cfg(not(feature = "app-store"))]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    builder
        // The one Android call Orivo cannot make from Rust: receiving the folder
        // the system chooser returns. See `tauri-plugin-orivo-saf/README.md`.
        .plugin(tauri_plugin_orivo_saf::init())
        .setup(|app| {
            // On macOS a natively full-screen window is a desktop of its own.
            // Opening Orivo slid the screen over to it, and every game it
            // started slid back to the desktop the game opened on — or on to a
            // third, if the game went full screen itself. Simple full screen
            // covers the display from the desktop the user is already on, with
            // the Dock and the menu bar tucked away, so the game opens where
            // Orivo is and nothing slides. It is switched on first, before
            // anything slow, so the window is never seen at its windowed size;
            // and the window is created windowed for it (`tauri.macos.conf.json`)
            // because a natively full-screen window cannot make the switch. That
            // file also leaves it uncentred: tao applies a configured position
            // on the next turn of the main queue, after this, and moved the
            // screen-sized window 12 points left of the display.
            #[cfg(target_os = "macos")]
            if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
                // A borderless window still gets macOS's window shadow, and
                // with it the one-point light rim it draws around every
                // window — on a window that covers the screen, a white hairline
                // along the display's edges. Nothing sits behind Orivo to cast
                // a shadow on, so there is nothing to lose.
                if let Err(error) = window.set_shadow(false) {
                    eprintln!("[macos] could not drop the window rim: {error}");
                }
                if let Err(error) = window.set_simple_fullscreen(true) {
                    eprintln!("[macos] could not cover the screen: {error}");
                }
            }
            let state = AppState::load(app.handle())?;
            let app_data = app.path().app_data_dir()?;
            // Before anything scans Steam or Epic: the App Store sandbox reads
            // their folders only through the grants reopened here.
            folder_access::restore(&app_data);

            // The detail projection is derived from the catalog that was just
            // loaded. Reading `catalog.json` a second time could observe a
            // different file and make the Library and the detail page disagree.
            let game_state = Arc::new(game_detail::GameStateStore::load(
                app_data.join(GAME_STATE_FILE),
            )?);
            // The same media cache the Library resolves against. Both sides
            // call one resolver, so handing it the same directory is what makes
            // imported artwork resolve to the same URL on both pages.
            let detail = Arc::new(
                GameDetailService::new(game_state)
                    .with_media_cache_dir(media_cache_dir(app.handle()).ok()),
            );
            {
                let catalog = state
                    .catalog
                    .read()
                    .map_err(|_| "the game catalog is temporarily unavailable")?;
                project_presentation_catalog(&detail, &catalog)?;
            }

            // Media resolution must go through the same service instance the
            // detail commands read, otherwise an imported asset would not be
            // visible to the page that asked for it.
            let media = game_media::GameMediaService::new(
                Arc::clone(&detail),
                app_data.join(game_media::MEDIA_DIRECTORY),
            )?;

            // The feed's address is host-private configuration, and the import
            // that refreshes `.stream` placeholders reads it through this same
            // instance, so a saved host is live without a restart. The same
            // instance is what `get_gamestream_settings` reads, and what the
            // runner service takes a reference to so a stream profile's import
            // can refresh its placeholders.
            let gamestream = Arc::new(gamestream::GameStreamService::load(
                app_data.join(gamestream::SETTINGS_FILE),
            ));
            app.manage(Arc::clone(&gamestream));
            // Two live services would let one instance answer the WebView while
            // catalog writes refresh the other, so a second setup is a hard
            // startup failure rather than a silently divergent projection.
            DETAIL_PROJECTION
                .set(Arc::clone(&detail))
                .map_err(|_| "the game detail projection is already initialised")?;
            // Third-party runners write through the same catalog lease the rest
            // of the backend takes, so the service is handed the live catalog
            // rather than a second one it would have to keep in step.
            let runners = Arc::new(
                runner_commands::ThirdPartyRunnerService::new(
                    runner_host::CatalogStore::new(
                        Arc::clone(&state.catalog),
                        state.catalog_path.clone(),
                        Arc::clone(&state.catalog_mutation),
                    ),
                    state.plugin_root.clone(),
                    HostCompatibility::v1(env!("CARGO_PKG_VERSION")),
                )
                .with_gamestream(gamestream)
                // The one place Orivo makes a folder for a profile and grants
                // it without the user picking it (`prepare_stream_library`).
                .with_managed_root(app_data.clone()),
            );
            app.manage(Arc::clone(&runners));
            app.manage(state);
            spawn_game_folder_watch(app.handle().clone());
            // Strengthen thin artwork a little after the first paint, quietly.
            tauri::async_runtime::spawn(artwork_backfill::run(app.handle().clone()));
            app.manage(detail);
            app.manage(media);
            app.manage(store_media::StoreMediaCache::default());
            // Which stores are connected is answered from this secret-free
            // directory. Without it, merely opening Settings would read every
            // keychain item and macOS would ask for the keychain password once
            // per store, every time.
            sources::set_connections_path(app_data.join(sources::CONNECTIONS_FILE));
            // The Epic games a phone installed through Orivo are recorded
            // beside the catalog; the games themselves live in shared storage.
            epic_android::configure(app_data.clone(), None);
            // Windows Epic builds Orivo installs on macOS share the app data
            // directory for records and Orivo's private Wine prefix root.
            epic_macos::configure(app_data.clone(), app_data.join(WINE_PREFIXES_DIRECTORY));
            // The PC a phone streams from through Moonlight, once named.
            moonlight_android::configure(app_data.clone());
            ios_app::configure(app_data.clone());
            // Compiled plugin components are regenerable, so they live in the
            // cache directory rather than beside the packages they came from.
            // Naming it is all that happens here: the cache is opened by the
            // first component compilation, which no startup path performs.
            plugin_compile_cache::configure(
                app.path()
                    .app_cache_dir()
                    .unwrap_or_else(|_| app_data.clone())
                    .join(plugin_compile_cache::CACHE_DIRECTORY),
            );
            // Its key sits with the app's data, away from the cache it vouches for.
            plugin_compile_cache::configure_key_file(app_data.join("plugin-compile-cache.key"));
            // Phones are the only platforms whose URL hand-off runs through a
            // Tauri plugin, so they need the handle the `UrlOpener` seam omits.
            #[cfg(mobile)]
            store::set_mobile_app(app.handle().clone());
            #[cfg(target_os = "android")]
            {
                set_android_credential_store();
                lock_android_landscape();
            }
            #[cfg(target_os = "ios")]
            set_ios_credential_store();
            // The same credential store backs both the Settings commands and
            // the wallpaper search, so a saved key is used without a restart.
            let wallpaper_credentials =
                Arc::new(wallpaper_credentials::WallpaperCredentialsService::load(
                    app_data.join(wallpaper_credentials::CREDENTIALS_FILE),
                ));
            app.manage(Arc::clone(&wallpaper_credentials));
            app.manage(wallpaper_search::WallpaperSearchService::new(
                wallpaper_credentials,
            ));
            // Acquisition is optional. The service is always constructed, but
            // it reports itself unavailable until a plugin declaring the
            // installer extension is present, so Orivo never depends on one.
            #[cfg(not(feature = "app-store"))]
            let games_root = app
                .path()
                .home_dir()
                .map(|home| home.join("Games"))
                .unwrap_or_else(|_| app_data.join("Games"));
            let plugin_installer = Arc::new(plugin_installer::PluginInstallerService::new(
                plugin_installer::plugin_root_for(&app_data),
                env!("CARGO_PKG_VERSION"),
            ));
            app.manage(Arc::clone(&plugin_installer));
            // The Store's plugin tabs. Constructing it reads nothing: the first
            // listing does, when the WebView asks after its first frame.
            let store_tabs = Arc::new(plugin_store_tabs::PluginStoreTabs::new(
                plugin_installer::plugin_root_for(&app_data),
                env!("CARGO_PKG_VERSION"),
                platform::CURRENT.downloadable_plugins,
            ));
            app.manage(Arc::clone(&store_tabs));
            // The junction between the installer and the permissions given to
            // what it installs. Registered here rather than inside either, so
            // the dependency points one way and neither has to know the other:
            // the installer announces that a plugin has become a different
            // package, and this file decides who is told.
            //
            // A grant, and a runner profile the plugin accepted, are agreements
            // with a *component*. `grant_verdict` is where the rule lives —
            // same signer and strictly forward keeps them, anything else does
            // not — and `forget_plugin` is how the ledger records that the
            // agreement lapsed: it revokes the permissions and sends the
            // profiles back to "needs revalidation", keeping the folders the
            // user picked and every game already imported. That is the plan's
            // sixth promise, and it is why an uninstall does not delete a
            // library.
            let junction = Arc::clone(&runners);
            let store_tabs_app = app.handle().clone();
            plugin_installer.observe_identity(Arc::new(move |change| {
                // A Store tab is what *that* package said. Another package, or
                // none, has said nothing yet: forget it here so a page it listed
                // stops opening now, and tell the WebView so the bar asks again.
                store_tabs.forget(change.plugin_id());
                let _ = store_tabs_app.emit_to(
                    MAIN_WINDOW_LABEL,
                    plugin_store_tabs::PLUGIN_STORE_TABS_EVENT,
                    change.plugin_id(),
                );
                if let Ok(runtime) = plugin_runtime::PluginRuntime::shared() {
                    let detail = match change {
                        plugin_update::IdentityChange::Activated { current, .. } => format!(
                            "version {}, component {}, {}",
                            current.version, current.component_sha256, current.channel
                        ),
                        plugin_update::IdentityChange::Removed { .. } => "uninstalled".to_string(),
                    };
                    runtime.journal().record(
                        plugin_runtime::next_correlation_id(),
                        change.plugin_id(),
                        "package-identity",
                        detail,
                    );
                }
                let lapsed = match change {
                    plugin_update::IdentityChange::Removed { .. } => true,
                    plugin_update::IdentityChange::Activated { previous, current } => {
                        plugin_update::grant_verdict(previous.as_ref(), current)
                            == plugin_update::GrantVerdict::Revalidate
                    }
                };
                if lapsed {
                    let _ = junction.forget_plugin(change.plugin_id());
                }
            }));
            // A plugin update interrupted by a crash is settled here, and — only
            // with consent — the registry is asked what is new. Spawned, never
            // awaited: the first promise of the plugin plan is that the shell
            // appears without waiting for a plugin.
            plugin_installer::start_background_maintenance(app.handle().clone(), plugin_installer);
            #[cfg(not(feature = "app-store"))]
            app.manage(Arc::new(quiky_installer::QuikyService::new(
                app_data.join(PLUGINS_DIRECTORY),
                app_data.join(WINE_PREFIXES_DIRECTORY),
                app.path()
                    .app_cache_dir()
                    .unwrap_or_else(|_| app_data.clone()),
                games_root,
                env!("CARGO_PKG_VERSION"),
            )));
            Ok(())
        })
        // Media files stay behind a host-owned scheme instead of a broad
        // filesystem grant: the WebView can only name an opaque file inside
        // the app's own media directory.
        .register_uri_scheme_protocol(game_media::GAME_MEDIA_URI_SCHEME, |context, request| {
            game_media_scheme_response(context.app_handle(), &request)
        })
        // The first finished page load is the honest "the shell is on screen"
        // signal, and it is when the Winlator pass may start looking at a folder.
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Finished {
                spawn_winlator_adoption(webview.app_handle().clone());
                spawn_wine_auto_apply(webview.app_handle().clone());
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_library,
            import_game,
            choose_game_folder,
            locate_game,
            list_game_folders,
            remove_game_folder,
            scan_game_folders,
            fetch_game_artwork,
            reset_game_artwork,
            game_store_media,
            remove_game,
            set_game_hidden,
            set_home_image,
            get_steam_account_status,
            begin_steam_web_login,
            complete_steam_web_login,
            cancel_steam_web_login,
            connect_steam_with_api_key,
            sync_steam_account_library,
            disconnect_steam_account,
            open_auth_in_browser,
            submit_steam_mobile_auth,
            submit_epic_mobile_auth,
            submit_gog_mobile_auth,
            submit_microsoft_mobile_auth,
            get_source_accounts,
            connect_source_account,
            cancel_source_login,
            sync_source_library,
            disconnect_source_account,
            get_runner_plugins,
            gamestream::get_gamestream_settings,
            gamestream::update_gamestream_settings,
            gamestream::open_gamestream_link,
            purge_plugin_compile_cache,
            get_wine_runner_status,
            begin_wine_profile_setup,
            get_wine_profile_setup,
            cancel_wine_detection,
            confirm_detected_wine_staging,
            select_wine_staging,
            choose_wine_game_directory,
            remove_wine_setup_directory,
            create_wine_profile,
            start_wine_profile_scan,
            get_wine_scan_status,
            get_wine_scan_page,
            cancel_wine_scan,
            import_wine_games,
            associate_direct_game_with_wine_profile,
            install_dxvk_macos_for_profile,
            use_wine_3d_for_profile,
            retry_wine_game_in_compatibility,
            get_wine_runner_settings,
            set_wine_profile_enabled,
            delete_wine_profile,
            connect_winlator_export_folder,
            import_winlator_shortcuts,
            console_commands::connect_console_rom_folder,
            console_commands::import_console_roms,
            launch_game,
            step_aside_for_game,
            stream_session::stream_session_control,
            install_steam_game,
            get_store_choices,
            open_store_choice,
            platform::get_platform_features,
            nxnative_commands::nxnative_status,
            emulator_commands::emulators_status,
            emulator_commands::emulators_set_switch,
            emulator_commands::emulators_locate,
            emulator_commands::emulators_forget,
            emulator_commands::emulators_install,
            emulator_commands::emulators_add_custom,
            emulator_commands::emulators_update_custom,
            emulator_commands::emulators_locate_custom,
            emulator_commands::emulators_remove_custom,
            emulator_commands::game_emulator,
            emulator_commands::set_game_emulator,
            emulator_commands::choose_game_rom,
            import_emulator_games,
            nxnative_commands::nxnative_choose_checkout,
            nxnative_commands::nxnative_build,
            nxnative_commands::nxnative_cancel_build,
            nxnative_commands::nxnative_games,
            nxnative_commands::nxnative_set_choice,
            nxnative_commands::nxnative_open_link,
            nxnative_commands::nxnative_run_fix,
            nxnative_commands::nxnative_install_all,
            nxnative_commands::nxnative_installed,
            nxnative_commands::nxnative_remove,
            nxnative_commands::nxnative_restore,
            nxnative_commands::nxnative_update,
            folder_access::get_store_folder_access,
            folder_access::grant_store_folder_access,
            playport::is_playport_installed,
            install_epic_game,
            install_epic_pc_game,
            get_epic_pc_runner_status,
            uninstall_epic_game,
            sync_android_games,
            get_moonlight_stream_settings,
            set_moonlight_stream_settings,
            get_epic_install_status,
            get_game_detail,
            set_game_wishlist,
            store::get_store_home,
            store::browse_store_games,
            store::refresh_store_sources,
            store::open_store_offer,
            compatibility::get_host_machine,
            compatibility::fetch_game_compatibility,
            game_media::select_game_media,
            game_media::export_game_media,
            game_media::import_game_media,
            game_media::cancel_game_media_download,
            wallpaper_search::search_wallpapers,
            wallpaper_search::import_wallpaper_candidate,
            wallpaper_credentials::get_wallpaper_credentials,
            wallpaper_credentials::update_wallpaper_credentials,
            preferences::get_preferences,
            preferences::update_preferences,
            preferences::get_data_usage,
            preferences::clear_derived_cache,
            preferences::open_data_folder,
            about::open_orivo_page,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::get_quiky_status,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::search_quiky,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::get_quiky_progress,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::start_quiky_install,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::cancel_quiky_install,
            #[cfg(not(feature = "app-store"))]
            quiky_installer::get_quiky_diagnostics,
            plugin_installer::get_plugin_catalog,
            plugin_installer::refresh_plugin_registry,
            plugin_installer::install_plugin_from_registry,
            plugin_installer::install_plugin_from_file,
            plugin_installer::update_plugin,
            plugin_installer::rollback_plugin,
            plugin_installer::cancel_plugin_update,
            plugin_installer::get_plugin_update_policy,
            plugin_installer::set_plugin_update_policy,
            plugin_installer::uninstall_plugin,
            plugin_store_tabs::list_plugin_store_tabs,
            plugin_store_tabs::open_plugin_store_page,
            runner_commands::get_installed_runners,
            runner_commands::create_runner_profile,
            runner_commands::rename_runner_profile,
            runner_commands::set_runner_profile_enabled,
            runner_commands::set_runner_profile_launch_mode,
            runner_commands::begin_gamestream_pairing,
            runner_commands::create_gamestream_profile,
            runner_commands::probe_gamestream_host,
            runner_commands::gamestream_pairing_status,
            runner_commands::cancel_gamestream_pairing,
            runner_commands::prepare_gamestream_library,
            runner_commands::find_stream_clients,
            fetch_runner_profile_artwork,
            runner_commands::delete_runner_profile,
            runner_commands::grant_runner_profile_directory,
            runner_commands::revoke_runner_profile_directory,
            runner_commands::start_runner_import,
            runner_commands::get_runner_import_status,
            runner_commands::cancel_runner_import,
            plugin_health::get_plugin_health_report,
            plugin_health::resume_plugin,
            plugin_health::get_plugin_journal
        ])
        .run(app_context())
        .expect("error while running Orivo");
}

/// The identifier a desktop development build runs under.
///
/// Every place Orivo keeps data (catalog, game state, artwork, caches, logs)
/// is derived from the app identifier, so a `tauri dev` build that shared it
/// with the installed Orivo would read and rewrite the real library. A library
/// written by an unreleased build can then stop opening in the released one.
/// Development builds get their own identifier, and with it their own folders.
#[cfg(all(debug_assertions, desktop))]
pub(crate) const DEV_IDENTIFIER_SUFFIX: &str = ".dev";

fn app_context() -> tauri::Context<tauri::Wry> {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(all(debug_assertions, desktop))]
    {
        let config = context.config_mut();
        config.identifier.push_str(DEV_IDENTIFIER_SUFFIX);
        config.product_name = Some("Orivo Dev".into());
    }
    context
}

/// `GameDetailError` carries IO and parse detail that must never reach a
/// WebView. Every detail command answers with one short, actionable sentence.
fn game_detail_message(error: GameDetailError) -> String {
    match error {
        GameDetailError::NotFound => "This game is no longer in your library.".into(),
        GameDetailError::Invalid(_) => "Orivo could not read this game request.".into(),
        GameDetailError::Io(_) | GameDetailError::Json(_) => {
            "Orivo could not save this game's state. Try again.".into()
        }
        GameDetailError::Unavailable(_) => "Game details are temporarily unavailable.".into(),
    }
}

#[tauri::command]
fn get_game_detail(
    game_id: String,
    app: AppHandle,
    detail: State<'_, Arc<GameDetailService>>,
    plugin_tabs: State<'_, Arc<plugin_store_tabs::PluginStoreTabs>>,
) -> Result<Option<GameDetailView>, String> {
    let mut owned = game_detail::get_game_detail(detail.inner(), game_id.clone())
        .map_err(game_detail_message)?;
    if let Some(view) = owned.as_mut() {
        if let Ok(dir) = app.path().app_data_dir() {
            let platforms: Vec<&str> = view
                .summary
                .supported_platforms
                .iter()
                .map(|p| match p {
                    game_detail::PlatformView::Windows => "windows",
                    game_detail::PlatformView::Macos => "macos",
                    game_detail::PlatformView::Linux => "linux",
                    game_detail::PlatformView::Ios => "ios",
                    game_detail::PlatformView::Android => "android",
                })
                .collect();
            let available: Vec<&str> = view
                .summary
                .available_platforms
                .iter()
                .map(String::as_str)
                .collect();
            view.summary.compatibility = compatibility::cached_compatibility_for(
                &dir,
                &view.summary.id,
                &view.summary.title,
                &platforms,
                &available,
            );
        }
        return Ok(owned);
    }
    // Not in the library: the Store lists the game, or a plugin's Store tab
    // does. The page is the same one; only what the player can do differs.
    let wishlisted = detail
        .state()
        .wishlisted(&game_id)
        .map_err(game_detail_message)?;
    match store::store_game_detail(&app, &game_id, wishlisted)? {
        Some(view) => Ok(Some(view)),
        None => {
            let mut plugin_view = plugin_tabs.game_detail(&game_id, wishlisted);
            if let Some(view) = plugin_view.as_mut()
                && let Ok(dir) = app.path().app_data_dir()
            {
                view.summary.compatibility = compatibility::cached_compatibility_for(
                    &dir,
                    &view.summary.id,
                    &view.summary.title,
                    &[],
                    &[],
                );
            }
            Ok(plugin_view)
        }
    }
}

#[tauri::command]
fn set_game_wishlist(
    game_id: String,
    wishlisted: bool,
    app: AppHandle,
    detail: State<'_, Arc<GameDetailService>>,
    plugin_tabs: State<'_, Arc<plugin_store_tabs::PluginStoreTabs>>,
) -> Result<WishlistMutationView, String> {
    let listed_elsewhere = store::lists_game(&app, &game_id)? || plugin_tabs.lists_game(&game_id);
    game_detail::set_game_wishlist(detail.inner(), game_id, wishlisted, listed_elsewhere)
        .map_err(game_detail_message)
}

/// The single catalog write path. Persisting and republishing the derived
/// detail projection together is what keeps the detail page and the Store from
/// serving a snapshot the Library has already replaced.
fn persist_catalog(catalog: &Catalog, path: &Path) -> Result<(), CatalogError> {
    catalog.save_atomically(path)?;
    refresh_detail_projection(catalog);
    Ok(())
}

/// A stale projection must never fail a mutation that is already durable on
/// disk: the next successful write republishes the same data.
fn refresh_detail_projection(catalog: &Catalog) {
    if let Some(detail) = DETAIL_PROJECTION.get()
        && project_presentation_catalog(detail, catalog).is_err()
    {
        eprintln!("orivo: the game detail projection could not be refreshed");
    }
}

/// The detail page must resolve exactly what the Library renders. The Library
/// paints `presentation_catalog`, so projecting the raw stored catalog would
/// leave every showcase card — the whole library on a fresh profile — pointing
/// at a game the detail service has never heard of.
fn project_presentation_catalog(
    detail: &GameDetailService,
    stored_catalog: &Catalog,
) -> Result<(), GameDetailError> {
    // The detail projection is a reachability superset: it always includes the
    // showcase games so that, when the debug toggle surfaces them, their detail
    // pages resolve. The Library alone decides whether they are shown.
    let presentation = presentation_catalog(stored_catalog, true);
    match detail.replace_catalog(&presentation) {
        Ok(()) => Ok(()),
        // One record the detail service refuses must not freeze the projection
        // at its startup contents: drop that record and keep the rest current.
        Err(_) => detail.replace_catalog(&projectable_catalog(detail, &presentation)),
    }
}

fn projectable_catalog(detail: &GameDetailService, presentation: &Catalog) -> Catalog {
    let mut template = presentation.clone();
    template.games.clear();
    let mut projectable = template.clone();
    for game in &presentation.games {
        let mut candidate = template.clone();
        candidate.games = vec![game.clone()];
        if GameDetailService::from_catalog(
            &candidate,
            Arc::clone(detail.state()),
            detail.media_cache_dir().map(Path::to_path_buf),
        )
        .is_ok()
        {
            projectable.games.push(game.clone());
        } else {
            // `{:?}` so a hostile identifier cannot forge log lines.
            eprintln!(
                "orivo: game {:?} was skipped by the detail projection",
                game.id
            );
        }
    }
    projectable
}

/// Resolve the one opaque file name a `game-media:` request may address.
/// Everything else — nested paths, absolute paths, traversal, percent escapes —
/// fails the opaque-name check and is answered with 404.
fn game_media_requested_file(uri: &str) -> Option<&str> {
    let path = uri.split(['?', '#']).next().unwrap_or(uri);
    // `game-media:<name>` carries no authority, so it arrives whole; the
    // `//authority/<name>` forms come from the platforms that rewrite a custom
    // scheme onto an http origin.
    let (_, rest) = path.split_once(':')?;
    let rest = match rest.strip_prefix("//") {
        Some(authority_and_path) => authority_and_path.split_once('/')?.1,
        None => rest,
    };
    // Exactly one opaque segment. A request that tries to describe a path at
    // all is refused rather than reinterpreted.
    if rest.contains('/') {
        return None;
    }
    game_detail::valid_opaque_file_name(rest).then_some(rest)
}

/// Parse a single byte range. Multi-range requests and unusable specs return
/// `None`; the caller decides between a full body and 416.
fn parse_media_byte_range(header_value: &str, length: u64) -> Option<(u64, u64)> {
    let spec = header_value.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') || length == 0 {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = match (start.trim(), end.trim()) {
        ("", "") => return None,
        // A suffix range asks for the final N bytes.
        ("", suffix) => {
            let suffix = suffix.parse::<u64>().ok()?.min(length);
            if suffix == 0 {
                return None;
            }
            (length - suffix, length - 1)
        }
        (start, "") => (start.parse::<u64>().ok()?, length - 1),
        (start, end) => (start.parse::<u64>().ok()?, end.parse::<u64>().ok()?),
    };
    if start > end || start >= length {
        return None;
    }
    let end = end.min(length - 1);
    // Serving fewer bytes than requested is allowed and keeps a 250 MB video
    // from being buffered in one response.
    let end = end.min(start.saturating_add(MAX_MEDIA_RANGE_CHUNK_BYTES - 1));
    Some((start, end))
}

fn read_media_slice(path: &Path, start: u64, length: u64) -> Option<Vec<u8>> {
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut body = vec![0_u8; usize::try_from(length).ok()?];
    file.read_exact(&mut body).ok()?;
    Some(body)
}

/// The format is sniffed from the file itself. A stored file name is never
/// allowed to declare what the WebView should treat the bytes as, nor how much
/// of them may be answered at once.
fn media_format(path: &Path) -> Option<game_media::MediaFormat> {
    let mut head = [0_u8; MEDIA_MAGIC_PROBE_BYTES];
    let read = fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .unwrap_or(0);
    game_media::MediaFormat::from_magic(&head[..read])
}

fn media_content_type(format: Option<game_media::MediaFormat>) -> &'static str {
    format
        .map(game_media::MediaFormat::mime)
        .unwrap_or("application/octet-stream")
}

/// How much of a file a request without a `Range` header may be answered with.
///
/// Images are served whole: they are already bounded by the import cap, and an
/// unrequested 206 is what a WebView renders as a broken `<img>`. Only video —
/// and anything whose format could not be established — keeps the bounded
/// window, because reading a 250 MB file into one `Vec` on the protocol thread
/// is never worth it and a `<video>` asks for the rest with a `Range`.
fn unranged_media_chunk(format: Option<game_media::MediaFormat>, length: u64) -> u64 {
    let limit = match format {
        Some(game_media::MediaFormat::Mp4) | None => MAX_MEDIA_RANGE_CHUNK_BYTES,
        Some(_) => game_media::MAX_IMAGE_BYTES.max(MAX_MEDIA_RANGE_CHUNK_BYTES),
    };
    limit.min(length)
}

fn media_scheme_error(status: tauri::http::StatusCode) -> tauri::http::Response<Vec<u8>> {
    tauri::http::Response::builder()
        .status(status)
        .header(tauri::http::header::CONTENT_TYPE, "text/plain")
        .body(Vec::new())
        .unwrap_or_default()
}

fn game_media_scheme_response(
    app: &AppHandle,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let Ok(app_data) = app.path().app_data_dir() else {
        return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
    };
    game_media_response(&app_data.join(game_media::MEDIA_DIRECTORY), request)
}

fn game_media_response(
    media_dir: &Path,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let uri = request.uri().to_string();
    let Some(file_name) = game_media_requested_file(&uri) else {
        return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
    };
    let path = media_dir.join(file_name);
    // A symlink planted under an opaque-looking name must never be followed:
    // the scheme only ever serves a regular file this app wrote itself.
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
    }

    let length = metadata.len();
    let format = media_format(&path);
    let content_type = media_content_type(format);
    let requested_range = request
        .headers()
        .get(tauri::http::header::RANGE)
        .and_then(|value| value.to_str().ok());

    let Some(range) = requested_range else {
        // An image is answered whole with a 200; video keeps the bounded window
        // and lets the element ask for the rest.
        let chunk = unranged_media_chunk(format, length);
        let Some(body) = read_media_slice(&path, 0, chunk) else {
            return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
        };
        if chunk == length {
            return tauri::http::Response::builder()
                .status(tauri::http::StatusCode::OK)
                .header(tauri::http::header::CONTENT_TYPE, content_type)
                .header(tauri::http::header::ACCEPT_RANGES, "bytes")
                .header(tauri::http::header::CONTENT_LENGTH, length)
                .body(body)
                .unwrap_or_else(|_| media_scheme_error(tauri::http::StatusCode::NOT_FOUND));
        }
        return tauri::http::Response::builder()
            .status(tauri::http::StatusCode::PARTIAL_CONTENT)
            .header(tauri::http::header::CONTENT_TYPE, content_type)
            .header(tauri::http::header::ACCEPT_RANGES, "bytes")
            .header(
                tauri::http::header::CONTENT_RANGE,
                format!("bytes 0-{}/{length}", chunk - 1),
            )
            .header(tauri::http::header::CONTENT_LENGTH, body.len())
            .body(body)
            .unwrap_or_else(|_| media_scheme_error(tauri::http::StatusCode::NOT_FOUND));
    };

    // `<video>` seeks with ranges. An unsatisfiable range gets 416 with the
    // real size so the element can retry instead of failing playback.
    let Some((start, end)) = parse_media_byte_range(range, length) else {
        return tauri::http::Response::builder()
            .status(tauri::http::StatusCode::RANGE_NOT_SATISFIABLE)
            .header(
                tauri::http::header::CONTENT_RANGE,
                format!("bytes */{length}"),
            )
            .header(tauri::http::header::ACCEPT_RANGES, "bytes")
            .body(Vec::new())
            .unwrap_or_else(|_| media_scheme_error(tauri::http::StatusCode::NOT_FOUND));
    };
    let Some(body) = read_media_slice(&path, start, end - start + 1) else {
        return media_scheme_error(tauri::http::StatusCode::NOT_FOUND);
    };
    tauri::http::Response::builder()
        .status(tauri::http::StatusCode::PARTIAL_CONTENT)
        .header(tauri::http::header::CONTENT_TYPE, content_type)
        .header(tauri::http::header::ACCEPT_RANGES, "bytes")
        .header(
            tauri::http::header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{length}"),
        )
        .header(tauri::http::header::CONTENT_LENGTH, body.len())
        .body(body)
        .unwrap_or_else(|_| media_scheme_error(tauri::http::StatusCode::NOT_FOUND))
}

/// Plugins are discovered only after a user explicitly opens the emulator
/// flow. Filesystem parsing and component hashing stay off the WebView/UI
/// executor, and malformed components degrade into a per-plugin state.
#[tauri::command]
async fn get_runner_plugins(state: State<'_, AppState>) -> Result<Vec<RunnerPluginView>, String> {
    let lease_flag = Arc::clone(&state.plugin_discovery_in_flight);
    if lease_flag
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("Plugin discovery is already in progress.".into());
    }
    let root = state.plugin_root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _lease = PluginDiscoveryLease(lease_flag);
        // The "Add an emulator" flow is user-initiated, so the compile cache may
        // open from here on — see `plugin_compile_cache::permit`.
        plugin_compile_cache::permit();
        let runtime = PluginRuntime::shared().map_err(|error| error.to_string())?;
        Ok::<_, String>(
            PluginRegistry::new(root, HostCompatibility::v1(env!("CARGO_PKG_VERSION")))
                .runner_plugins(&runtime),
        )
    })
    .await
    .map_err(|error| format!("Plugin discovery did not finish: {error}"))?
}

/// Throw away every compiled component, and report how many were removed.
///
/// The sixth promise of the plugin plan: removing or disabling a plugin keeps
/// the games, the preferences and the sessions, and only a plugin's regenerable
/// caches may be deleted. This is the door for Settings › Plugins, and it is
/// always safe to open — a component whose artifact is gone is compiled again on
/// the next open.
#[tauri::command]
async fn purge_plugin_compile_cache() -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(plugin_compile_cache::purge)
        .await
        .map_err(|error| format!("The plugin cache could not be purged: {error}"))?
}

fn wine_runner_status_view() -> WineRunnerStatusView {
    if cfg!(target_os = "macos") && !cfg!(feature = "app-store") {
        WineRunnerStatusView {
            state: "ready",
            available: true,
            message: "Built-in Wine-Staging runner. Select a Wine-Staging installation to create a profile."
                .into(),
            version: "built-in",
        }
    } else {
        WineRunnerStatusView {
            state: "unavailable",
            available: false,
            message: if cfg!(feature = "app-store") {
                "Wine runners are not available in the Mac App Store edition.".into()
            } else {
                "Wine-Staging profiles are available on macOS only.".into()
            },
            version: "built-in",
        }
    }
}

fn require_wine_runner_platform() -> Result<(), String> {
    if cfg!(target_os = "macos") && !cfg!(feature = "app-store") {
        Ok(())
    } else if cfg!(feature = "app-store") {
        Err("Wine runners are not available in the Mac App Store edition.".into())
    } else {
        Err("Wine-Staging profiles are available on macOS only.".into())
    }
}

/// Winlator is an Android application, so this runner exists nowhere else. The
/// check is host-side rather than UI-side so a stale or forged WebView request
/// cannot reach the intent layer on a desktop build.
fn require_winlator_runner_platform() -> Result<(), String> {
    if cfg!(target_os = "android") {
        Ok(())
    } else {
        Err(winlator_runner::WinlatorRunnerError::PlatformUnsupported.to_string())
    }
}

/// Whether Orivo is running on an Apple Silicon (M-series) Mac. On such
/// machines the D3D10/11 → Metal path (DXVK-macOS) is the default graphics
/// backend so the user never enables it by hand.
///
/// This reads the `hw.optional.arm64` capability rather than the compile-time
/// architecture, so it stays correct even for an x86_64 Orivo build translated
/// by Rosetta on an M-series Mac. The result never crosses the WebView
/// boundary; it only selects a value from the closed host-owned graphics enum.
#[cfg(target_os = "macos")]
fn macos_is_apple_silicon() -> bool {
    use std::sync::OnceLock;
    static APPLE_SILICON: OnceLock<bool> = OnceLock::new();
    *APPLE_SILICON.get_or_init(|| {
        let mut value: i64 = 0;
        let mut size = std::mem::size_of::<i64>();
        // SAFETY: `sysctlbyname` only writes up to `size` bytes into `value`
        // and updates `size`; the name is a fixed NUL-terminated string.
        let result = unsafe {
            libc::sysctlbyname(
                b"hw.optional.arm64\0".as_ptr() as *const libc::c_char,
                &mut value as *mut i64 as *mut libc::c_void,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        result == 0 && value == 1
    })
}

#[cfg(not(target_os = "macos"))]
fn macos_is_apple_silicon() -> bool {
    false
}

fn next_wine_opaque_id(state: &AppState, kind: &str) -> String {
    let sequence = state
        .wine_operation_sequence
        .fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let mut digest = Sha256::new();
    digest.update(kind.as_bytes());
    digest.update(nanos.to_le_bytes());
    digest.update(sequence.to_le_bytes());
    digest.update(std::process::id().to_le_bytes());
    let hash = format!("{:x}", digest.finalize());
    format!("{kind}-{}", &hash[..24])
}

fn valid_wine_opaque_id(value: &str) -> bool {
    value.len() <= 128
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

fn safe_wine_label(path: &Path, fallback: &str) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .map(|name| name.chars().take(96).collect())
        .unwrap_or_else(|| fallback.into())
}

fn wine_directory_view_id(profile_or_setup: &str, directory: &Path) -> String {
    let mut digest = Sha256::new();
    digest.update(profile_or_setup.as_bytes());
    digest.update(directory.as_os_str().as_encoded_bytes());
    let hash = format!("{:x}", digest.finalize());
    format!("grant-{}", &hash[..24])
}

fn wine_detection_phase_name(phase: WineDetectionPhase) -> &'static str {
    match phase {
        WineDetectionPhase::Detecting => "detecting",
        WineDetectionPhase::Ready => "ready",
        WineDetectionPhase::Unavailable => "unavailable",
        WineDetectionPhase::Cancelled => "cancelled",
        WineDetectionPhase::Failed => "error",
    }
}

fn wine_setup_view(setup_id: String, setup: &WineSetupSession) -> WineSetupView {
    let (detection_state, detection_message) = setup
        .detection
        .state
        .lock()
        .map(|detection| {
            (
                wine_detection_phase_name(detection.phase),
                detection.message.clone(),
            )
        })
        .unwrap_or((
            "error",
            "Wine-Staging detection is temporarily unavailable.".into(),
        ));
    WineSetupView {
        setup_id: setup_id.clone(),
        wine_label: setup
            .wine_binary
            .as_deref()
            .map(|path| safe_wine_label(path, "Wine-Staging")),
        detected_wine_label: setup
            .wine_binary
            .is_none()
            .then_some(())
            .and_then(|_| setup.detected_wine_binary.as_deref())
            .map(|path| safe_wine_label(path, "Wine-Staging")),
        detection_state,
        detection_message,
        directories: setup
            .game_directories
            .iter()
            .map(|(id, path)| WineDirectoryView {
                id: id.clone(),
                label: safe_wine_label(path, "Authorized game folder"),
            })
            .collect(),
    }
}

fn wine_profile_view(catalog: &Catalog, profile: &WineProfile) -> WineProfileView {
    let imported_games = catalog
        .wine_inventory
        .iter()
        .filter(|entry| entry.profile_id == profile.id)
        .count();
    let last_import_summary = if imported_games == 1 {
        "1 imported game".into()
    } else {
        format!("{imported_games} imported games")
    };
    WineProfileView {
        id: profile.id.clone(),
        display_name: profile.display_name.clone(),
        enabled: profile.enabled,
        wine_label: safe_wine_label(&profile.wine_binary, "Wine-Staging"),
        directories: profile
            .game_directories
            .iter()
            .map(|directory| WineDirectoryView {
                id: wine_directory_view_id(&profile.id, directory),
                label: safe_wine_label(directory, "Authorized game folder"),
            })
            .collect(),
        last_import_at: profile.last_imported_at,
        last_import_summary,
        graphics_backend: match &profile.graphics.backend {
            WineGraphicsBackend::WineD3d => "wine_d3d",
            WineGraphicsBackend::DxvkMacos => "dxvk_macos",
            WineGraphicsBackend::Dxmt => "dxmt",
            WineGraphicsBackend::D3dMetal => "d3d_metal",
            WineGraphicsBackend::Auto => "auto",
        },
        graphics_summary: match &profile.graphics.backend {
            WineGraphicsBackend::WineD3d => "Wine 3D · mode de compatibilité",
            WineGraphicsBackend::DxvkMacos => {
                "DXVK-macOS · DirectX 10/11 via MoltenVK vers Metal (par défaut sur Apple Silicon)"
            }
            WineGraphicsBackend::Dxmt => {
                "DXMT · DirectX 10/11 via Metal, en attente d’un moteur Wine compatible"
            }
            WineGraphicsBackend::D3dMetal => "D3DMetal · DirectX 11/12 via Whisky",
            WineGraphicsBackend::Auto => "Compatibilité automatique par jeu",
        },
    }
}

fn wine_settings_view(catalog: &Catalog) -> WineSettingsView {
    let mut profiles = catalog
        .wine_profiles
        .iter()
        .map(|profile| wine_profile_view(catalog, profile))
        .collect::<Vec<_>>();
    profiles.sort_by(|left, right| left.display_name.cmp(&right.display_name));
    WineSettingsView {
        runner: wine_runner_status_view(),
        profiles,
    }
}

fn wine_graphics_backend_label(backend: WineGraphicsBackend) -> &'static str {
    match backend {
        WineGraphicsBackend::WineD3d => "Wine 3D",
        WineGraphicsBackend::DxvkMacos => "DXVK-macOS",
        WineGraphicsBackend::Dxmt => "DXMT",
        WineGraphicsBackend::D3dMetal => "D3DMetal",
        WineGraphicsBackend::Auto => "automatic compatibility",
    }
}

#[tauri::command]
fn get_wine_runner_status() -> WineRunnerStatusView {
    wine_runner_status_view()
}

#[tauri::command]
async fn begin_wine_profile_setup(state: State<'_, AppState>) -> Result<WineSetupView, String> {
    require_wine_runner_platform()?;
    let setup_id = next_wine_opaque_id(&state, "wine-setup");
    let session = WineSetupSession::new();
    let detection = Arc::clone(&session.detection);
    {
        let mut setups = state
            .wine_setups
            .lock()
            .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
        while setups.len() >= MAX_WINE_SETUP_SESSIONS {
            let Some(oldest) = setups.keys().next().cloned() else {
                break;
            };
            if let Some(evicted) = setups.remove(&oldest) {
                evicted.detection.cancelled.store(true, Ordering::Release);
            }
        }
        setups.insert(setup_id.clone(), session);
    }

    // Discovery happens in a cancellable worker after the user opens this
    // optional panel. It only identifies a conventional candidate; it never
    // executes Wine until the user explicitly confirms it.
    let worker_setups = Arc::clone(&state.wine_setups);
    let worker_setup_id = setup_id.clone();
    let worker_detection = Arc::clone(&detection);
    tauri::async_runtime::spawn_blocking(move || {
        let result = wine_runner::detect_wine_staging(&worker_detection.cancelled);
        let (mut phase, mut message, detected) =
            if worker_detection.cancelled.load(Ordering::Acquire) {
                (
                    WineDetectionPhase::Cancelled,
                    "Wine-Staging detection was cancelled.".to_string(),
                    None,
                )
            } else {
                match result {
                Ok(Some(binary)) => (
                    WineDetectionPhase::Ready,
                    "A Wine-Staging candidate was found. Confirm it before Orivo uses it.".into(),
                    Some(binary),
                ),
                Ok(None) => (
                    WineDetectionPhase::Unavailable,
                    "Wine-Staging was not found automatically. Select its Wine binary to continue."
                        .into(),
                    None,
                ),
                Err(wine_runner::WineRunnerError::Cancelled) => (
                    WineDetectionPhase::Cancelled,
                    "Wine-Staging detection was cancelled.".into(),
                    None,
                ),
                Err(error) => (WineDetectionPhase::Failed, error.to_string(), None),
            }
            };
        if let Some(binary) = detected
            && !worker_detection.cancelled.load(Ordering::Acquire)
            && let Ok(mut setups) = worker_setups.lock()
            && let Some(setup) = setups.get_mut(&worker_setup_id)
            && Arc::ptr_eq(&setup.detection, &worker_detection)
        {
            setup.detected_wine_binary = Some(binary);
        }
        if worker_detection.cancelled.load(Ordering::Acquire) {
            phase = WineDetectionPhase::Cancelled;
            message = "Wine-Staging detection was cancelled.".into();
        }
        // Publish Ready only after the setup registry owns the candidate, so
        // a poll can never observe a completed detection with no confirmation
        // target to act on.
        if let Ok(mut status) = worker_detection.state.lock() {
            status.phase = phase;
            status.message = message;
        }
    });

    let setups = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
    let setup = setups
        .get(&setup_id)
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    Ok(wine_setup_view(setup_id, setup))
}

#[tauri::command]
fn get_wine_profile_setup(
    setup_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&setup_id) {
        return Err("This Wine setup is no longer available. Start again.".into());
    }
    let setups = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
    let setup = setups
        .get(&setup_id)
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    Ok(wine_setup_view(setup_id, setup))
}

#[tauri::command]
fn cancel_wine_detection(
    setup_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&setup_id) {
        return Err("This Wine setup is no longer available. Start again.".into());
    }
    let setups = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
    let setup = setups
        .get(&setup_id)
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    setup.detection.cancelled.store(true, Ordering::Release);
    if let Ok(mut detection) = setup.detection.state.lock() {
        detection.phase = WineDetectionPhase::Cancelled;
        detection.message =
            "Wine-Staging detection was cancelled. You can select Wine manually.".into();
    }
    Ok(wine_setup_view(setup_id, setup))
}

#[tauri::command]
async fn confirm_detected_wine_staging(
    setup_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&setup_id) {
        return Err("This Wine setup is no longer available. Start again.".into());
    }
    let candidate = {
        let setups = state
            .wine_setups
            .lock()
            .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
        let setup = setups
            .get(&setup_id)
            .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
        if setup.wine_binary.is_some() {
            return Ok(wine_setup_view(setup_id, setup));
        }
        let candidate = setup.detected_wine_binary.clone().ok_or_else(|| {
            "No Wine-Staging installation is ready to confirm. Select Wine manually instead."
                .to_string()
        })?;
        setup.detection.cancelled.store(true, Ordering::Release);
        candidate
    };
    let wine_binary = tauri::async_runtime::spawn_blocking(move || {
        wine_runner::probe_wine_staging(&candidate, &AtomicBool::new(false))
    })
    .await
    .map_err(|_| "Wine-Staging validation did not finish. Try again.".to_string())?
    .map_err(|error| error.to_string())?;

    let mut setups = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
    let setup = setups
        .get_mut(&setup_id)
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    if setup.wine_binary.is_none() {
        setup.wine_binary = Some(wine_binary);
        setup.detected_wine_binary = None;
    }
    if let Ok(mut detection) = setup.detection.state.lock() {
        detection.phase = WineDetectionPhase::Ready;
        detection.message = "Wine-Staging was validated for this profile.".into();
    }
    Ok(wine_setup_view(setup_id, setup))
}

#[tauri::command]
fn choose_wine_game_directory(
    setup_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    #[cfg(mobile)]
    return Err("Wine is not available on this device.".into());
    #[cfg(desktop)]
    {
        require_wine_runner_platform()?;
        if !valid_wine_opaque_id(&setup_id) {
            return Err("This Wine setup is no longer available. Start again.".into());
        }
        let Some(selected) = rfd::FileDialog::new()
            .set_title("Choose a Windows games folder for this Wine profile")
            .pick_folder()
        else {
            let setups = state
                .wine_setups
                .lock()
                .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
            let setup = setups.get(&setup_id).ok_or_else(|| {
                "This Wine setup is no longer available. Start again.".to_string()
            })?;
            return Ok(wine_setup_view(setup_id, setup));
        };

        let directory = fs::canonicalize(selected).map_err(|_| {
            "Orivo could not access that folder. Choose a readable games folder.".to_string()
        })?;
        if !directory.is_dir() {
            return Err("Choose a folder containing your Windows games.".into());
        }

        let mut setups = state
            .wine_setups
            .lock()
            .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
        let setup = setups
            .get_mut(&setup_id)
            .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
        if !setup
            .game_directories
            .values()
            .any(|existing| existing == &directory)
        {
            let directory_id = next_wine_opaque_id(&state, "wine-directory");
            setup.game_directories.insert(directory_id, directory);
        }
        Ok(wine_setup_view(setup_id, setup))
    }
}

#[tauri::command]
fn remove_wine_setup_directory(
    setup_id: String,
    directory_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&setup_id) || !valid_wine_opaque_id(&directory_id) {
        return Err("This Wine setup is no longer available. Start again.".into());
    }
    let mut setups = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
    let setup = setups
        .get_mut(&setup_id)
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    setup.game_directories.remove(&directory_id);
    Ok(wine_setup_view(setup_id, setup))
}

#[tauri::command]
fn get_wine_runner_settings(state: State<'_, AppState>) -> Result<WineSettingsView, String> {
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    Ok(wine_settings_view(&catalog))
}

#[tauri::command]
fn set_wine_profile_enabled(
    profile_id: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<WineSettingsView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&profile_id) {
        return Err("This Wine profile is no longer available.".into());
    }
    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .clone();
    let profile = next
        .wine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| "This Wine profile is no longer available.".to_string())?;
    profile.enabled = enabled;
    persist_catalog(&next, &state.catalog_path)
        .map_err(|_| "Orivo could not save this Wine profile change. Try again.".to_string())?;
    let response = wine_settings_view(&next);
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    *catalog = next;
    drop(catalog);
    if !enabled {
        if let Ok(jobs) = state.wine_scan_jobs.lock() {
            for job in jobs.values() {
                if job.profile_id == profile_id {
                    job.cancelled.store(true, Ordering::Release);
                    if let Ok(mut scan) = job.state.lock() {
                        scan.phase = WineScanPhase::Cancelled;
                        scan.message =
                            "Wine import was cancelled because this profile was disabled.".into();
                    }
                }
            }
        }
    }
    Ok(response)
}

#[tauri::command]
fn delete_wine_profile(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<WineSettingsView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&profile_id) {
        return Err("This Wine profile is no longer available.".into());
    }
    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .clone();
    if !next
        .remove_wine_profile(&profile_id)
        .map_err(|_| "This Wine profile could not be removed.".to_string())?
    {
        return Err("This Wine profile is no longer available.".into());
    }
    persist_catalog(&next, &state.catalog_path)
        .map_err(|_| "Orivo could not save this Wine profile change. Try again.".to_string())?;
    let response = wine_settings_view(&next);
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    *catalog = next;
    drop(catalog);

    if let Ok(mut jobs) = state.wine_scan_jobs.lock() {
        for job in jobs.values() {
            if job.profile_id == profile_id {
                job.cancelled.store(true, Ordering::Release);
            }
        }
        jobs.retain(|_, job| job.profile_id != profile_id);
    }
    Ok(response)
}

#[tauri::command]
async fn select_wine_staging(
    setup_id: String,
    state: State<'_, AppState>,
) -> Result<WineSetupView, String> {
    #[cfg(mobile)]
    return Err("Wine is not available on this device.".into());
    #[cfg(desktop)]
    {
        require_wine_runner_platform()?;
        if !valid_wine_opaque_id(&setup_id) {
            return Err("This Wine setup is no longer available. Start again.".into());
        }
        // A manual picker supersedes discovery. This prevents a late background
        // candidate from overwriting the binary the user explicitly chose.
        {
            let setups = state
                .wine_setups
                .lock()
                .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
            let setup = setups.get(&setup_id).ok_or_else(|| {
                "This Wine setup is no longer available. Start again.".to_string()
            })?;
            setup.detection.cancelled.store(true, Ordering::Release);
            if let Ok(mut detection) = setup.detection.state.lock() {
                detection.phase = WineDetectionPhase::Cancelled;
                detection.message = "Automatic Wine-Staging detection was cancelled.".into();
            }
        }
        let Some(selected) = rfd::FileDialog::new()
            .set_title("Select the Wine-Staging wine binary")
            .pick_file()
        else {
            let setups = state
                .wine_setups
                .lock()
                .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
            let setup = setups.get(&setup_id).ok_or_else(|| {
                "This Wine setup is no longer available. Start again.".to_string()
            })?;
            return Ok(wine_setup_view(setup_id, setup));
        };

        // Version probing can start a native binary, so it stays off the UI
        // executor and only receives a fixed `--version` argument.
        let wine_binary = tauri::async_runtime::spawn_blocking(move || {
            wine_runner::probe_wine_staging(&selected, &AtomicBool::new(false))
        })
        .await
        .map_err(|_| "Wine-Staging validation did not finish. Try again.".to_string())?
        .map_err(|error| error.to_string())?;

        let mut setups = state
            .wine_setups
            .lock()
            .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?;
        let setup = setups
            .get_mut(&setup_id)
            .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
        setup.wine_binary = Some(wine_binary);
        setup.detected_wine_binary = None;
        if let Ok(mut detection) = setup.detection.state.lock() {
            detection.phase = WineDetectionPhase::Ready;
            detection.message = "Wine-Staging was validated for this profile.".into();
        }
        Ok(wine_setup_view(setup_id, setup))
    }
}

#[tauri::command]
async fn create_wine_profile(
    setup_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> Result<WineProfileCreatedView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&setup_id) {
        return Err("This Wine setup is no longer available. Start again.".into());
    }
    let setup = state
        .wine_setups
        .lock()
        .map_err(|_| "Wine setup is temporarily unavailable.".to_string())?
        .get(&setup_id)
        .cloned()
        .ok_or_else(|| "This Wine setup is no longer available. Start again.".to_string())?;
    let wine_binary = setup.wine_binary.ok_or_else(|| {
        "Select a valid Wine-Staging installation before creating a profile.".to_string()
    })?;
    let game_directories = setup.game_directories.into_values().collect::<Vec<_>>();
    if game_directories.is_empty() {
        return Err("Choose at least one Windows games folder for this profile.".into());
    }

    let profile_id = next_wine_opaque_id(&state, "wine-profile");
    let prefix = state.wine_prefix_root.join(&profile_id);
    let trimmed_name = display_name.trim().to_string();
    let profile = WineProfile {
        id: profile_id.clone(),
        display_name: trimmed_name,
        wine_binary,
        prefix: prefix.clone(),
        game_directories,
        graphics: WineGraphicsOptions::default(),
        dxmt_engine_supported: None,
        macos_retina_mode_enabled: None,
        enabled: true,
        last_imported_at: None,
    };

    // Reprobe the selected binary and create only the generated, dedicated
    // prefix directory through the runner host. Wine itself initialises it on
    // first launch through the controlled WINEPREFIX environment; no external
    // prefix is touched or adopted.
    profile
        .validate()
        .map_err(|_| "Give this Wine profile a valid name and games folder.".to_string())?;
    let (validated_binary, managed_prefix, dxmt_engine_supported) =
        tauri::async_runtime::spawn_blocking({
            let wine_binary = profile.wine_binary.clone();
            let profile_id = profile_id.clone();
            let prefix_root = state.wine_prefix_root.clone();
            move || -> Result<(PathBuf, PathBuf, bool), wine_runner::WineRunnerError> {
                let wine = wine_runner::probe_wine_staging(&wine_binary, &AtomicBool::new(false))?;
                let dxmt_engine_supported = matches!(
                    wine_runner::probe_dxmt_wine_engine_for_validated_binary(
                        &wine,
                        &AtomicBool::new(false),
                    )?,
                    wine_runner::DxmtWineEngineSupport::Supported
                );
                let prefix = wine_runner::create_managed_prefix(&prefix_root, &profile_id)?;
                Ok((wine, prefix, dxmt_engine_supported))
            }
        })
        .await
        .map_err(|_| "Wine profile validation did not finish. Try again.".to_string())?
        .map_err(|error| error.to_string())?;
    let mut profile = profile;
    profile.wine_binary = validated_binary;
    profile.prefix = managed_prefix;
    profile.dxmt_engine_supported = Some(dxmt_engine_supported);
    profile
        .validate()
        .map_err(|_| "Give this Wine profile a valid name and games folder.".to_string())?;

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .clone();
    next.upsert_wine_profile(profile.clone())
        .map_err(|_| "This Wine profile could not be created.".to_string())?;
    persist_catalog(&next, &state.catalog_path)
        .map_err(|_| "Orivo could not save this Wine profile. Try again.".to_string())?;
    let profile_view = wine_profile_view(&next, &profile);
    {
        let mut catalog = state
            .catalog
            .write()
            .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
        *catalog = next;
    }
    if let Ok(mut setups) = state.wine_setups.lock() {
        setups.remove(&setup_id);
    }
    Ok(WineProfileCreatedView {
        profile_id,
        profile: profile_view,
    })
}

fn wine_scan_phase_name(phase: WineScanPhase) -> &'static str {
    match phase {
        WineScanPhase::Scanning => "scanning",
        WineScanPhase::Ready => "ready",
        WineScanPhase::Cancelled => "cancelled",
        WineScanPhase::Failed => "error",
    }
}

fn wine_scan_job_view(job_id: &str, job: &WineScanJob) -> Result<WineScanJobView, String> {
    let scan = job
        .state
        .lock()
        .map_err(|_| "Wine import status is temporarily unavailable.".to_string())?;
    Ok(WineScanJobView {
        job_id: job_id.into(),
        profile_id: job.profile_id.clone(),
        state: wine_scan_phase_name(scan.phase),
        scanned_files: scan.scanned_files,
        found_games: scan.candidates.len(),
        message: scan.message.clone(),
        complete: scan.phase != WineScanPhase::Scanning,
    })
}

fn wine_scan_cursor(job_id: &str, offset: usize) -> String {
    format!("wine-page:{job_id}:{offset}")
}

fn wine_scan_cursor_offset(job_id: &str, cursor: Option<String>) -> Result<usize, String> {
    let Some(cursor) = cursor else {
        return Ok(0);
    };
    let Some(offset) = cursor
        .strip_prefix(&format!("wine-page:{job_id}:"))
        .and_then(|value| value.parse::<usize>().ok())
    else {
        return Err("This Wine import page is no longer available. Refresh the scan.".into());
    };
    Ok(offset)
}

#[tauri::command]
fn start_wine_profile_scan(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<WineScanJobView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&profile_id) {
        return Err("This Wine profile is no longer available.".into());
    }
    let profile = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .wine_profile(&profile_id)
        .cloned()
        .ok_or_else(|| "This Wine profile is no longer available.".to_string())?;
    if !profile.enabled {
        return Err("This Wine profile is disabled. Enable it before importing games.".into());
    }

    let job_id = next_wine_opaque_id(&state, "wine-scan");
    let job = Arc::new(WineScanJob {
        profile_id: profile_id.clone(),
        cancelled: Arc::new(AtomicBool::new(false)),
        state: Mutex::new(WineScanJobState {
            phase: WineScanPhase::Scanning,
            scanned_files: 0,
            candidates: Vec::new(),
            message: "Scanning the folders allowed for this Wine profile…".into(),
        }),
    });
    {
        let mut jobs = state
            .wine_scan_jobs
            .lock()
            .map_err(|_| "Wine import is temporarily unavailable.".to_string())?;
        while jobs.len() >= MAX_WINE_SCAN_JOBS {
            let Some(oldest) = jobs.keys().next().cloned() else {
                break;
            };
            if let Some(evicted) = jobs.remove(&oldest) {
                evicted.cancelled.store(true, Ordering::Release);
                if let Ok(mut scan) = evicted.state.lock() {
                    scan.phase = WineScanPhase::Cancelled;
                    scan.message = "Wine import was cancelled because its preview expired.".into();
                }
            }
        }
        jobs.insert(job_id.clone(), Arc::clone(&job));
    }

    let worker_job = Arc::clone(&job);
    tauri::async_runtime::spawn_blocking(move || {
        let cancellation = Arc::clone(&worker_job.cancelled);
        let result = wine_runner::scan_wine_games(
            &profile,
            &cancellation,
            wine_runner::ScanLimits::default(),
            |scanned_files| {
                if let Ok(mut scan) = worker_job.state.lock() {
                    if scan.phase == WineScanPhase::Scanning {
                        scan.scanned_files = scanned_files;
                    }
                }
            },
        );
        let Ok(mut scan) = worker_job.state.lock() else {
            return;
        };
        if worker_job.cancelled.load(Ordering::Acquire) {
            scan.phase = WineScanPhase::Cancelled;
            scan.message = "Wine import was cancelled.".into();
            return;
        }
        match result {
            Ok(result) => {
                scan.phase = WineScanPhase::Ready;
                scan.scanned_files = result.scanned_files;
                scan.candidates = result.games;
                scan.message = if scan.candidates.is_empty() {
                    "No Windows executables were found in the allowed folders.".into()
                } else {
                    "Wine game scan is ready to import.".into()
                };
            }
            Err(wine_runner::WineRunnerError::Cancelled) => {
                scan.phase = WineScanPhase::Cancelled;
                scan.message = "Wine import was cancelled.".into();
            }
            Err(error) => {
                scan.phase = WineScanPhase::Failed;
                scan.message = error.to_string();
            }
        }
    });
    wine_scan_job_view(&job_id, &job)
}

#[tauri::command]
fn get_wine_scan_status(
    job_id: String,
    state: State<'_, AppState>,
) -> Result<WineScanJobView, String> {
    if !valid_wine_opaque_id(&job_id) {
        return Err("This Wine import is no longer available. Start it again.".into());
    }
    let jobs = state
        .wine_scan_jobs
        .lock()
        .map_err(|_| "Wine import status is temporarily unavailable.".to_string())?;
    let job = jobs
        .get(&job_id)
        .ok_or_else(|| "This Wine import is no longer available. Start it again.".to_string())?;
    wine_scan_job_view(&job_id, job)
}

#[tauri::command]
fn get_wine_scan_page(
    job_id: String,
    cursor: Option<String>,
    limit: u32,
    state: State<'_, AppState>,
) -> Result<WineScanPageView, String> {
    if !valid_wine_opaque_id(&job_id) {
        return Err("This Wine import is no longer available. Start it again.".into());
    }
    let offset = wine_scan_cursor_offset(&job_id, cursor)?;
    let (profile_id, phase, candidates) = {
        let jobs = state
            .wine_scan_jobs
            .lock()
            .map_err(|_| "Wine import status is temporarily unavailable.".to_string())?;
        let job = jobs.get(&job_id).ok_or_else(|| {
            "This Wine import is no longer available. Start it again.".to_string()
        })?;
        let scan = job
            .state
            .lock()
            .map_err(|_| "Wine import status is temporarily unavailable.".to_string())?;
        (job.profile_id.clone(), scan.phase, scan.candidates.clone())
    };
    if phase == WineScanPhase::Scanning {
        return Ok(WineScanPageView {
            games: Vec::new(),
            next_cursor: None,
            complete: false,
        });
    }
    if phase != WineScanPhase::Ready {
        return Err("This Wine import did not complete. Retry the scan.".into());
    }
    let requested_limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let (page, next) = wine_runner::page_wine_inventory(&candidates, offset, requested_limit)
        .map_err(|_| {
            "This Wine import page is no longer available. Refresh the scan.".to_string()
        })?;
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let profile_enabled = catalog
        .wine_profile(&profile_id)
        .is_some_and(|profile| profile.enabled);
    Ok(WineScanPageView {
        games: page
            .into_iter()
            .map(|game| WineScanGameView {
                already_imported: catalog
                    .wine_inventory_entry(&profile_id, &game.game_ref)
                    .is_some(),
                game_ref: game.game_ref,
                title: game.title,
                directory_label: game.directory_label,
                launchable: profile_enabled,
            })
            .collect(),
        next_cursor: next.map(|next| wine_scan_cursor(&job_id, next)),
        complete: next.is_none(),
    })
}

#[tauri::command]
fn cancel_wine_scan(job_id: String, state: State<'_, AppState>) -> Result<WineScanJobView, String> {
    if !valid_wine_opaque_id(&job_id) {
        return Err("This Wine import is no longer available. Start it again.".into());
    }
    let jobs = state
        .wine_scan_jobs
        .lock()
        .map_err(|_| "Wine import is temporarily unavailable.".to_string())?;
    let job = jobs
        .get(&job_id)
        .ok_or_else(|| "This Wine import is no longer available. Start it again.".to_string())?;
    job.cancelled.store(true, Ordering::Release);
    if let Ok(mut scan) = job.state.lock() {
        scan.phase = WineScanPhase::Cancelled;
        scan.message = "Wine import was cancelled.".into();
    }
    wine_scan_job_view(&job_id, job)
}

fn wine_game_id(profile_id: &str, game_ref: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(profile_id.as_bytes());
    digest.update(game_ref.as_bytes());
    format!(
        "runner:{WINE_STAGING_RUNNER_ID}:{profile_id}:{:x}",
        digest.finalize()
    )
}

fn wine_catalog_game(profile_id: &str, candidate: &wine_runner::ScannedWineGame) -> Game {
    Game {
        id: wine_game_id(profile_id, &candidate.game_ref),
        title: candidate.title.clone(),
        executable_path: None,
        source: GameSource::Local,
        source_id: None,
        alternate_launch_targets: Vec::new(),
        launch_target: LaunchTarget::Runner {
            runner_id: WINE_STAGING_RUNNER_ID.into(),
            game_ref: candidate.game_ref.clone(),
            profile_id: profile_id.into(),
        },
        installation_path: None,
        working_directory: None,
        arguments: Vec::new(),
        description: Some("Windows game imported through your Wine-Staging profile.".into()),
        metadata: Some("Wine-Staging".into()),
        artwork_path: None,
        artwork_source_path: None,
        cover_path: None,
        cover_source_path: None,
        home_image_path: None,
        landscape_image_path: None,
        logo_path: None,
        hidden: false,
        hero_video_path: None,
        last_played_at: None,
        play_time_seconds: 0,
        extra: BTreeMap::new(),
    }
}

/// Produce a path-free runner card from an existing Direct game. The original
/// Direct record remains persisted as the reversible source of truth; this
/// card carries only its presentation and playback state plus the opaque Wine
/// runner target.
fn wine_catalog_game_from_direct(
    profile_id: &str,
    candidate: &wine_runner::ScannedWineGame,
    direct_game: &Game,
) -> Game {
    let mut runner_game = wine_catalog_game(profile_id, candidate);
    runner_game.title = direct_game.title.clone();
    runner_game.description = direct_game.description.clone();
    runner_game.metadata = direct_game.metadata.clone();
    runner_game.artwork_path = direct_game.artwork_path.clone();
    runner_game.artwork_source_path = direct_game.artwork_source_path.clone();
    runner_game.cover_path = direct_game.cover_path.clone();
    runner_game.cover_source_path = direct_game.cover_source_path.clone();
    runner_game.logo_path = direct_game.logo_path.clone();
    runner_game.hero_video_path = direct_game.hero_video_path.clone();
    runner_game.last_played_at = direct_game.last_played_at.clone();
    runner_game.play_time_seconds = direct_game.play_time_seconds;
    runner_game.extra = direct_game.extra.clone();
    runner_game
}

fn valid_catalog_game_lookup_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 8_192 && !value.chars().any(char::is_control)
}

fn is_local_direct_windows_game(game: &Game) -> bool {
    game.source == GameSource::Local
        && matches!(&game.launch_target, LaunchTarget::Direct)
        && game
            .executable_path
            .as_deref()
            .and_then(|path| path.extension())
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
}

/// Associate a local Windows executable already known to the catalog with a
/// profile. IPC carries only an existing catalog id and a profile id; the
/// host resolves, canonicalises, hashes and scopes the executable itself.
#[tauri::command]
async fn associate_direct_game_with_wine_profile(
    game_id: String,
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<WineAssociationView, String> {
    require_wine_runner_platform()?;
    if !valid_catalog_game_lookup_id(&game_id) || !valid_wine_opaque_id(&profile_id) {
        return Err("This Windows game or Wine profile is no longer available.".into());
    }
    let (direct_game, profile, executable) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?;
        let direct_game = catalog
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .filter(is_local_direct_windows_game)
            .ok_or_else(|| {
                "Choose a local Windows .exe that is already in your library.".to_string()
            })?;
        let profile = catalog
            .wine_profile(&profile_id)
            .cloned()
            .filter(|profile| profile.enabled)
            .ok_or_else(|| "This Wine profile is disabled or no longer available.".to_string())?;
        let executable = direct_game.executable_path.clone().ok_or_else(|| {
            "This local Windows game needs to be imported again before Wine can use it.".to_string()
        })?;
        (direct_game, profile, executable)
    };

    let candidate = tauri::async_runtime::spawn_blocking({
        let profile = profile.clone();
        move || wine_runner::validate_wine_game_for_profile(&profile, &executable, &AtomicBool::new(false))
    })
    .await
    .map_err(|_| "Wine could not validate this Windows game. Try again.".to_string())?
    .map_err(|error| match error {
        wine_runner::WineRunnerError::GameOutsideScope => {
            "This Windows game is outside the folders allowed for that Wine profile. Choose a profile that authorizes its games folder.".to_string()
        }
        wine_runner::WineRunnerError::GameMissing => {
            "This Windows game is no longer available. Import it again and retry.".to_string()
        }
        error => error.to_string(),
    })?;

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?
        .clone();
    if next.wine_profile(&profile_id) != Some(&profile) {
        return Err(
            "This Wine profile changed while the game was being validated. Try again.".into(),
        );
    }
    if next.games.iter().find(|game| game.id == game_id) != Some(&direct_game) {
        return Err("This local game changed while Wine was being prepared. Try again.".into());
    }
    let imported_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default();
    let inventory = WineGameInventoryEntry {
        profile_id: profile_id.clone(),
        game_ref: candidate.game_ref.clone(),
        title: candidate.title.clone(),
        executable_path: candidate.executable_path.clone(),
        fingerprint: candidate.fingerprint.clone(),
        imported_at: Some(imported_at),
        compatibility: WineGameCompatibility::automatic(),
        origin_direct_game_id: Some(game_id.clone()),
    };
    let runner_game = wine_catalog_game_from_direct(&profile_id, &candidate, &direct_game);
    let runner_game_id = runner_game.id.clone();
    next.associate_direct_game_with_wine_profile(&game_id, inventory, runner_game)
        .map_err(|_| {
            "This Windows game could not be associated with the Wine profile safely.".to_string()
        })?;
    if let Some(profile) = next
        .wine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
    {
        profile.last_imported_at = Some(imported_at);
    }
    persist_catalog(&next, &state.catalog_path).map_err(|_| {
        "Orivo could not save this Wine association. Your library was left unchanged.".to_string()
    })?;
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?;
    *catalog = next;
    Ok(WineAssociationView {
        game_id: runner_game_id,
    })
}

/// Every pending local Direct Windows `.exe` the auto-apply pass has not
/// converted to a Wine-Staging card yet.
///
/// Computed once and handed to `apply_wine_auto_apply_to_candidates` rather
/// than recomputed per page: pending status can only shrink as candidates are
/// applied, so a fixed snapshot pages cleanly by offset (like
/// `page_winlator_inventory`) instead of risking a candidate that never
/// validates crowding out the rest of the backlog forever.
fn wine_auto_apply_candidates(catalog: &Catalog) -> Vec<(String, PathBuf)> {
    if !cfg!(target_os = "macos") {
        // The built-in Wine-Staging runner is macOS-only.
        return Vec::new();
    }
    catalog
        .games
        .iter()
        .filter(|game| is_local_direct_windows_game(game))
        .filter(|game| {
            !catalog
                .wine_inventory
                .iter()
                .any(|entry| entry.origin_direct_game_id.as_deref() == Some(game.id.as_str()))
        })
        .filter_map(|game| {
            game.executable_path
                .clone()
                .map(|executable| (game.id.clone(), executable))
        })
        .collect()
}

/// Best-effort conversion of every local Direct Windows `.exe` in the catalog
/// into a card backed by the Orivo-managed default Wine profile, so Windows
/// games launch through Wine-Staging without the user creating a profile or
/// associating a game by hand.
///
/// Every host invariant of the manual association path is preserved: each
/// executable is canonicalised, scope-checked against a grant derived only
/// from the folder Orivo already holds for that game, content-fingerprinted,
/// and reduced to opaque ids before it becomes a runner card. The original
/// Direct record is retained so the association is fully reversible — deleting
/// the managed profile restores it. Orivo never bundles Wine, so when no
/// Wine-Staging installation is detected the games stay Direct and nothing is
/// changed.
///
/// Returns `true` when the catalog was modified. The caller owns locking and
/// persistence.
fn auto_apply_wine_to_direct_games(catalog: &mut Catalog, wine_prefix_root: &Path) -> bool {
    let candidates = wine_auto_apply_candidates(catalog);
    apply_wine_auto_apply_to_candidates(
        catalog,
        wine_prefix_root,
        &candidates,
        &AtomicBool::new(false),
    )
}

/// The bounded, cancellable half of the pass above: apply Wine-Staging to
/// exactly the given candidates, never more. A single call from an import or
/// a fresh install hands it every pending candidate (there is rarely more
/// than one); the background startup pass hands it one page at a time so a
/// large backlog cannot hold the catalog mutation lease — or the Wine
/// detection probe — for longer than one page takes.
///
/// Returns `true` when the catalog was modified. The caller owns locking and
/// persistence.
fn apply_wine_auto_apply_to_candidates(
    catalog: &mut Catalog,
    wine_prefix_root: &Path,
    candidates: &[(String, PathBuf)],
    cancelled: &AtomicBool,
) -> bool {
    if candidates.is_empty() {
        return false;
    }

    let apple_silicon = macos_is_apple_silicon();

    // Reuse the persisted managed default profile, or provision a new one. A
    // new profile needs a real, probed Wine-Staging engine and its own
    // host-owned prefix; without a detected engine the games stay Direct.
    let mut profile = match catalog.wine_profile(AUTO_WINE_PROFILE_ID).cloned() {
        Some(profile) if profile.enabled => profile,
        // Respect an explicit user disable of the managed default profile.
        Some(_) => return false,
        None => {
            let wine_binary = match wine_runner::detect_wine_staging(cancelled) {
                Ok(Some(binary)) => match wine_runner::probe_wine_staging(&binary, cancelled) {
                    Ok(validated) => validated,
                    Err(_) => return false,
                },
                Ok(None) | Err(_) => return false,
            };
            let prefix = match wine_runner::ensure_managed_profile_prefix(
                wine_prefix_root,
                AUTO_WINE_PROFILE_ID,
            ) {
                Ok(prefix) => prefix,
                Err(_) => return false,
            };
            WineProfile {
                id: AUTO_WINE_PROFILE_ID.to_string(),
                display_name: AUTO_WINE_PROFILE_NAME.to_string(),
                wine_binary,
                prefix,
                game_directories: Vec::new(),
                graphics: WineGraphicsOptions {
                    // On Apple Silicon, DXVK-macOS is the default so the user
                    // never enables Metal translation by hand. New game cards
                    // are Auto+Isolated and still install the pinned, verified
                    // DXVK runtime lazily on first launch; this profile-wide
                    // value drives the settings display and any legacy
                    // shared-prefix game (of which the managed default has
                    // none).
                    backend: if apple_silicon {
                        WineGraphicsBackend::DxvkMacos
                    } else {
                        WineGraphicsBackend::WineD3d
                    },
                    virtual_desktop: None,
                    metal_hud: false,
                },
                dxmt_engine_supported: None,
                macos_retina_mode_enabled: None,
                enabled: true,
                last_imported_at: None,
            }
        }
    };

    let imported_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default();

    let mut changed = false;
    for (direct_game_id, executable) in candidates.iter().cloned() {
        // A page-driven pass can be told to stop between candidates, without
        // waiting for the whole page — the same grain `scan_wine_games` already
        // checks at, and the same reason: a cancellation should be seen in one
        // file's worth of work, not one page's.
        if cancelled.load(Ordering::Acquire) {
            break;
        }
        // Canonicalise the stored path and derive a grant no broader than the
        // executable's own directory — the folder the user already pointed
        // Orivo at when importing this game. This never widens scope to a
        // parent tree and never runs a new disk scan.
        let Ok(canonical) = fs::canonicalize(&executable) else {
            continue;
        };
        let Some(parent) = canonical.parent().map(Path::to_path_buf) else {
            continue;
        };

        // Validate the game against a trial profile carrying the derived grant.
        // This hashes and scope-checks the executable exactly as the manual
        // association command does.
        let mut trial = profile.clone();
        if !trial.game_directories.contains(&parent) {
            trial.game_directories.push(parent);
        }
        if trial.validate().is_err() {
            continue;
        }
        let candidate =
            match wine_runner::validate_wine_game_for_profile(&trial, &canonical, cancelled) {
                Ok(candidate) => candidate,
                Err(_) => continue,
            };
        let Some(direct_game) = catalog
            .games
            .iter()
            .find(|game| game.id == direct_game_id)
            .cloned()
            .filter(is_local_direct_windows_game)
        else {
            continue;
        };

        let inventory = WineGameInventoryEntry {
            profile_id: AUTO_WINE_PROFILE_ID.to_string(),
            game_ref: candidate.game_ref.clone(),
            title: candidate.title.clone(),
            executable_path: candidate.executable_path.clone(),
            fingerprint: candidate.fingerprint.clone(),
            imported_at: Some(imported_at),
            compatibility: WineGameCompatibility::automatic(),
            origin_direct_game_id: Some(direct_game_id.clone()),
        };
        let runner_game =
            wine_catalog_game_from_direct(AUTO_WINE_PROFILE_ID, &candidate, &direct_game);

        // Apply the association on a candidate clone so a rejected game leaves
        // the catalog (and the accumulated grant) untouched. The managed
        // profile carrying the derived grant must be present before the
        // association's catalog-level scope check runs.
        let mut next = catalog.clone();
        if next
            .wine_profiles
            .iter_mut()
            .find(|existing| existing.id == AUTO_WINE_PROFILE_ID)
            .map(|existing| *existing = trial.clone())
            .is_none()
        {
            next.wine_profiles.push(trial.clone());
        }
        if next
            .associate_direct_game_with_wine_profile(&direct_game_id, inventory, runner_game)
            .is_err()
        {
            continue;
        }
        if let Some(persisted) = next
            .wine_profiles
            .iter_mut()
            .find(|persisted| persisted.id == AUTO_WINE_PROFILE_ID)
        {
            persisted.last_imported_at = Some(imported_at);
        }
        if next.validate().is_err() {
            continue;
        }
        *catalog = next;
        profile = trial;
        changed = true;
    }

    changed
}

/// Run the whole backlog computed by `wine_auto_apply_candidates`, one bounded
/// page at a time.
///
/// Each page is applied by `apply_wine_auto_apply_page_locked`, which takes
/// the catalog mutation lease only for that page, so a large backlog of
/// unmigrated Direct games cannot make an import, a manual association or a
/// launch wait behind the whole pass — only behind whichever page happens to
/// be running. The candidate list itself is a fixed snapshot taken once up
/// front: pending status only shrinks as pages apply, so paging through a
/// fixed offset always makes progress, even past a candidate that never
/// validates.
fn run_wine_auto_apply(state: &AppState) {
    if state.wine_auto_apply.in_flight.swap(true, Ordering::AcqRel) {
        return;
    }
    // Unlike `winlator_adoption.cancelled`, which is cleared before every one
    // of a Winlator scan's several runs, nothing here resets it: this pass
    // runs at most once per launch (guarded by `started`), so a cancellation
    // set before it starts must still be honoured rather than papered over.

    let candidates = match state.catalog.read() {
        Ok(catalog) => wine_auto_apply_candidates(&catalog),
        Err(_) => Vec::new(),
    };

    let mut offset = 0;
    while offset < candidates.len() {
        if state.wine_auto_apply.cancelled.load(Ordering::Acquire) {
            break;
        }
        let page_end = (offset + WINE_AUTO_APPLY_PAGE_SIZE).min(candidates.len());
        apply_wine_auto_apply_page_locked(state, &candidates[offset..page_end]);
        offset = page_end;
    }

    state
        .wine_auto_apply
        .in_flight
        .store(false, Ordering::Release);
}

/// Take the mutation lease for exactly one page: clone, apply, persist, swap,
/// then let go.
fn apply_wine_auto_apply_page_locked(state: &AppState, page: &[(String, PathBuf)]) {
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return;
    };
    let mut next = match state.catalog.read() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return,
    };
    if !apply_wine_auto_apply_to_candidates(
        &mut next,
        &state.wine_prefix_root,
        page,
        &state.wine_auto_apply.cancelled,
    ) {
        return;
    }
    if persist_catalog(&next, &state.catalog_path).is_err() {
        return;
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
}

/// Start the deferred Wine pass, once, after the shell is on screen.
///
/// Its predecessor ran inside `AppState::load`: a disk probe for Wine-Staging
/// when no managed profile exists yet, or a canonicalise-and-hash per pending
/// `.exe` once one does, on every single startup — whether or not the user
/// was about to look at a Windows game at all. M1 moved Winlator's own
/// adoption pass off the same path for the same reason: nothing before the
/// first paint should wait on the filesystem.
fn spawn_wine_auto_apply(app: AppHandle) {
    if !cfg!(target_os = "macos") {
        // The built-in Wine-Staging runner is macOS-only: nothing to defer
        // anywhere else, and startup pays nothing for this call on those
        // platforms.
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if state.wine_auto_apply.started.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        run_wine_auto_apply(&app.state::<AppState>());
    });
}

fn winlator_game_id(profile_id: &str, game_ref: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(profile_id.as_bytes());
    digest.update(game_ref.as_bytes());
    format!(
        "runner:{WINLATOR_RUNNER_ID}:{profile_id}:{:x}",
        digest.finalize()
    )
}

fn winlator_catalog_game(
    profile_id: &str,
    candidate: &winlator_runner::ScannedWinlatorShortcut,
) -> Game {
    Game {
        id: winlator_game_id(profile_id, &candidate.game_ref),
        title: candidate.title.clone(),
        executable_path: None,
        source: GameSource::Local,
        source_id: None,
        alternate_launch_targets: Vec::new(),
        launch_target: LaunchTarget::Runner {
            runner_id: WINLATOR_RUNNER_ID.into(),
            game_ref: candidate.game_ref.clone(),
            profile_id: profile_id.into(),
        },
        installation_path: None,
        working_directory: None,
        arguments: Vec::new(),
        description: Some("Windows game started through Winlator on this device.".into()),
        metadata: Some("Winlator".into()),
        artwork_path: None,
        artwork_source_path: None,
        cover_path: None,
        cover_source_path: None,
        home_image_path: None,
        landscape_image_path: None,
        logo_path: None,
        hidden: false,
        hero_video_path: None,
        last_played_at: None,
        play_time_seconds: 0,
        extra: BTreeMap::new(),
    }
}

/// The background Winlator pass.
///
/// It is state rather than a bare spawn because three things have to be true at
/// once: it runs once per launch, it never runs twice at the same time, and a
/// pass already walking a folder can be stopped — by a user reviewing that
/// folder, and by the scanner's own bounds.
#[derive(Debug, Default)]
struct WinlatorAdoption {
    started: AtomicBool,
    in_flight: AtomicBool,
    cancelled: AtomicBool,
}

/// The background Wine auto-apply pass. Same shape as `WinlatorAdoption`, and
/// for the same reason: it must run once per launch, never twice at once, and
/// be stoppable between pages rather than only between launches.
#[derive(Debug, Default)]
struct WineAutoApply {
    started: AtomicBool,
    in_flight: AtomicBool,
    cancelled: AtomicBool,
}

/// What the background pass saw. It changes nothing: a shortcut becomes a card
/// only where a user said so, so all this carries is what is waiting for them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct WinlatorShortcutReport {
    /// Shortcuts in the folder that are not in the library.
    pending: usize,
    /// Imported shortcuts whose bytes no longer match what was imported. Their
    /// stored fingerprint is deliberately left alone: the launch guard refuses
    /// them until the user has looked at the change.
    changed: usize,
}

/// A scan the user has not acted on yet.
///
/// The WebView only ever sees opaque references and titles out of this; the
/// paths, the fingerprints and the container ids stay here, and the import
/// re-derives them from the folder rather than from anything it was sent.
#[derive(Debug)]
struct WinlatorImportPreview {
    /// Which scan this is. Two reviews can overlap — the second one starts while
    /// the first is still hashing a folder — and the answer the user gives
    /// belongs to the list they were shown. Without it, the newer snapshot's
    /// contents, and so its `Name=`, would be imported against the older list.
    token: u64,
    profile_id: String,
    shortcuts: Vec<winlator_runner::ScannedWinlatorShortcut>,
}

/// How a pass reaches the folder Winlator exports into.
///
/// The directory is what Winlator itself opens and what every scope check
/// compares against; the tree is how Orivo reads it when the pathname is
/// unreachable, which on API 30+ it always is. Holding both is what lets one
/// code path serve a device and a desktop test.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WinlatorExportFolder {
    directory: PathBuf,
    tree_uri: Option<String>,
}

impl WinlatorExportFolder {
    /// The directory to store as the profile's grant.
    ///
    /// A folder read by pathname is stored canonical, because every later scope
    /// check compares it against a canonicalised shortcut path: storing the
    /// pathname as given would make one symlink in the middle of it look like a
    /// shortcut outside the grant. A folder behind a storage access grant is
    /// already canonical — it was derived from the identifier the provider gave —
    /// and a path Orivo cannot read cannot be canonicalised anyway.
    fn granted_directory(&self) -> Option<PathBuf> {
        match self.tree_uri {
            Some(_) => Some(self.directory.clone()),
            None => fs::canonicalize(&self.directory).ok(),
        }
    }
}

/// Start the background pass, once, after the shell is on screen.
///
/// Its predecessor ran inside `AppState::load`, with a comment claiming the
/// first paint never waited on it. That was only true while the export folder
/// was unreadable; with a storage access grant it would have been false, and a
/// library would have waited on a `ContentResolver` walk to paint.
fn spawn_winlator_adoption(app: AppHandle) {
    // Winlator is an Android application: there is nothing to look at anywhere
    // else, and startup pays nothing for this on a desktop.
    if !cfg!(target_os = "android") {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if state.winlator_adoption.started.swap(true, Ordering::AcqRel) {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match run_winlator_shortcut_report(&state) {
            // The library was painted before this pass existed, so the only way
            // the user learns that Winlator exported something is to say it. A
            // pass with nothing to report stays silent.
            Ok(report) if report.pending > 0 || report.changed > 0 => {
                let _ = app.emit_to(
                    MAIN_WINDOW_LABEL,
                    WINLATOR_SHORTCUTS_WAITING_EVENT,
                    WinlatorShortcutsWaitingEvent {
                        pending: report.pending,
                        changed: report.changed,
                    },
                );
            }
            Ok(_) => {}
            Err(error) => eprintln!("orivo: winlator shortcut pass did not run: {error}"),
        }
    });
}

/// Run one background pass under the one-at-a-time guard.
fn run_winlator_shortcut_report(state: &AppState) -> Result<WinlatorShortcutReport, String> {
    if state
        .winlator_adoption
        .in_flight
        .swap(true, Ordering::AcqRel)
    {
        return Err("a Winlator pass is already running".into());
    }
    state
        .winlator_adoption
        .cancelled
        .store(false, Ordering::Release);
    let report = winlator_shortcut_report(state);
    state
        .winlator_adoption
        .in_flight
        .store(false, Ordering::Release);
    report
}

/// Stop the pass that is walking a folder right now, and wait for it to notice.
///
/// Reviewing a folder is the one action that has to overtake a running pass:
/// both read the same grant, and the user's is the one with somebody waiting on
/// it.
fn cancel_winlator_adoption(state: &AppState) {
    /// A scan checks its cancellation flag between entries and before every
    /// read, so noticing takes one document. This bound exists so a wedged pass
    /// cannot hold the review flow instead.
    const CANCEL_GRACE: Duration = Duration::from_secs(2);

    state
        .winlator_adoption
        .cancelled
        .store(true, Ordering::Release);
    let deadline = Instant::now() + CANCEL_GRACE;
    while state.winlator_adoption.in_flight.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Look at the connected folder and answer what is waiting, writing nothing.
///
/// Nothing here takes the catalog's write lock, and nothing here creates a card.
/// Both are deliberate: a pass that ran at every launch and imported whatever it
/// found would make any `.desktop` file that reached the folder into a card, and
/// a card is one tap from running the `Exec=` line inside it.
fn winlator_shortcut_report(state: &AppState) -> Result<WinlatorShortcutReport, String> {
    let Some((profile, inventory)) = winlator_managed_profile(state)? else {
        return Ok(WinlatorShortcutReport::default());
    };
    let source = winlator_runner::shortcut_source_for_profile(&profile)
        .map_err(|error| error.to_string())?;
    let scan = winlator_runner::scan_winlator_shortcuts(
        &profile,
        source.as_ref(),
        &state.winlator_adoption.cancelled,
        winlator_runner::ScanLimits::default(),
        |_| {},
    )
    .map_err(|error| error.to_string())?;

    Ok(winlator_report_for(&scan.shortcuts, &inventory))
}

/// What a folder holds that the library does not, and what it holds that has
/// changed underneath it.
///
/// A changed shortcut is counted and nothing else: refreshing its stored
/// fingerprint here would silently re-arm a file whose `Exec=` line may now
/// point somewhere else, which is exactly what the launch guard exists to
/// refuse. The user is told, and the guard keeps refusing until they act.
fn winlator_report_for(
    scan: &[winlator_runner::ScannedWinlatorShortcut],
    inventory: &[WinlatorShortcutInventoryEntry],
) -> WinlatorShortcutReport {
    let mut report = WinlatorShortcutReport::default();
    for shortcut in scan {
        match inventory
            .iter()
            .find(|entry| entry.game_ref == shortcut.game_ref)
        {
            None => report.pending += 1,
            Some(entry) if entry.fingerprint != shortcut.fingerprint => report.changed += 1,
            Some(_) => {}
        }
    }
    report
}

/// The managed profile and its inventory, cloned out from under a read lock that
/// is released immediately: everything after this reads a folder, and reading a
/// folder is not something to do while the catalog is locked.
#[allow(clippy::type_complexity)]
fn winlator_managed_profile(
    state: &AppState,
) -> Result<Option<(WinlatorProfile, Vec<WinlatorShortcutInventoryEntry>)>, String> {
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "the game catalog is temporarily unavailable".to_string())?;
    let Some(profile) = catalog
        .winlator_profile(AUTO_WINLATOR_PROFILE_ID)
        .filter(|profile| profile.enabled)
        .cloned()
    else {
        return Ok(None);
    };
    let inventory = catalog
        .winlator_inventory
        .iter()
        .filter(|entry| entry.profile_id == AUTO_WINLATOR_PROFILE_ID)
        .cloned()
        .collect();
    Ok(Some((profile, inventory)))
}

/// Scan the connected folder and remember what was found, so the user can be
/// shown it and asked.
///
/// The scan runs with no catalog lock held. It reads a folder over a
/// `ContentResolver`, hashes every file it finds, and is bounded but not fast;
/// holding the lock across it would make every other catalog write — an import,
/// a launch's play-time update, an artwork refresh — wait on shared storage.
fn preview_winlator_shortcuts(
    state: &AppState,
    folder: Option<&WinlatorExportFolder>,
) -> Result<WinlatorExportFolderView, String> {
    if let Some(folder) = folder {
        point_managed_winlator_profile(state, folder)?;
        release_stale_document_grants(state);
    }
    let Some((profile, inventory)) = winlator_managed_profile(state)? else {
        return Err(winlator_runner::WinlatorRunnerError::ExportFolderNotConnected.to_string());
    };
    let source = winlator_runner::shortcut_source_for_profile(&profile)
        .map_err(|error| error.to_string())?;
    // A scan the user is waiting on carries its own cancellation, never the
    // background pass's: the flag that stops that pass is *set* on the way in
    // here, and sharing it would cancel this scan before it read a document.
    let cancelled = AtomicBool::new(false);
    let scan = winlator_runner::scan_winlator_shortcuts(
        &profile,
        source.as_ref(),
        &cancelled,
        winlator_runner::ScanLimits::default(),
        |_| {},
    )
    .map_err(|error| error.to_string())?;

    // Titles already spoken for, read under a read lock of its own and never
    // across the folder walk above. A shortcut named after one of these is the
    // planted file this confirmation exists to make visible.
    let taken_titles = source_review::taken_titles(
        state
            .catalog
            .read()
            .map(|catalog| {
                catalog
                    .games
                    .iter()
                    .map(|game| game.title.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
            .iter()
            .map(String::as_str),
    );
    let connected_root = profile
        .shortcut_directories
        .first()
        .cloned()
        .unwrap_or_default();
    let found = scan
        .shortcuts
        .iter()
        .map(|shortcut| {
            let origin = winlator_runner::shortcut_origin(&connected_root, &shortcut.shortcut_path);
            WinlatorShortcutView {
                game_ref: shortcut.game_ref.clone(),
                title: shortcut.title.clone(),
                file_name: origin.file_name,
                folder_path: origin.folder_path,
                duplicate_title: source_review::title_collision(
                    &shortcut.title,
                    &taken_titles,
                    scan.shortcuts.iter().map(|other| other.title.as_str()),
                ),
                already_imported: inventory.iter().any(|entry| {
                    entry.game_ref == shortcut.game_ref && entry.fingerprint == shortcut.fingerprint
                }),
            }
        })
        .collect::<Vec<_>>();
    let label = profile
        .shortcut_directories
        .first()
        .and_then(|directory| directory.file_name())
        .and_then(|name| name.to_str())
        .map(str::to_string);

    let token = state.winlator_preview_token.fetch_add(1, Ordering::Relaxed) + 1;
    *state
        .winlator_preview
        .lock()
        .map_err(|_| "Winlator import is temporarily unavailable.".to_string())? =
        Some(WinlatorImportPreview {
            token,
            profile_id: profile.id.clone(),
            shortcuts: scan.shortcuts,
        });

    let waiting = found.iter().filter(|found| !found.already_imported).count();
    let folder_name = label.clone().unwrap_or_else(|| "that folder".into());
    Ok(WinlatorExportFolderView {
        connected: true,
        token,
        folder_label: label,
        message: match (found.len(), waiting) {
            (0, _) => format!(
                "Connected {folder_name}. Winlator has not exported a shortcut there yet — export one to the frontend, then try again."
            ),
            (_, 0) => {
                format!("Connected {folder_name}. Every shortcut in it is already in your library.")
            }
            (_, 1) => {
                format!("Connected {folder_name}. One Winlator shortcut is waiting to be added.")
            }
            (_, waiting) => {
                format!(
                    "Connected {folder_name}. {waiting} Winlator shortcuts are waiting to be added."
                )
            }
        },
        found,
    })
}

/// Turn the shortcuts the user picked into library cards.
///
/// The preview is a preview, never an authorization: every reference is looked
/// up in the host's own snapshot, re-resolved against the profile's grant and
/// re-read from the folder before it becomes a card, so a reference the WebView
/// invented resolves to nothing.
fn import_winlator_shortcuts_now(
    state: &AppState,
    token: u64,
    game_refs: &[String],
) -> Result<WinlatorImportResponse, String> {
    if game_refs.is_empty() || game_refs.len() > MAX_WINE_IMPORT_SELECTION {
        return Err("Choose the Winlator shortcuts to add, then try again.".into());
    }
    let requested = game_refs.iter().cloned().collect::<BTreeSet<_>>();
    let (profile_id, candidates) = {
        let preview = state
            .winlator_preview
            .lock()
            .map_err(|_| "Winlator import is temporarily unavailable.".to_string())?;
        let preview = preview
            .as_ref()
            // The answer belongs to the list it was given for. A second review
            // replaces the snapshot, and an answer to the first one would import
            // the newer folder's contents — its `Name=` included — under the names
            // the user actually read.
            .filter(|preview| preview.token == token)
            .ok_or_else(|| {
                "This Winlator list is no longer available. Connect the folder again.".to_string()
            })?;
        (
            preview.profile_id.clone(),
            preview
                .shortcuts
                .iter()
                .filter(|shortcut| requested.contains(&shortcut.game_ref))
                .cloned()
                .collect::<Vec<_>>(),
        )
    };
    let mut skipped_refs = requested
        .iter()
        .filter(|game_ref| {
            !candidates
                .iter()
                .any(|candidate| &&candidate.game_ref == game_ref)
        })
        .cloned()
        .collect::<Vec<_>>();

    let profile = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "Winlator profiles are temporarily unavailable.".to_string())?;
        catalog
            .winlator_profile(&profile_id)
            .filter(|profile| profile.enabled)
            .cloned()
            .ok_or_else(|| "This Winlator folder is no longer connected.".to_string())?
    };
    let source = winlator_runner::shortcut_source_for_profile(&profile)
        .map_err(|error| error.to_string())?;

    // Re-read and re-hash before the lock is taken, not under it: a preview is
    // only a preview, and the folder is the slow part.
    let cancelled = AtomicBool::new(false);
    let mut validated = Vec::new();
    for candidate in &candidates {
        match winlator_runner::revalidate_winlator_import_candidate(
            &profile,
            source.as_ref(),
            candidate,
            &cancelled,
        ) {
            Ok(current) => validated.push(current),
            Err(_) => skipped_refs.push(candidate.game_ref.clone()),
        }
    }

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "the game catalog is temporarily unavailable".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "the game catalog is temporarily unavailable".to_string())?
        .clone();
    let imported_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default();
    let (imported_ids, rejected) =
        apply_winlator_import(&mut next, &profile.id, &validated, imported_at)?;
    skipped_refs.extend(rejected);

    if imported_ids.is_empty() {
        return Ok(WinlatorImportResponse {
            message: "None of those Winlator shortcuts could be added. They may have changed since Orivo listed them — review the folder again."
                .into(),
            imported_ids,
            skipped_refs,
        });
    }
    if let Some(persisted) = next
        .winlator_profiles
        .iter_mut()
        .find(|persisted| persisted.id == profile.id)
    {
        persisted.last_imported_at = Some(imported_at);
    }
    persist_catalog(&next, &state.catalog_path)
        .map_err(|_| "Orivo could not save these Winlator games.".to_string())?;
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "the game catalog is temporarily unavailable".to_string())?;
    *catalog = next;

    let message = match imported_ids.len() {
        1 => "One Winlator game was added to your library.".to_string(),
        added => format!("{added} Winlator games were added to your library."),
    };
    // A shortcut the user chose and did not get is worth a sentence: the usual
    // reason is that its file changed between the list and the confirmation,
    // and staying quiet about it would make the library disagree with what was
    // just confirmed.
    let message = match skipped_refs.len() {
        0 => message,
        1 => format!("{message} One changed since Orivo listed it and was left out."),
        skipped => {
            format!("{message} {skipped} changed since Orivo listed them and were left out.")
        }
    };
    Ok(WinlatorImportResponse {
        imported_ids,
        skipped_refs,
        message,
    })
}

/// Write the chosen shortcuts into a catalog, in bounded pages.
///
/// One page at a time, like the runner contract's `discover-page`: every upsert
/// validates before it mutates, so one rejected candidate is skipped rather than
/// rolled back, and the whole catalog is validated once a page rather than once
/// a candidate — a clone per candidate is what made this quadratic.
fn apply_winlator_import(
    catalog: &mut Catalog,
    profile_id: &str,
    validated: &[winlator_runner::ScannedWinlatorShortcut],
    imported_at: u64,
) -> Result<(Vec<String>, Vec<String>), String> {
    let mut imported_ids = Vec::new();
    let mut rejected = Vec::new();
    let mut offset = 0;
    while let Ok((page, next_offset)) =
        winlator_runner::page_winlator_inventory(validated, offset, WINLATOR_ADOPTION_PAGE_SIZE)
    {
        let mut applied = catalog.clone();
        for current in &page {
            let entry = WinlatorShortcutInventoryEntry {
                profile_id: profile_id.to_string(),
                game_ref: current.game_ref.clone(),
                title: current.title.clone(),
                shortcut_path: current.shortcut_path.clone(),
                fingerprint: current.fingerprint.clone(),
                container_id: current.container_id,
                imported_at: Some(imported_at),
            };
            let game = winlator_catalog_game(profile_id, current);
            let game_id = game.id.clone();
            if applied.upsert_winlator_inventory(entry).is_err()
                || applied.upsert_runner(game).is_err()
            {
                rejected.push(current.game_ref.clone());
                continue;
            }
            imported_ids.push(game_id);
        }
        if applied.validate().is_err() {
            return Err("Orivo could not add these Winlator games safely.".into());
        }
        *catalog = applied;
        match next_offset {
            Some(next_offset) => offset = next_offset,
            None => break,
        }
    }
    Ok((imported_ids, rejected))
}

/// Every tree URI a profile still points at.
///
/// Split out of the sweep below so a test can exercise the rule rather than a
/// copy of it: the sweep itself has to ask the platform which grants exist, and
/// no host can answer that.
pub(crate) fn document_grants_in_use(catalog: &Catalog) -> Vec<String> {
    catalog
        .winlator_profiles
        .iter()
        .flat_map(|profile| profile.shortcut_trees.iter().cloned())
        .chain(
            catalog
                .console_profiles
                .iter()
                .flat_map(|profile| profile.rom_trees.iter().cloned()),
        )
        .collect()
}

/// Give back every persisted grant no profile points at any more.
///
/// A persistable permission has no expiry: the folder a user connected in March
/// stays readable forever unless it is handed back. Nothing else does this, so
/// replacing a folder — or disabling the profile that referenced it — would
/// otherwise leave Orivo holding read access it has no use for.
///
/// Both kinds of profile that hold a grant are read, not only Winlator's: a
/// sweep that knew about one of them would hand back the other's folder and
/// silently break every card behind it.
fn release_stale_document_grants(state: &AppState) {
    let in_use = match state.catalog.read() {
        Ok(catalog) => document_grants_in_use(&catalog),
        Err(_) => return,
    };
    let Ok(persisted) = winlator_saf::persisted_read_tree_uris() else {
        return;
    };
    for stale in winlator_saf::stale_persisted_trees(&persisted, &in_use) {
        if let Err(error) = winlator_saf::release_persisted_tree(stale) {
            eprintln!("orivo: a Winlator folder grant could not be released: {error}");
        }
    }
}

#[tauri::command]
async fn connect_winlator_export_folder(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<WinlatorExportFolderView, String> {
    use tauri_plugin_orivo_saf::OrivoSafExt;

    require_winlator_runner_platform()?;
    // A folder already connected is reviewed without a chooser: the same menu
    // entry is what the user reaches for after being told that Winlator exported
    // something new, and re-picking the same folder to see it would be a chore.
    let connected = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "Winlator profiles are temporarily unavailable.".to_string())?;
        catalog
            .winlator_profile(AUTO_WINLATOR_PROFILE_ID)
            .is_some_and(|profile| profile.enabled && !profile.shortcut_trees.is_empty())
    };
    if connected {
        let review = winlator_blocking(&app, |state| preview_winlator_shortcuts(state, None)).await;
        match review {
            Ok(view) => return Ok(view),
            // The grant was revoked, or the folder stopped being one Orivo may
            // read. Asking for it again is the answer, so fall through.
            Err(error) => eprintln!("orivo: winlator folder review needs a new grant: {error}"),
        }
    }

    let picked = app
        .orivo_saf()
        .pick_document_tree()
        .await
        .map_err(|error| {
            // The detail names a Java exception; the player gets a sentence.
            eprintln!("orivo: winlator export folder picker: {error}");
            "Orivo could not open the folder chooser. Try again.".to_string()
        })?;
    let Some(tree_uri) = picked else {
        return Ok(WinlatorExportFolderView {
            connected: false,
            token: 0,
            folder_label: None,
            found: Vec::new(),
            message: "No folder was connected.".into(),
        });
    };

    winlator_blocking(&app, move |state| {
        // The chooser returns whichever provider the user browsed to, and
        // whichever folder. Winlator opens a *file path*, and a folder every app
        // can drop a file into is not an export folder, so both are refused here
        // — before anything is persisted.
        let grant = winlator_runner::grant_for_picked_folder(&tree_uri)
            .map_err(|error| error.to_string())?;
        let folder = WinlatorExportFolder {
            directory: grant.directory().to_path_buf(),
            tree_uri: Some(grant.tree_uri().to_string()),
        };
        // A background pass walking the previous folder would race this one over
        // the same managed profile.
        cancel_winlator_adoption(state);
        preview_winlator_shortcuts(state, Some(&folder))
    })
    .await
}

#[tauri::command]
async fn import_winlator_shortcuts(
    app: AppHandle,
    token: u64,
    game_refs: Vec<String>,
) -> Result<WinlatorImportResponse, String> {
    require_winlator_runner_platform()?;
    winlator_blocking(&app, move |state| {
        import_winlator_shortcuts_now(state, token, &game_refs)
    })
    .await
}

/// Run one piece of Winlator work off the command executor.
///
/// Everything in this flow reads shared storage over a `ContentResolver` and
/// hashes what it finds. None of it belongs on an async runtime thread, and a
/// command that blocked one would stall every other command behind it.
async fn winlator_blocking<T, F>(app: &AppHandle, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, String> + Send + 'static,
{
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<AppState>()))
        .await
        .map_err(|_| "Winlator did not finish. Try again.".to_string())?
}

/// Point the managed Winlator profile at a folder, creating it the first time.
fn point_managed_winlator_profile(
    state: &AppState,
    folder: &WinlatorExportFolder,
) -> Result<(), String> {
    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Winlator profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Winlator profiles are temporarily unavailable.".to_string())?
        .clone();
    point_managed_winlator_profile_at(&mut next, folder)?;
    persist_catalog(&next, &state.catalog_path).map_err(|_| {
        "Orivo could not save that folder. Your library was left unchanged.".to_string()
    })?;
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "Winlator profiles are temporarily unavailable.".to_string())?;
    *catalog = next;
    Ok(())
}

/// Move the managed profile to a folder without losing what still belongs to it.
///
/// The profile keeps its identity across a change of folder, so its cards keep
/// theirs. What cannot survive is an inventory entry outside the new grant: it
/// could never be launched again, and the catalog's own scope check would refuse
/// the whole write. Those entries, and the cards that stand on them, go.
fn point_managed_winlator_profile_at(
    catalog: &mut Catalog,
    folder: &WinlatorExportFolder,
) -> Result<(), String> {
    let mut profile = catalog
        .winlator_profile(AUTO_WINLATOR_PROFILE_ID)
        .cloned()
        .unwrap_or_else(|| WinlatorProfile {
            id: AUTO_WINLATOR_PROFILE_ID.to_string(),
            display_name: AUTO_WINLATOR_PROFILE_NAME.to_string(),
            distribution: WinlatorDistribution::Cmod,
            container_id: None,
            shortcut_directories: Vec::new(),
            shortcut_trees: Vec::new(),
            enabled: true,
            last_imported_at: None,
        });
    let directory = folder
        .granted_directory()
        .ok_or_else(|| "Orivo could not read that folder.".to_string())?;
    profile.shortcut_directories = vec![directory.clone()];
    profile.shortcut_trees = folder.tree_uri.iter().cloned().collect();
    // Choosing the folder by hand is explicit enough to undo an earlier disable:
    // the alternative is a connect that appears to do nothing.
    profile.enabled = true;

    catalog.winlator_inventory.retain(|entry| {
        entry.profile_id != AUTO_WINLATOR_PROFILE_ID || entry.shortcut_path.starts_with(&directory)
    });
    let live = catalog
        .winlator_inventory
        .iter()
        .filter(|entry| entry.profile_id == AUTO_WINLATOR_PROFILE_ID)
        .map(|entry| entry.game_ref.clone())
        .collect::<BTreeSet<_>>();
    catalog.games.retain(|game| match &game.launch_target {
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } if runner_id == WINLATOR_RUNNER_ID && profile_id == AUTO_WINLATOR_PROFILE_ID => {
            live.contains(game_ref)
        }
        _ => true,
    });
    catalog
        .upsert_winlator_profile(profile)
        .map_err(|_| "Orivo could not use that folder for Winlator.".to_string())?;
    catalog
        .validate()
        .map_err(|_| "Orivo could not use that folder for Winlator.".to_string())?;
    Ok(())
}

const MAX_DXVK_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;

/// The explicit profile action is allowed to change its legacy graphics
/// setting. The automatic path is deliberately narrower: it prepares only
/// the requested new game's private compatibility seed and must never alter
/// an existing shared-prefix game or override a user's Wine 3D choice.
#[derive(Debug)]
enum DxvkMacosInstallTarget {
    ProfileSettings,
    AutomaticGame { game_ref: String },
}

/// Download the one pinned DXVK-macOS archive from a host-owned URL, cap it
/// before parsing, then validate its release hash and file allowlist. No URL,
/// archive pathname, command, environment variable, or DLL choice crosses
/// the WebView boundary.
async fn download_verified_dxvk_macos_package() -> Result<wine_runner::DxvkMacosPackage, String> {
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| wine_runner::WineRunnerError::DxvkDownload.to_string())?
        .get(wine_runner::DXVK_MACOS_DOWNLOAD_URL)
        .send()
        .await
        .map_err(|_| wine_runner::WineRunnerError::DxvkDownload.to_string())?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > MAX_DXVK_DOWNLOAD_BYTES as u64)
    {
        return Err(wine_runner::WineRunnerError::DxvkDownload.to_string());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| wine_runner::WineRunnerError::DxvkDownload.to_string())?;
        if bytes.len().saturating_add(chunk.len()) > MAX_DXVK_DOWNLOAD_BYTES {
            return Err(wine_runner::WineRunnerError::DxvkDownload.to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    tauri::async_runtime::spawn_blocking(move || wine_runner::load_dxvk_macos_package_bytes(&bytes))
        .await
        .map_err(|_| "DXVK-macOS package validation did not finish. Try again.".to_string())?
        .map_err(|error| error.to_string())
}

/// Download and install the one allowlisted DXVK-macOS archive into a profile
/// private prefix. Callers hold only a validated opaque profile id; the fixed
/// URL, archive parser, Wine process and DLL selection remain host-owned.
async fn install_verified_dxvk_macos_for_profile(
    profile_id: &str,
    target: DxvkMacosInstallTarget,
    state: &AppState,
) -> Result<WineSettingsView, String> {
    if !valid_wine_opaque_id(profile_id) {
        return Err("This Wine profile is no longer available.".into());
    }
    if let DxvkMacosInstallTarget::AutomaticGame { game_ref } = &target
        && !valid_wine_opaque_id(game_ref)
    {
        return Err("This Windows game needs to be reimported before it can launch.".into());
    }
    let profile_id = profile_id.to_string();
    let profile_is_available = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .wine_profile(&profile_id)
        .is_some_and(|profile| profile.enabled);
    if !profile_is_available {
        return Err("Enable this Wine profile before installing DXVK-macOS.".into());
    }

    // Downloading and parsing happen without the catalog/prefix mutation
    // lease, so settings and navigation stay responsive while the fixed
    // package is fetched. Prefix writes begin only after validation succeeds.
    let package = download_verified_dxvk_macos_package().await?;

    let prefix_root = state.wine_prefix_root.clone();
    let catalog_path = state.catalog_path.clone();
    let catalog_state = Arc::clone(&state.catalog);
    let mutation = Arc::clone(&state.catalog_mutation);
    tauri::async_runtime::spawn_blocking(move || {
        let _mutation = mutation
            .lock()
            .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
        let profile = {
            let catalog = catalog_state
                .read()
                .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
            let profile = catalog
                .wine_profile(&profile_id)
                .cloned()
                .filter(|profile| profile.enabled)
                .ok_or_else(|| "Enable this Wine profile before installing DXVK-macOS.".to_string())?;
            if let DxvkMacosInstallTarget::AutomaticGame { game_ref } = &target {
                let inventory = catalog.wine_inventory_entry(&profile_id, game_ref).ok_or_else(|| {
                    "This Windows game needs to be reimported before it can launch.".to_string()
                })?;
                if !automatic_dxvk_is_eligible(inventory) {
                    return Err("This Windows game keeps its selected Wine compatibility mode.".into());
                }
            }
            profile
        };

        wine_runner::install_dxvk_macos(&profile, &prefix_root, &package)
            .map_err(|error| error.to_string())?;

        let mut next = catalog_state
            .read()
            .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
            .clone();
        let current_profile = next
            .wine_profiles
            .iter_mut()
            .find(|candidate| candidate.id == profile_id)
            .ok_or_else(|| "This Wine profile is no longer available.".to_string())?;
        if *current_profile != profile {
            return Err("This Wine profile changed while DXVK-macOS was installing. Try again.".into());
        }
        match target {
            // This is the user-selected profile setting. It retains the
            // legacy shared-prefix migration behaviour and refreshes Auto
            // choices that have not explicitly rejected DXVK.
            DxvkMacosInstallTarget::ProfileSettings => {
                current_profile.graphics.backend = WineGraphicsBackend::DxvkMacos;
                for entry in next
                    .wine_inventory
                    .iter_mut()
                    .filter(|entry| entry.profile_id == profile_id)
                    .filter(|entry| {
                        entry.compatibility.prefix_layout
                            == catalog::WinePrefixLayout::LegacySharedProfile
                    })
                {
                    entry.compatibility.graphics.backend = WineGraphicsBackend::DxvkMacos;
                    entry.compatibility.last_backend = Some(WineGraphicsBackend::DxvkMacos);
                }
                for entry in next
                    .wine_inventory
                    .iter_mut()
                    .filter(|entry| entry.profile_id == profile_id)
                    .filter(|entry| automatic_dxvk_is_eligible(entry))
                {
                    entry.compatibility.last_backend = None;
                }
            }
            // The first automatic launch is never a profile-wide graphics
            // choice. Persist only this game's fresh Auto decision so legacy
            // games and any explicit Wine 3D setting stay exactly as they
            // were.
            DxvkMacosInstallTarget::AutomaticGame { game_ref } => {
                let entry = next
                    .wine_inventory
                    .iter_mut()
                    .find(|entry| entry.profile_id == profile_id && entry.game_ref == game_ref)
                    .ok_or_else(|| {
                        "This Windows game needs to be reimported before it can launch."
                            .to_string()
                    })?;
                if !automatic_dxvk_is_eligible(entry) {
                    return Err("This Windows game keeps its selected Wine compatibility mode.".into());
                }
                entry.compatibility.last_backend = None;
            }
        }
        persist_catalog(&next, &catalog_path).map_err(|_| {
            "DXVK-macOS was installed, but Orivo could not save this profile setting. Reinstall it and try again."
                .to_string()
        })?;
        let response = wine_settings_view(&next);
        let mut catalog = catalog_state
            .write()
            .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
        *catalog = next;
        Ok::<WineSettingsView, String>(response)
    })
    .await
    .map_err(|_| "DXVK-macOS installation did not finish. Try again.".to_string())?
}

/// Install the fixed DXVK-macOS runtime on explicit user request. The same
/// host-only helper is also used before an automatic Wine game launch so that
/// a new profile does not silently fall back to Wine 3D for D3D11 titles.
#[tauri::command]
async fn install_dxvk_macos_for_profile(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<WineSettingsView, String> {
    require_wine_runner_platform()?;
    install_verified_dxvk_macos_for_profile(
        &profile_id,
        DxvkMacosInstallTarget::ProfileSettings,
        &state,
    )
    .await
}

fn automatic_dxvk_is_eligible(inventory: &WineGameInventoryEntry) -> bool {
    inventory.compatibility.graphics.backend == WineGraphicsBackend::Auto
        && inventory.compatibility.prefix_layout == catalog::WinePrefixLayout::Isolated
        && !inventory
            .compatibility
            .rejected_backends
            .contains(&WineGraphicsBackend::DxvkMacos)
}

/// Prepare DXVK on demand for a new Auto game before it reaches Wine 3D. The
/// preflight reads only the selected profile's host-owned prefix; a missing or
/// corrupted seed triggers the one pinned, verified download rather than an
/// unhelpful D3D11 device failure inside the game.
async fn ensure_dxvk_macos_for_automatic_game(
    app: &AppHandle,
    game_id: &str,
    profile: &WineProfile,
    inventory: &WineGameInventoryEntry,
    state: &AppState,
) -> Result<bool, String> {
    if profile.graphics.backend == WineGraphicsBackend::D3dMetal
        || inventory.compatibility.graphics.backend == WineGraphicsBackend::D3dMetal
        || !automatic_dxvk_is_eligible(inventory)
    {
        return Ok(false);
    }

    let profile_for_check = profile.clone();
    let prefix_root = state.wine_prefix_root.clone();
    let available = tauri::async_runtime::spawn_blocking(move || {
        wine_runner::profile_has_dxvk_macos_runtime(&profile_for_check, &prefix_root)
    })
    .await
    .map_err(|_| "Wine compatibility preflight did not finish. Try again.".to_string())?;
    if available {
        return Ok(false);
    }

    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        WINE_LAUNCH_STATUS_EVENT,
        WineLaunchStatusEvent {
            game_id: game_id.to_string(),
            phase: "preparing",
            message: "Getting this game ready to run on your Mac…".into(),
        },
    );
    install_verified_dxvk_macos_for_profile(
        &profile.id,
        DxvkMacosInstallTarget::AutomaticGame {
            game_ref: inventory.game_ref.clone(),
        },
        state,
    )
    .await?;
    Ok(true)
}

/// Return a profile to Wine's built-in 3D path. The optional DXVK files stay
/// inside the profile's private prefix, but no longer receive an override at
/// launch. This gives users a safe, reversible fallback when an experimental
/// D3D10/11 translation causes a regression.
#[tauri::command]
fn use_wine_3d_for_profile(
    profile_id: String,
    state: State<'_, AppState>,
) -> Result<WineSettingsView, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&profile_id) {
        return Err("This Wine profile is no longer available.".into());
    }
    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .clone();
    let profile = next
        .wine_profiles
        .iter_mut()
        .find(|profile| profile.id == profile_id)
        .ok_or_else(|| "This Wine profile is no longer available.".to_string())?;
    profile.graphics.backend = WineGraphicsBackend::WineD3d;
    for entry in next
        .wine_inventory
        .iter_mut()
        .filter(|entry| entry.profile_id == profile_id)
        .filter(|entry| {
            entry.compatibility.prefix_layout == catalog::WinePrefixLayout::LegacySharedProfile
        })
    {
        entry.compatibility.graphics.backend = WineGraphicsBackend::WineD3d;
        entry.compatibility.last_backend = Some(WineGraphicsBackend::WineD3d);
    }
    persist_catalog(&next, &state.catalog_path)
        .map_err(|_| "Orivo could not save this graphics setting. Try again.".to_string())?;
    let response = wine_settings_view(&next);
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    *catalog = next;
    Ok(response)
}

/// Advance one Wine game's closed Auto policy after the user explicitly asks
/// for a retry. This never observes a short-lived process and relaunches on
/// its own: early exit is ambiguous, so the next backend is selected only by
/// this path-free user action.
#[tauri::command]
async fn retry_wine_game_in_compatibility(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<LaunchResult, String> {
    require_wine_runner_platform()?;
    if !valid_catalog_game_lookup_id(&game_id) {
        return Err("This Wine game is no longer available.".into());
    }
    let catalog_path = state.catalog_path.clone();
    let catalog_state = Arc::clone(&state.catalog);
    let mutation = Arc::clone(&state.catalog_mutation);
    tauri::async_runtime::spawn_blocking(move || {
        let _mutation = mutation
            .lock()
            .map_err(|_| "Wine compatibility is temporarily unavailable.".to_string())?;
        let mut next = catalog_state
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?
            .clone();
        let (profile_id, game_ref) = next
            .games
            .iter()
            .find(|game| game.id == game_id)
            .and_then(|game| match &game.launch_target {
                LaunchTarget::Runner {
                    runner_id,
                    profile_id,
                    game_ref,
                } if is_wine_runner_id(runner_id) => {
                    Some((profile_id.clone(), game_ref.clone()))
                }
                LaunchTarget::Direct
                | LaunchTarget::Steam { .. }
                | LaunchTarget::Runner { .. }
                | LaunchTarget::Provider { .. } => None,
            })
            .ok_or_else(|| "This Wine game is no longer available.".to_string())?;
        let inventory = next
            .wine_inventory
            .iter_mut()
            .find(|entry| entry.profile_id == profile_id && entry.game_ref == game_ref)
            .ok_or_else(|| "This Windows game needs to be reimported before it can launch.".to_string())?;
        if inventory.compatibility.graphics.backend != WineGraphicsBackend::Auto
            || inventory.compatibility.prefix_layout
                != catalog::WinePrefixLayout::Isolated
        {
            return Err(
                "This imported game keeps its existing Wine compatibility setup. Launch it again or import it as a new isolated game."
                    .into(),
            );
        }
        let current = inventory.compatibility.last_backend.ok_or_else(|| {
            "Orivo has not selected a compatibility mode for this game yet. Launch it once first."
                .to_string()
        })?;
        if current == WineGraphicsBackend::D3dMetal {
            return Err(
                "D3DMetal games do not fall back to DXVK. Check your Whisky installation and try again."
                    .into(),
            );
        }
        if current == WineGraphicsBackend::WineD3d {
            return Err(
                "Wine 3D is already the final compatibility fallback for this game. Launch it again after updating its Wine engine or compatibility runtime."
                    .into(),
            );
        }
        if current == WineGraphicsBackend::Auto
            || inventory.compatibility.rejected_backends.contains(&current)
        {
            return Err("This Wine compatibility retry is no longer available. Launch the game again.".into());
        }
        inventory.compatibility.rejected_backends.push(current);
        inventory.compatibility.last_backend = None;
        persist_catalog(&next, &catalog_path).map_err(|_| {
            "Orivo could not save this compatibility retry. The game was not launched.".to_string()
        })?;
        let mut catalog = catalog_state
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable.".to_string())?;
        *catalog = next;
        Ok(LaunchResult {
            status: "Retrying this game in the next compatible Wine mode".into(),
            handoff: None,
        })
    })
    .await
    .map_err(|_| "Wine compatibility retry did not finish. Try again.".to_string())?
}

#[tauri::command]
async fn import_wine_games(
    profile_id: String,
    job_id: String,
    game_refs: Vec<String>,
    state: State<'_, AppState>,
) -> Result<WineImportResponse, String> {
    require_wine_runner_platform()?;
    if !valid_wine_opaque_id(&profile_id)
        || !valid_wine_opaque_id(&job_id)
        || game_refs.is_empty()
        || game_refs.len() > MAX_WINE_IMPORT_SELECTION
        || game_refs
            .iter()
            .any(|game_ref| !valid_wine_opaque_id(game_ref))
    {
        return Err("Choose valid Windows games from this Wine import preview.".into());
    }
    let requested = game_refs.into_iter().collect::<BTreeSet<_>>();
    let (candidates, job) = {
        let jobs = state
            .wine_scan_jobs
            .lock()
            .map_err(|_| "Wine import is temporarily unavailable.".to_string())?;
        let job = jobs.get(&job_id).ok_or_else(|| {
            "This Wine import is no longer available. Start it again.".to_string()
        })?;
        if job.profile_id != profile_id {
            return Err("This Wine import does not belong to that profile.".into());
        }
        let scan = job
            .state
            .lock()
            .map_err(|_| "Wine import is temporarily unavailable.".to_string())?;
        if scan.phase != WineScanPhase::Ready {
            return Err("Wait for the Wine scan to finish before importing games.".into());
        }
        (scan.candidates.clone(), Arc::clone(job))
    };
    let candidates_by_ref = candidates
        .into_iter()
        .map(|candidate| (candidate.game_ref.clone(), candidate))
        .collect::<BTreeMap<_, _>>();
    let mut selected = Vec::new();
    let mut skipped_refs = Vec::new();
    for game_ref in requested {
        match candidates_by_ref.get(&game_ref) {
            Some(candidate) => selected.push(candidate.clone()),
            None => skipped_refs.push(game_ref),
        }
    }

    let (profile, direct_games) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
        let profile = catalog
            .wine_profile(&profile_id)
            .cloned()
            .filter(|profile| profile.enabled)
            .ok_or_else(|| "This Wine profile is disabled or no longer available.".to_string())?;
        let direct_games = catalog
            .games
            .iter()
            .filter(|game| is_local_direct_windows_game(game))
            .filter_map(|game| {
                game.executable_path
                    .as_ref()
                    .map(|path| (game.id.clone(), path.clone()))
            })
            .collect::<Vec<_>>();
        (profile, direct_games)
    };
    // A preview is not an authorization grant. Hashing and canonical scope
    // checks happen in a worker before anything is persisted, so a moved or
    // swapped executable cannot become a durable but dead library card.
    let revalidation_profile = profile.clone();
    let revalidation_cancelled = Arc::clone(&job.cancelled);
    let selected = tauri::async_runtime::spawn_blocking(move || {
        // A Direct import is a host-owned prior grant, not a new path coming
        // from the WebView. Resolve it in the same worker as the selected
        // scan candidates so matching it never blocks navigation or expands
        // the selected profile's scopes.
        let mut canonical_direct_games = BTreeMap::new();
        for (game_id, executable) in direct_games {
            if let Ok(executable) = fs::canonicalize(executable) {
                canonical_direct_games.entry(executable).or_insert(game_id);
            }
        }
        selected
            .into_iter()
            .map(|candidate| {
                let candidate = wine_runner::revalidate_wine_import_candidate(
                    &revalidation_profile,
                    &candidate,
                    &revalidation_cancelled,
                )?;
                let origin_direct_game_id = canonical_direct_games
                    .get(&candidate.executable_path)
                    .cloned();
                Ok((candidate, origin_direct_game_id))
            })
            .collect::<Result<Vec<_>, _>>()
    })
    .await
    .map_err(|_| "Wine import validation did not finish. Try the scan again.".to_string())?
    .map_err(|error| match error {
        wine_runner::WineRunnerError::GameOutsideScope => {
            "A selected Windows game is outside this profile's allowed folders. Scan again."
                .to_string()
        }
        wine_runner::WineRunnerError::GameMissing => {
            "A selected Windows game is no longer available. Scan again.".to_string()
        }
        wine_runner::WineRunnerError::GameNotLaunchable => {
            "A selected Windows game changed after the preview. Scan again.".to_string()
        }
        error => error.to_string(),
    })?;

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?
        .clone();
    if next.wine_profile(&profile_id) != Some(&profile) {
        return Err(
            "This Wine profile changed while games were being validated. Scan again.".into(),
        );
    }
    let scan_is_ready = job
        .state
        .lock()
        .map_err(|_| "Wine import is temporarily unavailable.".to_string())?
        .phase
        == WineScanPhase::Ready;
    if !scan_is_ready {
        return Err("This Wine import was cancelled. Scan again before importing games.".into());
    }
    let imported_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or_default();
    let mut imported_ids = Vec::new();
    let mut updated_ids = Vec::new();
    for (candidate, suggested_direct_game_id) in selected {
        let direct_game = suggested_direct_game_id.as_deref().and_then(|game_id| {
            next.games
                .iter()
                .find(|game| game.id == game_id)
                .filter(|game| is_local_direct_windows_game(game))
                .cloned()
        });
        let can_associate_direct = direct_game.as_ref().is_some_and(|direct_game| {
            !next.wine_inventory.iter().any(|entry| {
                entry.origin_direct_game_id.as_deref() == Some(direct_game.id.as_str())
                    && (entry.profile_id != profile_id || entry.game_ref != candidate.game_ref)
            })
        });
        let inventory = WineGameInventoryEntry {
            profile_id: profile_id.clone(),
            game_ref: candidate.game_ref.clone(),
            title: candidate.title.clone(),
            executable_path: candidate.executable_path.clone(),
            fingerprint: candidate.fingerprint.clone(),
            imported_at: Some(imported_at),
            compatibility: WineGameCompatibility::automatic(),
            origin_direct_game_id: can_associate_direct
                .then(|| direct_game.as_ref().map(|game| game.id.clone()))
                .flatten(),
        };
        let game = direct_game
            .as_ref()
            .filter(|_| can_associate_direct)
            .map(|game| wine_catalog_game_from_direct(&profile_id, &candidate, game))
            .unwrap_or_else(|| wine_catalog_game(&profile_id, &candidate));
        let game_id = game.id.clone();
        let inserted = if let Some(direct_game) = direct_game.filter(|_| can_associate_direct) {
            next.associate_direct_game_with_wine_profile(&direct_game.id, inventory, game)
                .map_err(|_| "A selected Windows game could not be imported safely.".to_string())?
        } else {
            next.upsert_wine_inventory(inventory).map_err(|_| {
                "A selected Windows game is no longer inside this profile's allowed folders."
                    .to_string()
            })?;
            next.upsert_runner(game)
                .map_err(|_| "A selected Windows game could not be imported safely.".to_string())?
        };
        if inserted {
            imported_ids.push(game_id);
        } else {
            updated_ids.push(game_id);
        }
    }
    if !imported_ids.is_empty() || !updated_ids.is_empty() {
        if let Some(profile) = next
            .wine_profiles
            .iter_mut()
            .find(|profile| profile.id == profile_id)
        {
            profile.last_imported_at = Some(imported_at);
        }
    }
    persist_catalog(&next, &state.catalog_path).map_err(|_| {
        "Orivo could not save these Wine games. Your library was left unchanged.".to_string()
    })?;
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "Wine profiles are temporarily unavailable.".to_string())?;
    *catalog = next;
    Ok(WineImportResponse {
        imported_ids,
        updated_ids,
        skipped_refs,
    })
}

// `(async)` rather than a plain command: the body walks the Epic install
// directory and can persist the catalog, and the detail page polls it every
// 2.5s while a download runs. Executed inline, that scan and fsync land on the
// IPC thread for the length of a multi-hour install. The function stays sync so
// the catalog guard is never held across an await; Tauri just stops running it
// on the main thread.
#[tauri::command(async)]
fn get_library(app: AppHandle, state: State<'_, AppState>) -> Result<LibraryState, String> {
    // A game installed or removed in the Epic launcher has to show up here
    // without waiting for the next account sync, so the manifests are re-read
    // on every Library load.
    refresh_epic_install_state(&state)?;
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    Ok(library_state(&app, &catalog))
}

/// Join the Epic Games Launcher's own manifests into the catalog. This is a
/// purely local read: no account, no token and no network, so it works for a
/// library that was synced long ago and stays correct when the user installs
/// something in the launcher itself. Nothing is written unless something
/// actually changed, so opening the Library does not churn the catalog file.
fn refresh_epic_install_state(state: &State<'_, AppState>) -> Result<(), String> {
    let has_epic_games = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .games
        .iter()
        .any(|game| game.source == GameSource::Epic);
    if !has_epic_games {
        return Ok(());
    }

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let mut next_catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .clone();
    if !apply_epic_install_state(&mut next_catalog) {
        return Ok(());
    }
    // A launcher state Orivo could not persist is not worth failing the whole
    // Library over: the next load re-reads the same manifests.
    if let Err(error) = persist_catalog(&next_catalog, &state.catalog_path) {
        eprintln!("orivo: the Epic install state could not be persisted: {error}");
        return Ok(());
    }
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    *catalog = next_catalog;
    Ok(())
}

/// Rewrite every Epic record's install state from the launcher's manifests.
/// Returns whether anything moved.
fn apply_epic_install_state(catalog: &mut Catalog) -> bool {
    let statuses = epic_install::statuses();
    let mut changed = false;

    for game in catalog.games.iter_mut() {
        if game.source != GameSource::Epic {
            continue;
        }
        let status = game
            .source_id
            .as_deref()
            .and_then(|app_name| statuses.get(app_name))
            .cloned();

        // A flag, never a path. Only a finished install counts: a download
        // still running must not make a game look ready to launch.
        let installed = status
            .as_ref()
            .is_some_and(|status| status.state == epic_install::EpicInstallState::Installed);
        changed |= set_or_remove_extra(
            game,
            catalog::SOURCE_INSTALLED_KEY,
            installed.then_some(serde_json::Value::Bool(true)),
        );

        let installing = status
            .as_ref()
            .filter(|status| status.state == epic_install::EpicInstallState::Installing);
        let installing_value = installing.map(|status| serde_json::Value::from(status.percent));
        changed |= set_or_remove_extra(
            game,
            catalog::SOURCE_INSTALLING_KEY,
            installing.map(|_| serde_json::Value::Bool(true)),
        );
        changed |= set_or_remove_extra(game, catalog::SOURCE_INSTALL_PERCENT_KEY, installing_value);
    }
    changed
}

/// Write an `extra` key, or drop it when the provider no longer reports one.
/// Returns whether the record changed.
fn set_or_remove_extra(game: &mut Game, key: &str, value: Option<serde_json::Value>) -> bool {
    match value {
        Some(value) => {
            if game.extra.get(key) == Some(&value) {
                return false;
            }
            game.extra.insert(key.to_string(), value);
            true
        }
        None => game.extra.remove(key).is_some(),
    }
}

/// Adds a freshly installed executable to the library through the same
/// transaction an explicit import uses, so an installed game is launchable
/// without the user importing it a second time by hand.
pub(crate) fn register_installed_game(
    app: &AppHandle,
    executable: PathBuf,
    store_game_id: Option<&str>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut game = Game::from_executable(executable).map_err(|error| error.to_string())?;
    let _ = cache_game_media(app, &mut game);
    // A game installed from the Store keeps the Store's title, copy and
    // artwork. Deriving them from the Windows binary instead would give the
    // card the installer's icon and the executable's file name.
    if let Some(presentation) = store_game_id.and_then(store::presentation_for) {
        game.title = presentation.title;
        if !presentation.short_description.trim().is_empty() {
            game.description = Some(presentation.short_description);
        }
        for (key, url) in [
            (STORE_COVER_URL_KEY, presentation.cover_url),
            (STORE_HERO_URL_KEY, presentation.hero_url),
            (STORE_LANDSCAPE_URL_KEY, presentation.landscape_url),
        ] {
            if !url.trim().is_empty() {
                game.extra
                    .insert(key.into(), serde_json::Value::String(url));
            }
        }
    }
    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let mut next_catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .clone();
    // A duplicate install must refresh the existing card rather than fail the
    // whole installation after the files have already landed.
    if next_catalog.add(game).is_err() {
        return Ok(());
    }
    auto_apply_wine_to_direct_games(&mut next_catalog, &state.wine_prefix_root);
    next_catalog
        .save_atomically(&state.catalog_path)
        .map_err(|error| error.to_string())?;
    let mut catalog = state
        .catalog
        .write()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    *catalog = next_catalog;
    refresh_detail_projection(&catalog);
    Ok(())
}

#[tauri::command]
fn import_game(app: AppHandle, state: State<'_, AppState>) -> Result<ImportResponse, String> {
    let unchanged = |state: &State<'_, AppState>| -> Result<ImportResponse, String> {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        Ok(ImportResponse {
            games: library_state(&app, &catalog).games,
            imported_id: None,
            imported_ids: Vec::new(),
            failed: 0,
            failure: None,
        })
    };
    #[cfg(mobile)]
    {
        return unchanged(&state);
    }
    #[cfg(desktop)]
    {
        // Several at once: a folder of shortcuts is imported by selecting
        // all of them, as well as through a games folder.
        let Some(picked) = rfd::FileDialog::new()
            .set_title("Import games: apps, executables or shortcuts")
            .pick_files()
            .filter(|picked| !picked.is_empty())
        else {
            return unchanged(&state);
        };

        import_picked(&app, &state, &picked)
    }
}

/// Imports picked files as cards, in one catalog transaction. Shared by Import
/// and by an emulator's Add games.
#[cfg(desktop)]
fn import_picked(
    app: &AppHandle,
    state: &State<'_, AppState>,
    picked: &[PathBuf],
) -> Result<ImportResponse, String> {
    let app = app.clone();
    {
        let mut games = Vec::new();
        let mut failures = Vec::new();
        for path in picked {
            match game_folder::game_for_path(path) {
                Ok(mut game) => {
                    // Media is optional; a damaged image must not prevent a
                    // valid game from entering the library.
                    let _ = cache_game_media(&app, &mut game);
                    games.push(game);
                }
                Err(error) => failures.push(error),
            }
        }
        if games.is_empty() {
            return Err(failures
                .into_iter()
                .next()
                .unwrap_or_else(|| "Could not import this game.".into()));
        }

        let (response, imported_ids) = {
            let _mutation = state
                .catalog_mutation
                .lock()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            let mut next_catalog = state
                .catalog
                .read()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
                .clone();
            let mut direct_ids = Vec::new();
            for game in games {
                let id = game.id.clone();
                match next_catalog.add(game) {
                    Ok(()) => direct_ids.push(id),
                    Err(error) => failures.push(error.to_string()),
                }
            }
            if direct_ids.is_empty() {
                return Err(failures
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "Could not import this game.".into()));
            }
            // A newly imported Windows .exe becomes a Wine-Staging card in the same
            // transaction, so the returned library already shows it as launchable
            // without the user opening any Wine setup.
            auto_apply_wine_to_direct_games(&mut next_catalog, &state.wine_prefix_root);
            // When the .exe was auto-associated, its Direct card is hidden behind a
            // managed Wine runner card with a different id. Surface that runner id so
            // the UI selects the card it can actually see and launch.
            let imported_ids = direct_ids
                .iter()
                .map(|direct_id| visible_game_id(&next_catalog, direct_id))
                .collect::<Vec<_>>();
            persist_catalog(&next_catalog, &state.catalog_path)
                .map_err(|error| error.to_string())?;
            {
                let mut catalog = state
                    .catalog
                    .write()
                    .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
                *catalog = next_catalog;
            }
            let catalog = state
                .catalog
                .read()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            (library_state(&app, &catalog), imported_ids)
        };
        debug_assert!(
            imported_ids
                .iter()
                .all(|id| response.games.iter().any(|game| &game.id == id))
        );
        Ok(ImportResponse {
            games: response.games,
            imported_id: imported_ids.last().cloned(),
            imported_ids,
            failed: failures.len(),
            failure: failures.into_iter().next(),
        })
    }
}

/// An emulator's Add games: its own game files, picked in one go, imported as
/// cards that Play then starts through it.
#[tauri::command]
fn import_emulator_games(
    app: AppHandle,
    id: String,
    state: State<'_, AppState>,
) -> Result<Option<ImportResponse>, String> {
    #[cfg(mobile)]
    {
        let _ = (app, id, state);
        return Ok(None);
    }
    #[cfg(desktop)]
    {
        let (title, extensions): (&str, &[&str]) = match id.as_str() {
            "dolphin" => (
                "Add GameCube and Wii games",
                &["iso", "gcm", "gcz", "ciso", "wbfs", "wia", "rvz", "wad", "dol", "elf", "tgc"],
            ),
            "switch" => ("Add Switch games", &["nsp", "xci", "nca", "nro", "nso", "nup"]),
            _ => return Err("Unknown emulator.".into()),
        };
        let Some(picked) = rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Games", extensions)
            .pick_files()
            .filter(|picked| !picked.is_empty())
        else {
            return Ok(None);
        };
        import_picked(&app, &state, &picked).map(Some)
    }
}

/// The id of the card the library shows for a Direct game: its managed Wine
/// card when the import turned it into one, itself otherwise.
fn visible_game_id(catalog: &Catalog, direct_id: &str) -> String {
    catalog
        .wine_inventory
        .iter()
        .find(|entry| entry.origin_direct_game_id.as_deref() == Some(direct_id))
        .map(|entry| wine_game_id(&entry.profile_id, &entry.game_ref))
        .unwrap_or_else(|| direct_id.to_string())
}

/// Add a folder to the games folders without asking and without scanning:
/// the background scan picks it up. A folder already there stays as it is.
#[cfg(desktop)]
fn remember_game_folder(app: &AppHandle, folder: &Path) {
    let Some(record) = game_folder_record(app) else {
        return;
    };
    let Ok(_record) = GAME_FOLDER_RECORD_LOCK.lock() else {
        return;
    };
    let mut folders = game_folder::GameFolders::load(&record);
    if folders.add(folder) {
        let _ = folders.save(&record);
    }
}

#[cfg(mobile)]
fn remember_game_folder(_app: &AppHandle, _folder: &Path) {}

/// Let the player add a folder their games live in. Every game in it is then
/// added by a scan this starts without waiting, whose report arrives as a
/// `game-folder-scanned` event. Choosing a folder already in the list looks
/// in it again. Returns the folder's name, or `None` when the dialog was
/// cancelled.
#[tauri::command]
fn choose_game_folder(app: AppHandle) -> Result<Option<String>, String> {
    #[cfg(mobile)]
    {
        let _ = app;
        return Ok(None);
    }
    #[cfg(desktop)]
    {
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a games folder")
            .pick_folder()
        else {
            return Ok(None);
        };
        let record = game_folder_record(&app).ok_or("The app data folder is unavailable.")?;
        {
            let _record = GAME_FOLDER_RECORD_LOCK
                .lock()
                .map_err(|_| "The games folders are temporarily unavailable.".to_string())?;
            let mut folders = game_folder::GameFolders::load(&record);
            if folders.add(&folder) {
                folders.save(&record).map_err(|error| error.to_string())?;
            }
        }
        let only = game_folder::folder_id(&folder);
        let scanning = app.clone();
        thread::spawn(move || run_game_folder_scan(&scanning, ScanRequest::Folder(only)));
        Ok(Some(game_folder::folder_label(&folder)))
    }
}

/// The games folders, by name and opaque id. Paths stay on this side.
#[tauri::command]
fn list_game_folders(app: AppHandle) -> Result<Vec<game_folder::GameFolderView>, String> {
    let record = game_folder_record(&app).ok_or("The app data folder is unavailable.")?;
    Ok(game_folder::GameFolders::load(&record).views())
}

/// Stop watching one games folder. The games it added stay in the library.
#[tauri::command]
fn remove_game_folder(
    app: AppHandle,
    folder_id: String,
) -> Result<Vec<game_folder::GameFolderView>, String> {
    let record = game_folder_record(&app).ok_or("The app data folder is unavailable.")?;
    let _record = GAME_FOLDER_RECORD_LOCK
        .lock()
        .map_err(|_| "The games folders are temporarily unavailable.".to_string())?;
    let mut folders = game_folder::GameFolders::load(&record);
    if folders.remove(&folder_id) {
        folders.save(&record).map_err(|error| error.to_string())?;
    }
    Ok(folders.views())
}

/// The games folders, as paths, for a search that runs on this side.
fn game_folder_paths(app: &AppHandle) -> Vec<PathBuf> {
    let Some(record) = game_folder_record(app) else {
        return Vec::new();
    };
    match GAME_FOLDER_RECORD_LOCK.lock() {
        Ok(_record) => game_folder::GameFolders::load(&record)
            .folders
            .into_iter()
            .map(|folder| folder.path)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Whether pressing Play on this card would start a program that is gone:
/// its own way of starting, or the one chosen, is the local program.
fn starts_a_missing_program(state: &AppState, game_id: &str, option: Option<&str>) -> bool {
    let Ok(catalog) = state.catalog.read() else {
        return false;
    };
    let Some(game) = catalog.games.iter().find(|game| game.id == game_id) else {
        return false;
    };
    let target = option
        .and_then(|option| launch_target_for_option(game, option))
        .unwrap_or_else(|| game.launch_target.clone());
    matches!(target, LaunchTarget::Direct) && moved_games::is_missing(game)
}

/// Show Orivo where a game is now, when it moved somewhere no search reached.
/// The card keeps its id, play time and artwork; only what it starts changes.
/// Returns the game's title, or `None` when the dialog was cancelled.
#[tauri::command]
fn locate_game(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: String,
) -> Result<Option<String>, String> {
    #[cfg(mobile)]
    {
        let _ = (app, state, game_id);
        return Ok(None);
    }
    #[cfg(desktop)]
    {
        let _ = &app;
        let title = {
            let catalog = state
                .catalog
                .read()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            let game = catalog
                .games
                .iter()
                .find(|game| game.id == game_id)
                .ok_or_else(|| "This game is no longer in your library.".to_string())?;
            if game.source != GameSource::Local || !matches!(game.launch_target, LaunchTarget::Direct) {
                return Err("Its store or runner keeps track of this game.".into());
            }
            game.title.clone()
        };
        let Some(picked) = rfd::FileDialog::new()
            .set_title(format!("Where is {title} now?"))
            .pick_file()
        else {
            return Ok(None);
        };
        let found = game_folder::game_for_path(&picked)?;
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        if next.games.iter().any(|game| {
            game.id != game_id
                && game.source == GameSource::Local
                && !game.hidden
                && game.executable_path.is_some()
                && game.executable_path == found.executable_path
        }) {
            return Err("Another game in your library already starts this program.".into());
        }
        let card = next
            .games
            .iter_mut()
            .find(|game| game.id == game_id)
            .ok_or_else(|| "This game is no longer in your library.".to_string())?;
        moved_games::point_at(card, &found);
        next.validate().map_err(|error| error.to_string())?;
        persist_catalog(&next, &state.catalog_path).map_err(|error| error.to_string())?;
        *state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())? = next;
        Ok(Some(title))
    }
}

/// Look in the games folders now — one of them, or all — and report what was
/// found through the `game-folder-scanned` event, even when nothing was.
#[tauri::command]
fn scan_game_folders(app: AppHandle, folder_id: Option<String>) {
    let request = folder_id.map_or(ScanRequest::All, ScanRequest::Folder);
    thread::spawn(move || run_game_folder_scan(&app, request));
}

fn game_folder_record(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|directory| directory.join(GAME_FOLDER_RECORD))
}

/// Keep the games folders in step with the disk: look in them shortly after
/// startup and then every few minutes, so a game copied in appears by itself.
fn spawn_game_folder_watch(app: AppHandle) {
    thread::spawn(move || {
        thread::sleep(GAME_FOLDER_FIRST_SCAN_DELAY);
        loop {
            run_game_folder_scan(&app, ScanRequest::Periodic);
            thread::sleep(GAME_FOLDER_SCAN_INTERVAL);
        }
    });
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScanRequest {
    /// The background scan: quiet unless it added something.
    Periodic,
    /// The player asked to look in every folder.
    All,
    /// The player chose, or asked to look in, this folder.
    Folder(String),
}

/// What a scan found, for the interface to put into words. No paths: folder
/// names and file extensions only.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameFolderScanEvent {
    /// The player asked for this scan, so it is reported even when it found
    /// nothing new.
    requested: bool,
    added: usize,
    /// The cards added, as the library shows them, for an artwork lookup.
    added_ids: Vec<String>,
    /// Cards that pointed at a tool rather than the game (an older scan's
    /// mistake) and now point at the game.
    repointed: usize,
    /// Such cards hidden: no game beside the tool, or one already in the library.
    hidden: usize,
    /// Titles of the cards whose game moved and was found where it went.
    relocated: Vec<String>,
    /// Cards that started or stopped being shown as not installed, so the
    /// library is pulled again.
    missing_changed: bool,
    folders: Vec<GameFolderScanSummary>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameFolderScanSummary {
    label: String,
    /// `ok`, `missing` (the folder is gone, or its drive is not connected) or
    /// `unreadable`.
    state: &'static str,
    /// Items in the folder, hidden and system files aside.
    entries: usize,
    /// Games found in it, new or not.
    games: usize,
    added: usize,
    /// Found, and already in the library (or removed from it on purpose).
    known: usize,
    /// Found, and impossible to turn into a card: a broken shortcut, or one
    /// only another system can open.
    unusable: usize,
    /// Extensions of the files that are not games, such as `txt`.
    unrecognized: Vec<String>,
}

fn run_game_folder_scan(app: &AppHandle, request: ScanRequest) {
    let _scan = if request == ScanRequest::Periodic {
        match GAME_FOLDER_SCAN.try_lock() {
            Ok(guard) => guard,
            Err(_) => return,
        }
    } else {
        match GAME_FOLDER_SCAN.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    };
    let event = scan_game_folder_record(app, &request);
    if event.requested
        || event.added > 0
        || event.repointed + event.hidden > 0
        || !event.relocated.is_empty()
        || event.missing_changed
    {
        let _ = app.emit_to(MAIN_WINDOW_LABEL, GAME_FOLDER_SCANNED_EVENT, event);
    }
}

/// What the library already holds, to tell a new game from one it has.
struct KnownGames {
    ids: BTreeSet<String>,
    local_paths: Vec<PathBuf>,
    /// Programs of the cards the library shows: a hidden card keeps its own
    /// file out, never a different program of the same install.
    visible_local_paths: Vec<PathBuf>,
    steam_app_ids: BTreeSet<u32>,
    epic_app_names: BTreeSet<String>,
    /// Cards whose game is nowhere to be found: a shortcut in a folder that
    /// now names a program that is there points its card at it.
    missing_ids: BTreeSet<String>,
}

impl KnownGames {
    fn of(catalog: &Catalog) -> Self {
        let mut known = Self {
            missing_ids: BTreeSet::new(),
            ids: BTreeSet::new(),
            local_paths: Vec::new(),
            visible_local_paths: Vec::new(),
            steam_app_ids: BTreeSet::new(),
            epic_app_names: BTreeSet::new(),
        };
        for game in &catalog.games {
            known.ids.insert(game.id.clone());
            if moved_games::marked_missing(game) {
                known.missing_ids.insert(game.id.clone());
            }
            if game.source == GameSource::Local
                && let Some(path) = &game.executable_path
            {
                known.local_paths.push(path.clone());
                if !game.hidden {
                    known.visible_local_paths.push(path.clone());
                }
            }
            if let LaunchTarget::Steam { app_id } = game.launch_target {
                known.steam_app_ids.insert(app_id);
            }
            if game.source == GameSource::Epic
                && let Some(app_name) = &game.source_id
            {
                known.epic_app_names.insert(app_name.clone());
            }
        }
        for entry in &catalog.wine_inventory {
            known.local_paths.push(entry.executable_path.clone());
        }
        known
    }

    /// Whether the library already has the game behind this folder item: a
    /// card for a file in it (whichever executable an update left there), a
    /// card for the program a shortcut starts, or the Steam or Epic game a
    /// launcher shortcut opens.
    fn has_item(&self, found: &game_folder::FoundGame) -> bool {
        if self
            .local_paths
            .iter()
            .any(|path| path.starts_with(&found.entry) || path == &found.path)
        {
            return true;
        }
        let is_url = found
            .path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("url"));
        if is_url && let Some(url) = shortcut::launcher_url(&found.path) {
            return match shortcut::store_link(&url) {
                Some(shortcut::StoreLink::Steam(app_id)) => self.steam_app_ids.contains(&app_id),
                Some(shortcut::StoreLink::Epic(app_name)) => {
                    self.epic_app_names.contains(&app_name)
                }
                None => false,
            };
        }
        false
    }

    /// Whether the library already has this card. A shortcut whose program
    /// lives outside the games folder also matches a card for another program
    /// in the same install folder: `Control.exe` and `Control_DX12.exe` are one
    /// game, and so are a launcher and the binary it starts.
    fn has_game(&self, game: &Game, found: &game_folder::FoundGame) -> bool {
        let Some(executable) = game.executable_path.as_deref() else {
            return self.ids.contains(&game.id);
        };
        if self.ids.contains(&game.id) || self.local_paths.iter().any(|path| path == executable) {
            return true;
        }
        let points_outside = !executable.starts_with(&found.entry);
        points_outside
            && executable.parent().is_some_and(|install| {
                self.visible_local_paths
                    .iter()
                    .any(|path| path.parent() == Some(install))
            })
    }
}

/// Add every game in the games folders that the library does not hold yet.
/// Games already in the library keep their state, a game the player removed
/// is not brought back, and nothing is removed when a game leaves a folder.
fn scan_game_folder_record(app: &AppHandle, request: &ScanRequest) -> GameFolderScanEvent {
    let mut event = GameFolderScanEvent {
        requested: *request != ScanRequest::Periodic,
        ..GameFolderScanEvent::default()
    };
    let Some(record) = game_folder_record(app) else {
        return event;
    };
    let folders = match GAME_FOLDER_RECORD_LOCK.lock() {
        Ok(_record) => game_folder::GameFolders::load(&record),
        Err(_) => return event,
    };
    let Some(state) = app.try_state::<AppState>() else {
        return event;
    };
    let repair = repair_tool_cards(&state);
    event.repointed = repair.repointed;
    event.hidden = repair.hidden;
    // A game moved into a games folder is found there before the folder is
    // read for new games, so it comes back as its own card, not as a second one.
    let places = folders
        .folders
        .iter()
        .map(|folder| folder.path.clone())
        .collect::<Vec<_>>();
    let (relocation, missing_changed) = relocate_moved_cards(&state, &places, None);
    event.relocated = relocation
        .relocated
        .into_iter()
        .map(|(_, title)| title)
        .collect();
    event.missing_changed = missing_changed;
    let known = match state.catalog.read() {
        Ok(catalog) => KnownGames::of(&catalog),
        Err(_) => return event,
    };

    // Copying artwork is the slow part, so it happens before the catalog
    // lease is taken: an import or a launch never waits behind a scan.
    let mut budget = game_folder::MAX_ENTRIES;
    let mut pending = Vec::<(usize, Game)>::new();
    let mut retargeted = Vec::<Game>::new();
    for folder in &folders.folders {
        if let ScanRequest::Folder(id) = request
            && game_folder::folder_id(&folder.path) != *id
        {
            continue;
        }
        let mut summary = GameFolderScanSummary {
            label: game_folder::folder_label(&folder.path),
            state: "ok",
            ..GameFolderScanSummary::default()
        };
        if !folder.path.is_dir() {
            summary.state = "missing";
            event.folders.push(summary);
            continue;
        }
        let scan = game_folder::scan_folder(&folder.path, &mut budget);
        if scan.unreadable {
            summary.state = "unreadable";
            event.folders.push(summary);
            continue;
        }
        let summary_index = event.folders.len();
        summary.entries = scan.entries;
        summary.games = scan.games.len();
        summary.unrecognized = scan.unrecognized.iter().cloned().collect();
        // The folder is the reference: whatever it holds and the library does
        // not becomes a card, including a game removed from the library by
        // hand. Hiding a card is how a game is kept out.
        for found in scan.games {
            if known.has_item(&found) {
                summary.known += 1;
                continue;
            }
            let Ok(mut game) = game_folder::game_for_path(&found.path) else {
                summary.unusable += 1;
                continue;
            };
            if let Some(title) = found.title.as_deref().filter(|title| !title.trim().is_empty()) {
                game.title = title.to_string();
            }
            // A shortcut whose program moved, and that names where it went
            // now (Windows follows a moved target, or the player fixed it).
            if known.missing_ids.contains(&game.id) && !moved_games::is_missing(&game) {
                summary.known += 1;
                retargeted.push(game);
                continue;
            }
            if known.has_game(&game, &found) {
                summary.known += 1;
                continue;
            }
            let _ = cache_game_media(app, &mut game);
            pending.push((summary_index, game));
        }
        event.folders.push(summary);
    }

    for title in retarget_cards(&state, retargeted) {
        event.relocated.push(title);
    }
    add_folder_games(&state, pending, &mut event);
    event
}

/// Points the cards whose game moved at where it went, and marks those that
/// cannot be found (`moved_games::relocate`). The search reads the disk, so it
/// runs on a snapshot and only its outcome is applied under the catalog lease:
/// an import or a launch never waits behind it. Returns what was found, and
/// whether any card changed.
fn relocate_moved_cards(
    state: &AppState,
    places: &[PathBuf],
    only: Option<&str>,
) -> (moved_games::Relocation, bool) {
    let Ok(before) = state.catalog.read().map(|catalog| catalog.clone()) else {
        return Default::default();
    };
    let mut after = before.clone();
    let relocation = moved_games::relocate(&mut after, places, only, &moved_games::spotlight);
    if after == before {
        return (relocation, false);
    }
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return Default::default();
    };
    let mut next = match state.catalog.read() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return Default::default(),
    };
    if !moved_games::carry_over(&mut next, &before, &after)
        || next.validate().is_err()
        || persist_catalog(&next, &state.catalog_path).is_err()
    {
        return (moved_games::Relocation::default(), false);
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
    (relocation, true)
}

/// Points cards at the program their shortcut names now. Returns their titles.
fn retarget_cards(state: &AppState, found: Vec<Game>) -> Vec<String> {
    if found.is_empty() {
        return Vec::new();
    }
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return Vec::new();
    };
    let mut next = match state.catalog.read() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return Vec::new(),
    };
    let mut titles = Vec::new();
    for game in &found {
        if let Some(card) = next.games.iter_mut().find(|card| card.id == game.id) {
            moved_games::point_at(card, game);
            titles.push(card.title.clone());
        }
    }
    if titles.is_empty()
        || next.validate().is_err()
        || persist_catalog(&next, &state.catalog_path).is_err()
    {
        return Vec::new();
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
    titles
}
/// Points the cards an older scan aimed at a checksum checker, a plugin or a
/// crack copy at the game beside it, or hides them (`game_folder::repair_tool_cards`).
fn repair_tool_cards(state: &AppState) -> game_folder::Repair {
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return game_folder::Repair::default();
    };
    let mut next = match state.catalog.read() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return game_folder::Repair::default(),
    };
    let repair = game_folder::repair_tool_cards(&mut next);
    if !repair.changed() || next.validate().is_err() {
        return game_folder::Repair::default();
    }
    if persist_catalog(&next, &state.catalog_path).is_err() {
        return game_folder::Repair::default();
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
    repair
}

/// Adds the games a scan found in one catalog transaction.
fn add_folder_games(state: &AppState, pending: Vec<(usize, Game)>, event: &mut GameFolderScanEvent) {
    if pending.is_empty() {
        return;
    }
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return;
    };
    let mut next = match state.catalog.read() {
        Ok(catalog) => catalog.clone(),
        Err(_) => return,
    };
    let mut added = Vec::new();
    for (summary_index, game) in pending {
        let id = game.id.clone();
        let duplicate = next.games.iter().any(|existing| existing.id == id);
        match next.add(game) {
            Ok(()) => added.push((summary_index, id)),
            Err(_) => {
                if let Some(summary) = event.folders.get_mut(summary_index) {
                    // Added since the scan began, by an import or another folder.
                    if duplicate {
                        summary.known += 1;
                    } else {
                        summary.unusable += 1;
                    }
                }
            }
        }
    }
    if added.is_empty() {
        return;
    }
    // Same as a manual import: a Windows .exe becomes launchable through
    // Wine-Staging in the same transaction, where Wine-Staging is installed.
    auto_apply_wine_to_direct_games(&mut next, &state.wine_prefix_root);
    if persist_catalog(&next, &state.catalog_path).is_err() {
        return;
    }
    for (summary_index, id) in added {
        if let Some(summary) = event.folders.get_mut(summary_index) {
            summary.added += 1;
        }
        event.added += 1;
        event.added_ids.push(visible_game_id(&next, &id));
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
}

/// Whether a card comes from an item of a games folder, so removing it only
/// lasts until the next scan brings it back.
fn is_games_folder_card(app: &AppHandle, game: &Game) -> bool {
    if game.source != GameSource::Local {
        return false;
    }
    let Some(record) = game_folder_record(app) else {
        return false;
    };
    let folders = match GAME_FOLDER_RECORD_LOCK.lock() {
        Ok(_record) => game_folder::GameFolders::load(&record),
        Err(_) => return false,
    };
    folders.folders.iter().any(|folder| {
        game.executable_path
            .as_deref()
            .is_some_and(|path| path.starts_with(&folder.path))
            // A shortcut's card is named after the shortcut, not its program.
            || fs::read_dir(&folder.path).is_ok_and(|entries| {
                entries
                    .filter_map(Result::ok)
                    .any(|entry| catalog::local_game_id(&entry.path()) == game.id)
            })
    })
}

/// Start of the refusal when no cover is found. src/sentry.ts matches on it to
/// keep this expected outcome out of Sentry; change both together.
const NO_ARTWORK_PREFIX: &str = "No cover art was found for ";

fn no_artwork_message(title: &str) -> String {
    format!("{NO_ARTWORK_PREFIX}\u{201c}{title}\u{201d}.")
}

/// Download best-effort cover/hero art for a game via the keyless Steam Store
/// and persist it onto the catalog record, so both the library card and the
/// detail hero paint it. Used right after a manual import and from the game
/// detail page's "Search cover & images" action.
#[tauri::command]
async fn fetch_game_artwork(
    app: AppHandle,
    state: State<'_, AppState>,
    wallpaper: State<'_, wallpaper_search::WallpaperSearchService>,
    game_id: String,
    force: bool,
) -> Result<(), String> {
    let (title, has_art) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let game = catalog
            .games
            .iter()
            .find(|game| game.id == game_id)
            .ok_or_else(|| "This game is no longer in your library.".to_string())?;
        (
            game.title.clone(),
            game.artwork_path.is_some() || game.cover_path.is_some(),
        )
    };
    // The post-import pass (`force = false`) only fills a gap: a game that
    // already found local art keeps it. The detail page's explicit "Search
    // cover & images" passes `force = true` to re-run and replace.
    if has_art && !force {
        return Ok(());
    }
    let url = wallpaper
        .top_artwork_url(&title)
        .await
        .ok_or_else(|| no_artwork_message(&title))?;
    // Only Steam's own CDNs are trusted for a background download.
    let trusted = ["steamstatic.com", "steampowered.com", "akamai"];
    if !trusted.iter().any(|host| url.contains(host)) {
        return Err("The located artwork came from an untrusted source.".to_string());
    }
    let bytes = download_artwork_bytes(&url).await?;
    let cache_dir = media_cache_dir(&app).map_err(|error| error.to_string())?;
    fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let extension = if url
        .split('?')
        .next()
        .unwrap_or(&url)
        .to_ascii_lowercase()
        .ends_with(".png")
    {
        "png"
    } else {
        "jpg"
    };
    let stem = cache_stem(&game_id);
    // A fresh filename each time so the WebView never serves a stale cached
    // image (the asset URL is keyed by path), and it repaints without a restart.
    remove_cached_artwork(&cache_dir, &format!("{stem}-fetched-"));
    let path = cache_dir.join(format!("{stem}-fetched-{}.{extension}", cache_nonce()));
    fs::write(&path, &bytes).map_err(|error| error.to_string())?;

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let mut next_catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .clone();
    let Some(game) = next_catalog
        .games
        .iter_mut()
        .find(|game| game.id == game_id)
    else {
        return Err("This game is no longer in your library.".to_string());
    };
    game.artwork_path = Some(path.clone());
    game.artwork_source_path = Some(path.clone());
    game.cover_path = Some(path.clone());
    game.cover_source_path = Some(path);
    persist_catalog(&next_catalog, &state.catalog_path).map_err(|error| error.to_string())?;
    {
        let mut catalog = state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        *catalog = next_catalog;
    }
    Ok(())
}

/// Refill every artwork role from a reliable, high-resolution source.
///
/// This is what the detail page's "Reset the covers" runs. It replaces the old
/// behaviour of downloading one image and using it as cover, landscape and
/// background at once — which is why a game synced from Xbox or the Microsoft
/// Store ended up with a small square thumbnail everywhere, or with nothing.
///
/// A role Orivo cannot find art for keeps whatever it had; the response says
/// which roles were actually replaced, so a partial result never reads as a
/// complete one.
#[tauri::command]
async fn reset_game_artwork(
    app: AppHandle,
    state: State<'_, AppState>,
    credentials: State<'_, Arc<wallpaper_credentials::WallpaperCredentialsService>>,
    game_id: String,
) -> Result<ArtworkResetResponse, String> {
    let title = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        catalog
            .games
            .iter()
            .find(|game| game.id == game_id)
            .map(|game| game.title.clone())
            .ok_or_else(|| "This game is no longer in your library.".to_string())?
    };

    apply_resolved_artwork(&app, &state, &credentials, &game_id, title, ArtworkWrite::Everything)
        .await
}

/// The trailers and screenshots Steam's store shows for a game.
///
/// The detail page asks after it has painted, so this never delays the page;
/// a game without a Steam page, or an offline machine, answers with empty lists
/// rather than an error because the gallery is optional.
#[tauri::command]
async fn game_store_media(
    state: State<'_, AppState>,
    cache: State<'_, store_media::StoreMediaCache>,
    game_id: String,
) -> Result<store_media::StoreMedia, String> {
    // A game outside the library (a Store card) can still be a Steam app by id.
    let (title, app_id) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        match catalog.games.iter().find(|game| game.id == game_id) {
            Some(game) => (game.title.clone(), store_media::steam_app_id_of(game)),
            None => (String::new(), store_media::steam_app_id_of_id(&game_id)),
        }
    };
    Ok(store_media::fetch(&cache, &game_id, &title, app_id).await)
}

/// How many cards one call will try to fill. An import can bring in a library,
/// and each card is a lookup and up to four downloads; the caller is told what
/// is left so it can come back rather than being held for an unbounded run.
const MAX_ARTWORK_FILLS_PER_CALL: usize = 200;
/// Cards searched at once. Each runs a lookup and up to four concurrent
/// downloads, so a handful in flight keeps a big import quick without opening
/// hundreds of connections to the artwork hosts.
const MAX_CONCURRENT_ARTWORK_FILLS: usize = 4;

/// What the library hears while a batch is searched, so cards can show
/// "looking for artwork" and swap to the real image as each one lands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameArtworkProgressEvent {
    /// Games whose search has not finished yet. Empty on the last event.
    pending: Vec<String>,
    /// The game that just finished; `None` on the opening event.
    game_id: Option<String>,
    /// Whether that game's artwork was written.
    found: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtworkFillResult {
    filled: usize,
    /// Cards still without artwork once this call stopped. Non-zero means the
    /// ceiling was reached, not that anything failed.
    remaining: usize,
}

/// Find artwork for the games a runner profile imported that have none.
///
/// A game that arrived by being folded into a card the library already had is
/// deliberately not here: that card has its own artwork, its own play time and
/// its own history, and a runner import is not a reason to overwrite any of it.
/// This is only about the cards the import actually created, which arrive with
/// nothing to show at all.
///
/// Failing on one game is not failing: a title no source has art for is a
/// normal answer, and it must not stop the next card from getting its own.
#[tauri::command]
async fn fetch_runner_profile_artwork(
    app: AppHandle,
    state: State<'_, AppState>,
    credentials: State<'_, Arc<wallpaper_credentials::WallpaperCredentialsService>>,
    profile_id: String,
) -> Result<ArtworkFillResult, String> {
    let artless: Vec<(String, String)> = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        catalog
            .games
            .iter()
            .filter(|game| {
                matches!(
                    &game.launch_target,
                    LaunchTarget::Runner { profile_id: owner, .. } if owner == &profile_id
                )
            })
            // Nothing to show: no cover, no background, no wallpaper the user
            // picked. A card with any of those is one somebody already answered
            // for, by hand or by another import.
            .filter(|game| {
                game.cover_path.is_none()
                    && game.artwork_path.is_none()
                    && game.home_image_path.is_none()
            })
            .map(|game| (game.id.clone(), game.title.clone()))
            .collect()
    };
    let remaining = artless.len().saturating_sub(MAX_ARTWORK_FILLS_PER_CALL);
    let batch = artless
        .into_iter()
        .take(MAX_ARTWORK_FILLS_PER_CALL)
        .collect::<Vec<_>>();
    if batch.is_empty() {
        return Ok(ArtworkFillResult { filled: 0, remaining });
    }

    let emit_progress = |event: GameArtworkProgressEvent| {
        let _ = app.emit_to(MAIN_WINDOW_LABEL, GAME_ARTWORK_PROGRESS_EVENT, event);
    };
    let mut pending = batch
        .iter()
        .map(|(game_id, _)| game_id.clone())
        .collect::<Vec<_>>();
    emit_progress(GameArtworkProgressEvent {
        pending: pending.clone(),
        game_id: None,
        found: false,
    });

    let app_ref = &app;
    let state_ref = &*state;
    let credentials_ref = &**credentials;
    let mut results = futures_util::stream::iter(batch.into_iter().map(
        |(game_id, title)| async move {
            let found = apply_resolved_artwork(
                app_ref,
                state_ref,
                credentials_ref,
                &game_id,
                title,
                ArtworkWrite::Everything,
            )
            .await
            .is_ok();
            (game_id, found)
        },
    ))
    .buffer_unordered(MAX_CONCURRENT_ARTWORK_FILLS);

    let mut filled = 0;
    while let Some((game_id, found)) = results.next().await {
        if found {
            filled += 1;
        }
        pending.retain(|id| id != &game_id);
        emit_progress(GameArtworkProgressEvent {
            pending: pending.clone(),
            game_id: Some(game_id),
            found,
        });
    }
    Ok(ArtworkFillResult { filled, remaining })
}

/// Which of a game's artwork slots an artwork search may write.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ArtworkWrite {
    /// Every role, replacing whatever is there: the player asked for a reset,
    /// or the card has nothing worth keeping.
    Everything,
    /// Only these roles, and only while their slot is still empty when the
    /// result lands. The background top-up uses this so it can never replace
    /// art a store published or the player chose, even one chosen while the
    /// search was running.
    GapsOnly(Vec<game_artwork::ArtworkRole>),
}

impl ArtworkWrite {
    fn roles(&self) -> Vec<game_artwork::ArtworkRole> {
        match self {
            Self::Everything => game_artwork::ArtworkRole::all().to_vec(),
            Self::GapsOnly(roles) => roles.clone(),
        }
    }

    /// Whether `role` may be written into `game` as it is right now.
    fn allows(&self, role: game_artwork::ArtworkRole, game: &Game) -> bool {
        match self {
            Self::Everything => true,
            Self::GapsOnly(roles) => {
                roles.contains(&role) && artwork_backfill::missing_roles(game).contains(&role)
            }
        }
    }
}

/// Find artwork for one game and write it into its card.
///
/// Split out of the command so the same work can be done for a game the user
/// never asked about by name: a library import brings in cards with no artwork
/// at all, and filling them is the same four roles, the same trusted hosts and
/// the same cache. `write` narrows that to the empty slots for the launch-time
/// top-up.
async fn apply_resolved_artwork(
    app: &AppHandle,
    state: &AppState,
    credentials: &wallpaper_credentials::WallpaperCredentialsService,
    game_id: &str,
    title: String,
    write: ArtworkWrite,
) -> Result<ArtworkResetResponse, String> {
    let artwork = game_artwork::resolve(&title, credentials.steamgriddb_api_key().as_deref()).await;
    let wanted = write.roles();
    if wanted.iter().all(|role| artwork.for_role(*role).is_empty()) {
        return Err(format!("No artwork was found for \u{201c}{title}\u{201d}."));
    }

    let cache_dir = media_cache_dir(app).map_err(|error| error.to_string())?;
    fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let stem = cache_stem(game_id);
    // The roles are independent, so they download side by side: a slow host
    // costs one role's time, not the sum of all of them.
    let replaces = write == ArtworkWrite::Everything;
    let downloads = wanted.iter().copied().map(|role| {
        let cache_dir = &cache_dir;
        let stem = &stem;
        let candidates = artwork.for_role(role);
        async move {
            // Candidates are ordered best-first; the first one that actually
            // exists wins. A publisher who never uploaded a library hero is a
            // normal case, not an error.
            for url in candidates {
                if !game_artwork::is_trusted_artwork_url(url) {
                    continue;
                }
                let Ok(bytes) = download_artwork_bytes(url).await else {
                    continue;
                };
                let extension = if url
                    .split('?')
                    .next()
                    .unwrap_or(url)
                    .to_ascii_lowercase()
                    .ends_with(".png")
                {
                    "png"
                } else {
                    "jpg"
                };
                let prefix = match role {
                    game_artwork::ArtworkRole::Cover => "usercover",
                    game_artwork::ArtworkRole::Landscape => "landscape",
                    game_artwork::ArtworkRole::Background => "home",
                    game_artwork::ArtworkRole::Logo => "logo",
                };
                // A fresh filename each time, so the WebView repaints instead of
                // serving its cached copy of a stable path.
                // A top-up writes into an empty slot, and the player may fill it
                // while the search runs; a sweep of the prefix could delete the
                // file they just picked.
                if replaces {
                    remove_cached_artwork(cache_dir, &format!("{stem}-{prefix}-"));
                }
                let path =
                    cache_dir.join(format!("{stem}-{prefix}-{}.{extension}", cache_nonce()));
                if fs::write(&path, &bytes).is_ok() {
                    return Some((role, path));
                }
            }
            None
        }
    });
    let downloaded = futures_util::future::join_all(downloads)
        .await
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    if downloaded.is_empty() {
        return Err(format!(
            "The artwork for \u{201c}{title}\u{201d} could not be downloaded."
        ));
    }

    let mut replaced = Vec::new();
    {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        {
            let Some(game) = next_catalog
                .games
                .iter_mut()
                .find(|game| game.id == game_id)
            else {
                return Err("This game is no longer in your library.".to_string());
            };
            for (role, path) in downloaded {
                if !write.allows(role, game) {
                    let _ = fs::remove_file(&path);
                    continue;
                }
                match role {
                    game_artwork::ArtworkRole::Cover => {
                        game.cover_path = Some(path.clone());
                        game.cover_source_path = Some(path);
                    }
                    game_artwork::ArtworkRole::Landscape => {
                        game.landscape_image_path = Some(path);
                    }
                    game_artwork::ArtworkRole::Background => {
                        // The background also backs the hero, so a store's own
                        // low-resolution art stops winning the fallback chain.
                        game.home_image_path = Some(path.clone());
                        game.artwork_path = Some(path.clone());
                        game.artwork_source_path = Some(path);
                    }
                    game_artwork::ArtworkRole::Logo => {
                        // The field has been in the catalog since v7 with
                        // nothing ever written to it. This is what fills it.
                        game.logo_path = Some(path);
                    }
                }
                replaced.push(role.token().to_string());
            }
        }
        // A top-up whose every slot was filled meanwhile has nothing to save.
        if replaced.is_empty() {
            return Ok(ArtworkResetResponse { title, replaced });
        }
        persist_catalog(&next_catalog, &state.catalog_path).map_err(|error| error.to_string())?;
        let mut catalog = state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        *catalog = next_catalog;
    }

    Ok(ArtworkResetResponse { title, replaced })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtworkResetResponse {
    title: String,
    /// The roles actually replaced: `cover`, `landscape`, `background`.
    replaced: Vec<String>,
}

async fn download_artwork_bytes(url: &str) -> Result<Vec<u8>, String> {
    const MAX_ARTWORK_BYTES: usize = 16 * 1024 * 1024;
    // The shared artwork client carries the timeouts: this one used to have
    // none, so a stalled CDN held the whole fill for as long as it liked.
    let client = game_artwork::download_client()
        .ok_or_else(|| "The artwork download could not be started.".to_string())?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "The artwork could not be downloaded.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "The artwork server returned status {}.",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "The artwork download was interrupted.".to_string())?;
    if bytes.len() > MAX_ARTWORK_BYTES {
        return Err("The artwork file was too large to store.".to_string());
    }
    Ok(bytes.to_vec())
}

/// A filesystem-safe stem derived from an opaque game id.
fn cache_stem(game_id: &str) -> String {
    game_id
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

/// A monotonic-ish suffix so each cached artwork file has a unique path, which
/// forces the WebView to reload it instead of serving a stale cached copy.
fn cache_nonce() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0)
}

/// Best-effort removal of a game's prior cached artwork sharing `prefix`, so the
/// cache does not accumulate a copy per change.
fn remove_cached_artwork(cache_dir: &Path, prefix: &str) {
    if let Ok(entries) = fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(prefix))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// Remove a game from the library. The game's own files are never deleted; this
/// only drops the catalog record so its card and detail page disappear.
/// What removing a game did: the library, and whether the game will come
/// back because a games folder still holds it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoveGameResponse {
    #[serde(flatten)]
    library: LibraryState,
    returns_from_games_folder: bool,
}

#[tauri::command]
fn remove_game(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: String,
) -> Result<RemoveGameResponse, String> {
    let removed = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .games
        .iter()
        .find(|game| game.id == game_id)
        .cloned();
    let returns_from_games_folder = removed
        .as_ref()
        .is_some_and(|game| is_games_folder_card(&app, game));
    {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        if next_catalog
            .remove(&game_id)
            .map_err(|error| error.to_string())?
        {
            persist_catalog(&next_catalog, &state.catalog_path)
                .map_err(|error| error.to_string())?;
            let mut catalog = state
                .catalog
                .write()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            *catalog = next_catalog;
        }
    }
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    Ok(RemoveGameResponse {
        library: library_state(&app, &catalog),
        returns_from_games_folder,
    })
}

/// Hide a game from the library without forgetting it.
///
/// The catalog record stays whole — artwork, play time, launch configuration —
/// so unhiding restores the card exactly as it was. This is the reversible door;
/// `remove_game` is the other one.
#[tauri::command]
fn set_game_hidden(
    app: AppHandle,
    state: State<'_, AppState>,
    game_id: String,
    hidden: bool,
) -> Result<LibraryState, String> {
    {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        let Some(game) = next_catalog
            .games
            .iter_mut()
            .find(|game| game.id == game_id)
        else {
            return Err("This game is no longer in your library.".to_string());
        };
        game.hidden = hidden;
        persist_catalog(&next_catalog, &state.catalog_path).map_err(|error| error.to_string())?;
        let mut catalog = state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        *catalog = next_catalog;
    }
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    Ok(library_state(&app, &catalog))
}

/// Promote a chosen media asset to the game's home (Library) background art, so
/// the wallpaper picked on the detail page is the image the home screen paints.
/// The asset is copied into the artwork cache; the game's own files are never
/// touched.
#[tauri::command]
fn set_home_image(
    app: AppHandle,
    state: State<'_, AppState>,
    detail: State<'_, Arc<GameDetailService>>,
    media: State<'_, game_media::GameMediaService>,
    game_id: String,
    media_id: String,
    role: String,
) -> Result<(), String> {
    let asset = detail
        .media_asset(&game_id, &media_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "That image is no longer available.".to_string())?;
    let file = asset
        .local_file
        .ok_or_else(|| "That image has not been downloaded yet.".to_string())?;
    let source = media.media_root().join(&file);
    if !source.is_file() {
        return Err("That image could not be found on disk.".to_string());
    }
    // The chosen image fills one role: the home background, the portrait card
    // cover, the wide landscape card, or the wordmark drawn over the hero —
    // each stored independently. The wordmark being its own role is what lets
    // the other three prefer artwork with no title burned into it.
    let prefix = match role.as_str() {
        "cover" => "usercover",
        "landscape" => "landscape",
        "logo" => "logo",
        _ => "home",
    };
    // Copy the chosen asset into the artwork cache the WebView resolves against.
    let cache_dir = media_cache_dir(&app).map_err(|error| error.to_string())?;
    fs::create_dir_all(&cache_dir).map_err(|error| error.to_string())?;
    let extension = source
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("jpg");
    let stem = cache_stem(&game_id);
    // A fresh filename each time so the card repaints live instead of showing
    // the WebView's cached copy of a stable path (no restart needed).
    remove_cached_artwork(&cache_dir, &format!("{stem}-{prefix}-"));
    let dest = cache_dir.join(format!("{stem}-{prefix}-{}.{extension}", cache_nonce()));
    fs::copy(&source, &dest).map_err(|error| error.to_string())?;

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let mut next_catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .clone();
    {
        let Some(game) = next_catalog
            .games
            .iter_mut()
            .find(|game| game.id == game_id)
        else {
            return Err("This game is no longer in your library.".to_string());
        };
        match role.as_str() {
            "cover" => {
                game.cover_path = Some(dest.clone());
                game.cover_source_path = Some(dest);
            }
            "landscape" => {
                game.landscape_image_path = Some(dest);
            }
            "logo" => {
                game.logo_path = Some(dest);
            }
            _ => {
                game.home_image_path = Some(dest);
            }
        }
    }
    persist_catalog(&next_catalog, &state.catalog_path).map_err(|error| error.to_string())?;
    {
        let mut catalog = state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        *catalog = next_catalog;
    }
    Ok(())
}

/// Return only the connection metadata safe to show in the main WebView. The
/// Steam credential itself remains in the system keychain and is never part of
/// an IPC response.
#[tauri::command]
async fn get_steam_account_status() -> Result<steam_account::SteamAccountStatus, String> {
    let status = tauri::async_runtime::spawn_blocking(steam_account::account_status)
        .await
        .map_err(|error| format!("Steam account status did not finish: {error}"))?
        .map_err(|error| error.to_string())?;
    // The persona name decorates the report rather than being part of it: it
    // is fetched from Steam's public profile view, so a lookup that fails
    // still leaves the account id the frontend already knows how to show.
    Ok(steam_account::resolve_persona_name(status).await)
}

/// Open the same local-first Steam sign-in pattern used by desktop launchers:
/// a dedicated Steam-only WebView, then a direct local sync. There is no
/// Orivo server, callback URL, password collection, or token IPC channel.
///
/// Async on purpose: like the source sign-in window, `build()` must not run
/// on the main thread. A sync command executes there on Windows, and WebView2
/// window creation blocks until the very message pump that call occupies —
/// the app froze on `connecting` with a white window every time.
#[tauri::command]
async fn begin_steam_web_login(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(STEAM_AUTH_WINDOW_LABEL) {
        eprintln!("[steam] focusing existing sign-in window");
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|error| format!("Steam sign-in window could not be focused: {error}"))?;
        return Ok(());
    }

    let initial_url =
        Url::parse(STEAM_EXPLORE_URL).map_err(|_| "Steam sign-in URL is invalid".to_string())?;
    eprintln!("[steam] opening sign-in window: {initial_url}");
    let settled = Arc::new(AtomicBool::new(false));
    let settled_for_page_load = Arc::clone(&settled);
    let app_for_page_load = app.clone();

    // Steam Guard can embed HTTPS challenges outside Steam's own domains. The
    // sign-in WebView has no IPC capabilities and extraction stays pinned to
    // the exact Steam Store host below, so permitting HTTPS navigation keeps
    // the auth flow functional without granting the page any Orivo access.

    eprintln!("[steam] building sign-in window");
    // Must run before the sign-in webview exists: it is the one that ends up on
    // top of it.
    #[cfg(target_os = "android")]
    remember_android_main_webview();
    #[cfg(target_os = "android")]
    let settled_for_navigation = Arc::clone(&settled);
    #[cfg(target_os = "android")]
    let app_for_navigation = app.clone();
    let builder = WebviewWindowBuilder::new(
        &app,
        STEAM_AUTH_WINDOW_LABEL,
        WebviewUrl::External(initial_url),
    );
    // tao pins an iOS window to the screen origin with exactly the size
    // requested here and never resizes it: a 640x760 sign-in window sits
    // offset and clipped on the 402x874 iPhone screen. Without these hints
    // tao takes the whole screen bounds instead, and UIKit keeps that in
    // sync across rotation.
    #[cfg(not(target_os = "ios"))]
    let builder = builder
        .inner_size(640.0, 760.0)
        .min_inner_size(460.0, 580.0);
    let builder = builder
        .title("Connect Steam to Orivo")
    // The credential lives in Keychain instead. A non-persistent WebView
    // avoids leaving a browser session behind in Orivo's app data.
    .incognito(true)
    .on_navigation(move |url| {
        // The relay is never loaded: the login it carries is read here and the
        // navigation is denied, so the code stays inside the process.
        #[cfg(target_os = "android")]
        if let Some((steam_id, access_token)) = steam_account::web_login_from_relay_url(url) {
            eprintln!("[steam] relay navigation carried a web login");
            finish_steam_web_login(
                &app_for_navigation,
                Arc::clone(&settled_for_navigation),
                steam_id,
                access_token,
            );
            return false;
        }
        let allowed = is_allowed_steam_auth_navigation(url);
        eprintln!(
            "[steam] navigate {} -> {}",
            url.as_str(),
            if allowed { "allow" } else { "deny" }
        );
        allowed
    })
    .on_new_window(|_, _| NewWindowResponse::Deny)
    .on_page_load(move |window, payload| {
        eprintln!(
            "[steam] page load {:?}: {}",
            payload.event(),
            payload.url().as_str()
        );
        if payload.event() != PageLoadEvent::Finished
            || !is_steam_store_page(payload.url())
            || settled_for_page_load.load(Ordering::Acquire)
        {
            return;
        }
        let _ = attempt_steam_web_login(
            &app_for_page_load,
            &window,
            Arc::clone(&settled_for_page_load),
            false,
        );
    });

    #[cfg(target_os = "android")]
    let builder = builder.initialization_script(STEAM_ANDROID_RELAY_SCRIPT);

    let window = builder.build().map_err(|error| {
        eprintln!("[steam] window build failed: {error}");
        format!("Steam sign-in window could not open: {error}")
    })?;
    eprintln!("[steam] window built");

    *state
        .steam_auth_settled
        .lock()
        .map_err(|_| "Steam sign-in state is temporarily unavailable".to_string())? =
        Some(Arc::clone(&settled));
    eprintln!("[steam] settled slot stored");

    let settled_for_close = Arc::clone(&settled);
    let app_for_close = app.clone();
    #[cfg(target_os = "android")]
    let window_for_close = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::CloseRequested { .. }) {
            // Never call `close_login_window()` (i.e. `window.close()`) from
            // this arm: `close()` posts `WindowMessage::Close`, which the
            // runtime turns straight back into `CloseRequested` for this very
            // handler. The queue ping-pongs without ever waiting, the main
            // thread pegs a core inside the event loop, UIKit stops servicing
            // touch and the whole app looks frozen (it is — see the sample in
            // on_close_requested → this closure → close()). Not preventing the
            // event is all it takes: the runtime destroys the window itself
            // once the listeners returned, so the arm only owes the
            // platform-side cleanup.
            #[cfg(target_os = "android")]
            restore_android_main_webview();
            return;
        }
        if matches!(event, WindowEvent::Destroyed)
            && settled_for_close
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let _ =
                app_for_close.emit_to(MAIN_WINDOW_LABEL, STEAM_ACCOUNT_LOGIN_CANCELLED_EVENT, ());
        }
    });
    eprintln!("[steam] close handler attached");

    // On Windows, on_page_load may not fire reliably after post-login
    // redirects. Spawn a polling fallback that periodically checks the URL
    // and runs extraction scripts.
    {
        let settled_for_poll = Arc::clone(&settled);
        let app_for_poll = app.clone();
        let window_for_poll = window.clone();
        // This command is sync, so there is no Tokio runtime context here:
        // `tokio::spawn` would panic. Tauri's own runtime handle works from
        // any thread.
        tauri::async_runtime::spawn(async move {
            eprintln!("[steam] poll task started");
            let deadline = Instant::now() + SOURCE_CONNECT_TIMEOUT;
            let mut last_logged_url: Option<String> = None;
            loop {
                if settled_for_poll.load(Ordering::Acquire) {
                    break;
                }
                if Instant::now() >= deadline {
                    // A window nobody settles would leave the panel waiting on
                    // "connecting" forever: fail loudly and close it.
                    eprintln!("[steam] sign-in timed out; closing window");
                    if settled_for_poll
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                    {
                        close_login_window(&window_for_poll);
                        let _ = app_for_poll.emit_to(
                            MAIN_WINDOW_LABEL,
                            STEAM_ACCOUNT_LOGIN_FAILED_EVENT,
                            "Steam sign-in did not finish in time.".to_string(),
                        );
                    }
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                match window_for_poll.url() {
                    Ok(url) => {
                        if last_logged_url.as_deref() != Some(url.as_str()) {
                            eprintln!("[steam] poll url: {}", url.as_str());
                            last_logged_url = Some(url.as_str().to_string());
                        }
                        if is_steam_store_page(&url) {
                            eprintln!(
                                "[poll] Steam login poll detected store page: {}",
                                url.as_str()
                            );
                            let _ = attempt_steam_web_login(
                                &app_for_poll,
                                &window_for_poll,
                                Arc::clone(&settled_for_poll),
                                false,
                            );
                        }
                    }
                    Err(error) => {
                        if last_logged_url.as_deref() != Some("url-error") {
                            eprintln!("[steam] poll could not read url: {error}");
                            last_logged_url = Some("url-error".to_string());
                        }
                    }
                }
            }
        });
    }
    eprintln!("[steam] poll spawned");

    eprintln!("[steam] begin completed; sign-in window ready");
    Ok(())
}

/// Steam occasionally finishes authentication without another full page load.
/// The explicit confirmation lets the user re-check the current Store page
/// instead of waiting indefinitely when that happens.
#[tauri::command]
fn complete_steam_web_login(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let settled = state
        .steam_auth_settled
        .lock()
        .map_err(|_| "Steam sign-in state is temporarily unavailable".to_string())?
        .clone()
        .ok_or_else(|| "Open the Steam sign-in window first.".to_string())?;
    let window = app
        .get_webview_window(STEAM_AUTH_WINDOW_LABEL)
        .ok_or_else(|| "The Steam sign-in window is no longer open.".to_string())?;
    let url = window.url().map_err(|_| {
        "Steam sign-in could not be checked. Return to the Steam Store window.".to_string()
    })?;
    if !is_steam_store_page(&url) {
        return Err("Finish sign-in on the Steam Store page, then try again.".into());
    }
    attempt_steam_web_login(&app, &window, settled, true)
}

#[tauri::command]
fn cancel_steam_web_login(app: AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(STEAM_AUTH_WINDOW_LABEL) {
        window
            .close()
            .map_err(|error| format!("Steam sign-in window could not close: {error}"))?;
    }
    Ok(())
}

/// Persist a Steam web login and tell the main window how it went. Both the
/// eval callback and the Android relay navigation land here, so a login is
/// saved exactly once whichever channel reported it first.
fn save_steam_web_login(app: &AppHandle, steam_id: String, access_token: String) {
    match steam_account::save_web_login(steam_id.clone(), access_token) {
        Ok(()) => {
            // Close before emitting: on Android events reach whichever webview
            // is on screen, so the main one has to be back first.
            if let Some(window) = app.get_webview_window(STEAM_AUTH_WINDOW_LABEL) {
                close_login_window(&window);
            }
            let _ = app.emit_to(
                MAIN_WINDOW_LABEL,
                STEAM_ACCOUNT_CONNECTED_EVENT,
                steam_account::SteamAccountConnectedEvent { steam_id },
            );
        }
        Err(error) => {
            // `settled` stays true: reopening the poll would restart the eval
            // retries against a window that is already closing, and a failing
            // credential store fails again every time.
            if let Some(window) = app.get_webview_window(STEAM_AUTH_WINDOW_LABEL) {
                close_login_window(&window);
            }
            let _ = app.emit_to(
                MAIN_WINDOW_LABEL,
                STEAM_ACCOUNT_LOGIN_FAILED_EVENT,
                error.to_string(),
            );
        }
    }
}

#[cfg(target_os = "android")]
fn finish_steam_web_login(
    app: &AppHandle,
    settled: Arc<AtomicBool>,
    steam_id: String,
    access_token: String,
) {
    if settled
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    save_steam_web_login(app, steam_id, access_token);
}

fn attempt_steam_web_login(
    app: &AppHandle,
    window: &WebviewWindow,
    settled: Arc<AtomicBool>,
    notify_if_pending: bool,
) -> Result<(), String> {
    attempt_steam_web_login_inner(app, window, settled, notify_if_pending, 0)
}

fn attempt_steam_web_login_inner(
    app: &AppHandle,
    window: &WebviewWindow,
    settled: Arc<AtomicBool>,
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))] notify_if_pending: bool,
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))] attempt: u32,
) -> Result<(), String> {
    let app_for_callback = app.clone();
    #[cfg(target_os = "android")]
    let app_for_retry = app.clone();
    #[cfg(target_os = "android")]
    let login_window = window.clone();
    window
        .eval_with_callback(STEAM_LOGIN_EXTRACTION_SCRIPT, move |raw_result| {
            let Some((steam_id, access_token)) = steam_account::web_login_from_eval(&raw_result)
            else {
                // On mobile the WebView may not have finished rendering the
                // Steam Store page yet. Retry a few times before giving up.
                #[cfg(target_os = "android")]
                if !settled.load(Ordering::Acquire) && attempt < MOBILE_EVAL_MAX_RETRIES {
                    let app = app_for_retry.clone();
                    let window = login_window.clone();
                    let settled = Arc::clone(&settled);
                    let attempt = attempt + 1;
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(MOBILE_EVAL_RETRY_INTERVAL).await;
                        let _ =
                            attempt_steam_web_login_inner(&app, &window, settled, false, attempt);
                    });
                } else if notify_if_pending {
                    let _ = app_for_callback.emit_to(
                        MAIN_WINDOW_LABEL,
                        STEAM_ACCOUNT_LOGIN_PENDING_EVENT,
                        (),
                    );
                }
                return;
            };
            if settled
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return;
            }

            save_steam_web_login(&app_for_callback, steam_id, access_token);
        })
        .map_err(|_| "Steam sign-in could not be checked. Try again in the Steam window.".into())
}

#[tauri::command]
async fn connect_steam_with_api_key(
    steam_id: String,
    api_key: String,
) -> Result<steam_account::SteamAccountStatus, String> {
    steam_account::connect_api_key(steam_id, api_key)
        .await
        .map_err(|error| error.to_string())
}

/// Open the provider's auth URL in the system browser (Chrome on mobile).
/// Used on mobile where the WebView flow doesn't work reliably.
#[tauri::command]
fn open_auth_in_browser(provider: String) -> Result<(), String> {
    use store::UrlOpener;
    let url = match provider.as_str() {
        "steam" => "https://steamcommunity.com/dev/apikey".to_string(),
        "epic" => source_epic::login_url(),
        "gog" => source_gog::login_url(),
        "xbox" | "microsoft" | "microsoft-store" => source_microsoft::login_url(),
        _ => return Err("Unsupported provider".to_string()),
    };
    store::SystemUrlOpener.open(&url)
}

/// Accept a Steam ID + API key pasted by the user from Chrome (mobile flow).
#[tauri::command]
async fn submit_steam_mobile_auth(
    app: AppHandle,
    _state: State<'_, AppState>,
    steam_id: String,
    api_key: String,
) -> Result<steam_account::SteamAccountStatus, String> {
    let status = steam_account::connect_api_key(steam_id, api_key)
        .await
        .map_err(|error| error.to_string())?;
    let _ = app.emit_to(MAIN_WINDOW_LABEL, STEAM_ACCOUNT_CONNECTED_EVENT, ());
    Ok(status)
}

/// Accept an Epic authorization code pasted by the user from Chrome (mobile flow).
#[tauri::command]
async fn submit_epic_mobile_auth(
    app: AppHandle,
    code: String,
) -> Result<sources::SourceAccountStatus, String> {
    let credential = source_epic::connect(code)
        .await
        .map_err(|error| error.to_string())?;
    let account_label = credential.account_label().to_string();
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        SOURCE_ACCOUNT_CONNECTED_EVENT,
        sources::SourceAccountEvent {
            provider: "epic".to_string(),
            account_label,
        },
    );
    let provider = sources::SourceProvider::Epic;
    sources::status(provider).map_err(|error| error.to_string())
}

/// Accept a GOG auth code pasted by the user from Chrome (mobile flow).
#[tauri::command]
async fn submit_gog_mobile_auth(
    app: AppHandle,
    code: String,
) -> Result<sources::SourceAccountStatus, String> {
    let credential = source_gog::connect(code)
        .await
        .map_err(|error| error.to_string())?;
    let account_label = credential.account_label().to_string();
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        SOURCE_ACCOUNT_CONNECTED_EVENT,
        sources::SourceAccountEvent {
            provider: "gog".to_string(),
            account_label,
        },
    );
    let provider = sources::SourceProvider::Gog;
    sources::status(provider).map_err(|error| error.to_string())
}

/// Accept a Microsoft redirect URL pasted by the user from Chrome (mobile flow).
/// The URL fragment contains access_token, refresh_token, and expires_in.
#[tauri::command]
async fn submit_microsoft_mobile_auth(
    app: AppHandle,
    url: String,
    provider: String,
) -> Result<sources::SourceAccountStatus, String> {
    let token = source_microsoft::token_from_pasted_url(&url)
        .ok_or_else(|| "Could not parse tokens from the pasted URL.".to_string())?;
    let source_provider = match provider.as_str() {
        "xbox" => sources::SourceProvider::Xbox,
        "microsoft" | "microsoft-store" => sources::SourceProvider::MicrosoftStore,
        _ => return Err("Invalid Microsoft provider".to_string()),
    };
    let credential = source_microsoft::connect(token)
        .await
        .map_err(|error| error.to_string())?;
    let account_label = credential.account_label().to_string();
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        SOURCE_ACCOUNT_CONNECTED_EVENT,
        sources::SourceAccountEvent {
            provider: source_provider.token().to_string(),
            account_label,
        },
    );
    sources::status(source_provider).map_err(|error| error.to_string())
}

/// Pull all owned games directly from Steam, then join their AppIDs with the
/// local manifest scanner. The remote inventory remains useful without Steam
/// installed; only the joined records are marked as ready to launch.
#[tauri::command]
async fn sync_steam_account_library(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SteamAccountSyncResponse, String> {
    let owned_games = steam_account::fetch_owned_games()
        .await
        .map_err(|error| error.to_string())?;
    let metadata_app_ids = steam_games_needing_store_metadata(&state, &owned_games)?;
    // Public Store details and local manifest discovery do not depend on one
    // another. Running them in parallel avoids making the account modal wait
    // for the full sum of both operations.
    let metadata_request = fetch_steam_store_metadata_with_budget(metadata_app_ids);
    let discovery_request = scan_steam_in_worker();
    let (store_metadata, discovery) =
        futures_util::future::join(metadata_request, discovery_request).await;
    let discovery = discovery?;
    let prepared =
        prepare_steam_account_games_in_worker(app.clone(), owned_games, discovery, store_metadata)
            .await?;

    let mut imported_games = 0;
    let mut updated_games = 0;
    {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        for game in prepared.games {
            if next_catalog
                .upsert_steam(game)
                .map_err(|error| error.to_string())?
            {
                imported_games += 1;
            } else {
                updated_games += 1;
            }
        }
        if imported_games > 0 || updated_games > 0 {
            persist_catalog(&next_catalog, &state.catalog_path)
                .map_err(|error| error.to_string())?;
            let mut catalog = state
                .catalog
                .write()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            *catalog = next_catalog;
        }
    }

    Ok(SteamAccountSyncResponse {
        total_games: prepared.total_games,
        imported_games,
        updated_games,
        installed_games: prepared.installed_games,
    })
}

async fn fetch_steam_store_metadata_with_budget(
    app_ids: Vec<u32>,
) -> BTreeMap<u32, steam_account::SteamStoreGameMetadata> {
    match tokio::time::timeout(
        STEAM_STORE_METADATA_SYNC_BUDGET,
        steam_account::fetch_store_metadata(app_ids),
    )
    .await
    {
        Ok(metadata) => metadata,
        Err(_) => {
            eprintln!(
                "Steam Store metadata exceeded the {} second sync budget; continuing without it",
                STEAM_STORE_METADATA_SYNC_BUDGET.as_secs()
            );
            BTreeMap::new()
        }
    }
}

#[tauri::command]
async fn disconnect_steam_account() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(steam_account::disconnect)
        .await
        .map_err(|error| format!("Steam disconnect did not finish: {error}"))?
        .map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// Connected store accounts
// ---------------------------------------------------------------------------

/// The slot a `connect_source_account` call awaits. The sign-in window's own
/// callbacks fill it in; nothing but a presentation-safe status or a single
/// sentence ever lands here.
#[derive(Debug)]
struct SourceLoginSession {
    outcome: Mutex<Option<Result<sources::SourceAccountStatus, String>>>,
    settled: AtomicBool,
    /// At most one token exchange runs per sign-in. The page-load callback and
    /// the Windows polling fallback both see the redirect page and would
    /// otherwise race the *same* one-time code twice: Epic rejects the loser
    /// with a 400 that settled as "rejected the connection" while the winner's
    /// credential still landed in the keychain — a connection that worked
    /// reading as a failure until the next sync.
    exchange_started: AtomicBool,
}

impl SourceLoginSession {
    fn new() -> Self {
        Self {
            outcome: Mutex::new(None),
            settled: AtomicBool::new(false),
            exchange_started: AtomicBool::new(false),
        }
    }

    /// Claim the one allowed token exchange for this sign-in. The first caller
    /// wins; every later extraction of the same redirect is a duplicate.
    fn begin_exchange(&self) -> bool {
        !self.exchange_started.swap(true, Ordering::AcqRel)
    }

    /// Record the first outcome and ignore every later one. A page load, a
    /// navigation and the window's own close handler can all race to finish the
    /// same sign-in; only one of them may decide how it ended.
    fn settle(&self, outcome: Result<sources::SourceAccountStatus, String>) -> bool {
        if self
            .settled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        if let Ok(mut slot) = self.outcome.lock() {
            *slot = Some(outcome);
        }
        true
    }

    fn take(&self) -> Option<Result<sources::SourceAccountStatus, String>> {
        self.outcome.lock().ok()?.take()
    }
}

fn source_window_label(provider: sources::SourceProvider) -> String {
    // Xbox and Microsoft Store share a sign-in, so they share a window too.
    format!(
        "source-auth-{}",
        match provider.credential_namespace() {
            sources::CredentialNamespace::Epic => "epic",
            sources::CredentialNamespace::Gog => "gog",
            sources::CredentialNamespace::Microsoft => "microsoft",
            sources::CredentialNamespace::Ubisoft => "ubisoft",
            sources::CredentialNamespace::InstantGaming => "instant-gaming",
        }
    )
}

fn parse_source_provider(provider: &str) -> Result<sources::SourceProvider, String> {
    sources::SourceProvider::from_token(provider)
        .ok_or_else(|| "Orivo does not know that library source.".to_string())
}

/// Sign-in roams: a store can hand identity off to its own login host, and a
/// second factor can be served by a third party. The window is capability-free
/// and every credential is read only on that provider's own exact page, so
/// permitting HTTPS navigation keeps the flows working without granting the
/// page any access to Orivo.
fn is_allowed_source_auth_navigation(url: &Url) -> bool {
    url.scheme() == "https"
}

/// How a store's sign-in window answers a page asking to open another.
///
/// Signing in with Google, Apple or Facebook happens in a popup the store's own
/// page opens, so denying every one of them is why those buttons did nothing at
/// all — the window simply never appeared. A popup here belongs to the identity
/// provider, not to Orivo: capabilities are granted by window label and none is
/// granted to any label but `main`, so it can no more reach the app than the
/// page that opened it can. Anything that is not HTTPS still has no business
/// opening a window.
fn may_open_source_auth_window(url: &Url) -> bool {
    url.scheme() == "https"
}

fn source_auth_new_window<R: tauri::Runtime>(
    url: Url,
    _: NewWindowFeatures,
) -> NewWindowResponse<R> {
    if may_open_source_auth_window(&url) {
        NewWindowResponse::Allow
    } else {
        NewWindowResponse::Deny
    }
}

#[tauri::command]
async fn get_source_accounts() -> Result<Vec<sources::SourceAccountStatus>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        sources::SourceProvider::all()
            .into_iter()
            .map(|provider| {
                // A keychain that will not open is reported as "not connected"
                // rather than failing the whole list: the other five sources
                // are still perfectly usable.
                sources::status(provider).unwrap_or_else(|error| {
                    eprintln!(
                        "{} account status is unavailable: {error}",
                        provider.label()
                    );
                    sources::status_from_credential(provider, None)
                })
            })
            .collect()
    })
    .await
    .map_err(|error| format!("Library source status did not finish: {error}"))
}

/// Open a store's own sign-in window and resolve once the account is connected.
///
/// Token-style stores settle from the window's page-load callback; session-style
/// stores have no token to hand over, so this waits for the user to sign in and
/// then performs the first sync inside the window itself.
#[tauri::command]
async fn connect_source_account(
    provider: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<sources::SourceAccountStatus, String> {
    let provider = parse_source_provider(&provider)?;
    match provider.connect_style() {
        sources::ConnectStyle::Token => connect_token_source(provider, &app, &state).await,
        sources::ConnectStyle::Session => {
            let synced = session_sync(provider, &app, SOURCE_CONNECT_TIMEOUT, true).await;
            match synced {
                Ok(result) => {
                    let credential = sources::StoredSourceCredential::Session {
                        account_label: result.account_label.clone(),
                    };
                    sources::save_credential(provider, &credential)
                        .map_err(|error| error.to_string())?;
                    let response = import_source_library(&state, provider, result.library).await?;
                    close_source_window(&app, provider);
                    let _ = app.emit_to(
                        MAIN_WINDOW_LABEL,
                        SOURCE_ACCOUNT_CONNECTED_EVENT,
                        sources::SourceAccountEvent {
                            provider: provider.token().to_string(),
                            account_label: result.account_label,
                        },
                    );
                    let _ = app.emit_to(MAIN_WINDOW_LABEL, SOURCE_LIBRARY_SYNCED_EVENT, &response);
                    sources::status(provider).map_err(|error| error.to_string())
                }
                Err(error) => {
                    let message = error.to_string();
                    let _ = app.emit_to(
                        MAIN_WINDOW_LABEL,
                        SOURCE_ACCOUNT_LOGIN_FAILED_EVENT,
                        sources::SourceLoginFailedEvent {
                            provider: provider.token().to_string(),
                            message: message.clone(),
                        },
                    );
                    Err(message)
                }
            }
        }
    }
}

async fn connect_token_source(
    provider: sources::SourceProvider,
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<sources::SourceAccountStatus, String> {
    let label = source_window_label(provider);
    let session = Arc::new(SourceLoginSession::new());
    // A second click while a window is already open focuses it and joins the
    // sign-in in flight, instead of stacking another window on top of it.
    let existing = {
        let mut sessions = state
            .source_logins
            .lock()
            .map_err(|_| "The sign-in state is temporarily unavailable.".to_string())?;
        match app.get_webview_window(&label) {
            Some(window) => match sessions.get(&label).cloned() {
                Some(existing) => {
                    let _ = window.show().and_then(|_| window.set_focus());
                    Some(existing)
                }
                // A window with no sign-in behind it is a leftover: its
                // callbacks are gone, so nothing would ever settle. Replace it.
                None => {
                    let _ = window.close();
                    sessions.insert(label.clone(), Arc::clone(&session));
                    None
                }
            },
            None => {
                sessions.insert(label.clone(), Arc::clone(&session));
                None
            }
        }
    };
    if let Some(existing) = existing {
        return await_source_login(existing, provider).await;
    }

    let login_url = match provider {
        sources::SourceProvider::Epic => source_epic::login_url(),
        sources::SourceProvider::Gog => source_gog::login_url(),
        sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore => {
            source_microsoft::login_url()
        }
        other => return Err(sources::SourceError::Unsupported(other).to_string()),
    };
    let initial_url = Url::parse(&login_url)
        .map_err(|_| format!("The {} sign-in URL is invalid.", provider.label()))?;

    let session_for_navigation = Arc::clone(&session);
    let app_for_navigation = app.clone();
    let session_for_page_load = Arc::clone(&session);
    let app_for_page_load = app.clone();

    // Must run before the sign-in webview exists: it is the one that ends up on
    // top of it.
    #[cfg(target_os = "android")]
    remember_android_main_webview();

    let builder = WebviewWindowBuilder::new(app, label.clone(), WebviewUrl::External(initial_url));
    // Same as the Steam sign-in window: tao would pin this to the screen
    // origin at a fixed size instead of filling the screen, so the size
    // hints are desktop-only.
    #[cfg(not(target_os = "ios"))]
    let builder = builder
        .inner_size(640.0, 760.0)
        .min_inner_size(460.0, 580.0);
    let builder = builder
        .title(format!("Connect {} to Orivo", provider.label()))
        // A token-style sign-in leaves nothing behind: the credential belongs in
        // the keychain, not in a browser session inside Orivo's app data.
        .incognito(true)
        .on_navigation(move |url| {
            // The relay is never loaded: the code it carries is read here and the
            // navigation is denied, so it stays inside the process.
            #[cfg(target_os = "android")]
            if provider == sources::SourceProvider::Epic
                && let Some(code) = source_epic::authorization_code_from_relay_url(url)
            {
                eprintln!("[epic] relay navigation carried an authorization code");
                finish_epic_login(
                    &app_for_navigation,
                    Arc::clone(&session_for_navigation),
                    code,
                );
                return false;
            }
            // Same relay, same reason, for the Microsoft implicit flow: the
            // token is read here and the navigation is denied, so it never
            // reaches the main WebView.
            #[cfg(target_os = "android")]
            if matches!(
                provider,
                sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore
            ) && let Some(token) = source_microsoft::token_from_relay_url(url)
            {
                eprintln!("[microsoft] relay navigation carried a token");
                finish_microsoft_login(
                    &app_for_navigation,
                    provider,
                    Arc::clone(&session_for_navigation),
                    token,
                );
                return false;
            }
            // GOG returns its authorization code in the redirect URL itself, so it
            // is read here — no script ever runs inside the sign-in page.
            if provider == sources::SourceProvider::Gog
                && let Some(code) = source_gog::authorization_code_from_url(url)
            {
                finish_gog_login(
                    &app_for_navigation,
                    Arc::clone(&session_for_navigation),
                    code,
                );
            }
            is_allowed_source_auth_navigation(url)
        })
        .on_new_window(source_auth_new_window)
        .on_page_load(move |window, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let url = payload.url();
            match provider {
                sources::SourceProvider::Epic if source_epic::is_authorization_page(url) => {
                    extract_epic_login(
                        &app_for_page_load,
                        &window,
                        Arc::clone(&session_for_page_load),
                    );
                }
                sources::SourceProvider::Gog => {
                    if let Some(code) = source_gog::authorization_code_from_url(url) {
                        finish_gog_login(
                            &app_for_page_load,
                            Arc::clone(&session_for_page_load),
                            code,
                        );
                    }
                }
                sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore
                    if source_microsoft::is_redirect_page(url) =>
                {
                    extract_microsoft_login(
                        &app_for_page_load,
                        &window,
                        provider,
                        Arc::clone(&session_for_page_load),
                    );
                }
                _ => {}
            }
        });

    #[cfg(target_os = "android")]
    let builder = if provider == sources::SourceProvider::Epic {
        builder.initialization_script(source_epic::ANDROID_RELAY_SCRIPT)
    } else if matches!(
        provider,
        sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore
    ) {
        builder.initialization_script(source_microsoft::ANDROID_RELAY_SCRIPT)
    } else {
        builder
    };

    let window = builder.build().map_err(|error| {
        format!(
            "The {} sign-in window could not open: {error}",
            provider.label()
        )
    })?;

    let session_for_close = Arc::clone(&session);
    let app_for_close = app.clone();
    #[cfg(target_os = "android")]
    let window_for_close = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::CloseRequested { .. }) {
            // Same rule as the Steam sign-in window above: re-issuing the
            // close from inside `CloseRequested` loops the runtime's close
            // message forever and freezes the app.
            #[cfg(target_os = "android")]
            restore_android_main_webview();
            return;
        }
        if matches!(event, WindowEvent::Destroyed)
            && session_for_close.settle(Err(format!(
                "The {} sign-in window was closed before the account was connected.",
                provider.label()
            )))
        {
            let _ = app_for_close.emit_to(
                MAIN_WINDOW_LABEL,
                SOURCE_ACCOUNT_LOGIN_CANCELLED_EVENT,
                sources::SourceAccountEvent {
                    provider: provider.token().to_string(),
                    account_label: String::new(),
                },
            );
        }
    });

    // On Windows, on_page_load may not fire reliably after post-login
    // redirects. Spawn a polling fallback that periodically checks the URL
    // and runs extraction scripts.
    {
        let session_for_poll = Arc::clone(&session);
        let app_for_poll = app.clone();
        let window_for_poll = window.clone();
        let provider_for_poll = provider;
        tokio::spawn(async move {
            let deadline = Instant::now() + SOURCE_CONNECT_TIMEOUT;
            loop {
                if session_for_poll.settled.load(Ordering::Acquire) {
                    break;
                }
                if Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                if let Ok(url) = window_for_poll.url() {
                    match provider_for_poll {
                        sources::SourceProvider::Epic
                            if source_epic::is_authorization_page(&url) =>
                        {
                            eprintln!(
                                "[poll] Epic login poll detected auth page: {}",
                                url.as_str()
                            );
                            extract_epic_login(
                                &app_for_poll,
                                &window_for_poll,
                                Arc::clone(&session_for_poll),
                            );
                        }
                        sources::SourceProvider::Gog => {
                            if let Some(code) = source_gog::authorization_code_from_url(&url) {
                                eprintln!(
                                    "[poll] GOG login poll detected auth code: {}",
                                    url.as_str()
                                );
                                finish_gog_login(
                                    &app_for_poll,
                                    Arc::clone(&session_for_poll),
                                    code,
                                );
                            }
                        }
                        sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore
                            if source_microsoft::is_redirect_page(&url) =>
                        {
                            eprintln!(
                                "[poll] Microsoft login poll detected redirect: {}",
                                url.as_str()
                            );
                            extract_microsoft_login(
                                &app_for_poll,
                                &window_for_poll,
                                provider_for_poll,
                                Arc::clone(&session_for_poll),
                            );
                        }
                        _ => {}
                    }
                }
            }
        });
    }

    let outcome = await_source_login(session, provider).await;
    if let Ok(mut sessions) = state.source_logins.lock() {
        sessions.remove(&label);
    }
    outcome
}

/// Wait for the sign-in window to settle. The deadline exists so a window the
/// user walked away from cannot leave a command pending forever.
async fn await_source_login(
    session: Arc<SourceLoginSession>,
    provider: sources::SourceProvider,
) -> Result<sources::SourceAccountStatus, String> {
    let deadline = Instant::now() + SOURCE_CONNECT_TIMEOUT;
    loop {
        if let Some(outcome) = session.take() {
            return outcome;
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "The {} sign-in did not finish in time. Try connecting again.",
                provider.label()
            ));
        }
        tokio::time::sleep(SOURCE_POLL_INTERVAL).await;
    }
}

/// Exchange an Epic authorization code for a token, whichever channel read it.
#[cfg(target_os = "android")]
fn finish_epic_login(app: &AppHandle, session: Arc<SourceLoginSession>, code: String) {
    if session.settled.load(Ordering::Acquire) || !session.begin_exchange() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = source_epic::connect(code).await;
        let window = app.get_webview_window(&source_window_label(sources::SourceProvider::Epic));
        settle_token_login_optional(
            &app,
            sources::SourceProvider::Epic,
            session,
            window,
            outcome,
        );
    });
}

/// Exchange a Microsoft implicit-flow token for a credential, whichever
/// channel read it. Mirrors `finish_epic_login`: the relay hands over a value
/// already validated by `token_from_relay_url`, so this only has to run the
/// same exchange `extract_microsoft_login` runs for the eval path.
#[cfg(target_os = "android")]
fn finish_microsoft_login(
    app: &AppHandle,
    provider: sources::SourceProvider,
    session: Arc<SourceLoginSession>,
    token: source_microsoft::ImplicitToken,
) {
    if session.settled.load(Ordering::Acquire) || !session.begin_exchange() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = source_microsoft::connect(token).await;
        let window = app.get_webview_window(&source_window_label(provider));
        settle_token_login_optional(&app, provider, session, window, outcome);
    });
}

fn extract_epic_login(app: &AppHandle, window: &WebviewWindow, session: Arc<SourceLoginSession>) {
    let app = app.clone();
    let login_window = window.clone();
    extract_epic_login_with_retry(app, login_window, session, 0);
}

fn extract_epic_login_with_retry(
    app: AppHandle,
    login_window: WebviewWindow,
    session: Arc<SourceLoginSession>,
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))] attempt: u32,
) {
    if session.settled.load(Ordering::Acquire) {
        return;
    }
    let window_for_cb = login_window.clone();
    let _ = login_window.eval_with_callback(
        source_epic::AUTHORIZATION_EXTRACTION_SCRIPT,
        move |raw_result| {
            let Some(code) = source_epic::authorization_code_from_eval(&raw_result) else {
                // On mobile, the WebView may need extra time to render after a
                // redirect. Retry a few times before giving up.
                #[cfg(target_os = "android")]
                if !session.settled.load(Ordering::Acquire) && attempt < MOBILE_EVAL_MAX_RETRIES {
                    let app = app.clone();
                    let session = Arc::clone(&session);
                    let window = window_for_cb.clone();
                    let attempt = attempt + 1;
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(MOBILE_EVAL_RETRY_INTERVAL).await;
                        extract_epic_login_with_retry(app, window, session, attempt);
                    });
                }
                return;
            };
            let app = app.clone();
            let session = Arc::clone(&session);
            let login_window = window_for_cb.clone();
            if !session.begin_exchange() {
                return;
            }
            tauri::async_runtime::spawn(async move {
                let outcome = source_epic::connect(code).await;
                settle_token_login(
                    &app,
                    sources::SourceProvider::Epic,
                    session,
                    login_window,
                    outcome,
                );
            });
        },
    );
}

fn finish_gog_login(app: &AppHandle, session: Arc<SourceLoginSession>, code: String) {
    if session.settled.load(Ordering::Acquire) || !session.begin_exchange() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = source_gog::connect(code).await;
        let window = app.get_webview_window(&source_window_label(sources::SourceProvider::Gog));
        settle_token_login_optional(&app, sources::SourceProvider::Gog, session, window, outcome);
    });
}

fn extract_microsoft_login(
    app: &AppHandle,
    window: &WebviewWindow,
    provider: sources::SourceProvider,
    session: Arc<SourceLoginSession>,
) {
    let app = app.clone();
    let login_window = window.clone();
    let _ = window.eval_with_callback(source_microsoft::TOKEN_EXTRACTION_SCRIPT, move |raw| {
        let Some(token) = source_microsoft::token_from_eval(&raw) else {
            return;
        };
        if !session.begin_exchange() {
            return;
        }
        let app = app.clone();
        let session = Arc::clone(&session);
        let login_window = login_window.clone();
        tauri::async_runtime::spawn(async move {
            let outcome = source_microsoft::connect(token).await;
            settle_token_login(&app, provider, session, login_window, outcome);
        });
    });
}

fn settle_token_login(
    app: &AppHandle,
    provider: sources::SourceProvider,
    session: Arc<SourceLoginSession>,
    window: WebviewWindow,
    outcome: Result<sources::StoredSourceCredential, sources::SourceError>,
) {
    settle_token_login_optional(app, provider, session, Some(window), outcome);
}

fn settle_token_login_optional(
    app: &AppHandle,
    provider: sources::SourceProvider,
    session: Arc<SourceLoginSession>,
    window: Option<WebviewWindow>,
    outcome: Result<sources::StoredSourceCredential, sources::SourceError>,
) {
    match outcome {
        Ok(credential) => {
            let account_label = credential.account_label().to_string();
            let status = sources::status_from_credential(provider, Some(&credential));
            if session.settle(Ok(status)) {
                // Closing only happens once the credential is saved, so a
                // keychain failure leaves the window available for another
                // attempt. It comes before the event because on Android events
                // reach whichever webview is on screen.
                if let Some(window) = window {
                    close_login_window(&window);
                }
                let _ = app.emit_to(
                    MAIN_WINDOW_LABEL,
                    SOURCE_ACCOUNT_CONNECTED_EVENT,
                    sources::SourceAccountEvent {
                        provider: provider.token().to_string(),
                        account_label,
                    },
                );
            }
        }
        Err(error) => {
            let message = error.to_string();
            if session.settle(Err(message.clone())) {
                if let Some(window) = window {
                    close_login_window(&window);
                }
                let _ = app.emit_to(
                    MAIN_WINDOW_LABEL,
                    SOURCE_ACCOUNT_LOGIN_FAILED_EVENT,
                    sources::SourceLoginFailedEvent {
                        provider: provider.token().to_string(),
                        message,
                    },
                );
            }
        }
    }
}

#[tauri::command]
fn cancel_source_login(provider: String, app: AppHandle) -> Result<(), String> {
    let provider = parse_source_provider(&provider)?;
    close_source_window(&app, provider);
    Ok(())
}

fn close_source_window(app: &AppHandle, provider: sources::SourceProvider) {
    if let Some(window) = app.get_webview_window(&source_window_label(provider)) {
        close_login_window(&window);
    }
}

/// Closing a sign-in window is two steps on Android: the window itself, then
/// the content view it took over.
fn close_login_window(window: &WebviewWindow) {
    let _ = window.close();
    #[cfg(target_os = "android")]
    restore_android_main_webview();
}

/// Pull one connected store's library and fold it into the catalog.
#[tauri::command]
async fn sync_source_library(
    provider: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<sources::SourceSyncResponse, String> {
    let provider = parse_source_provider(&provider)?;
    // Being connected is checked before any window opens, so a re-sync of a
    // disconnected store says so instead of asking the user to sign in again.
    sources::require_credential(provider).map_err(|error| error.to_string())?;

    let library = match provider {
        sources::SourceProvider::Epic => source_epic::fetch_library().await,
        sources::SourceProvider::Gog => source_gog::fetch_library().await,
        sources::SourceProvider::Xbox | sources::SourceProvider::MicrosoftStore => {
            source_microsoft::fetch_library(provider).await
        }
        sources::SourceProvider::Ubisoft | sources::SourceProvider::InstantGaming => {
            let result = session_sync(provider, &app, SOURCE_RESYNC_TIMEOUT, false).await;
            match result {
                Ok(result) => {
                    close_source_window(&app, provider);
                    Ok(result.library)
                }
                Err(error) => Err(error),
            }
        }
    }
    .map_err(|error| error.to_string())?;

    let response = import_source_library(&state, provider, library).await?;
    let _ = app.emit_to(MAIN_WINDOW_LABEL, SOURCE_LIBRARY_SYNCED_EVENT, &response);
    Ok(response)
}

/// Drive a session-style sync inside the store's own signed-in window.
///
/// The window is opened if it is not already there, then polled: while the user
/// is still signing in the script answers `signed-out`, which is a reason to
/// keep waiting rather than to fail.
async fn session_sync(
    provider: sources::SourceProvider,
    app: &AppHandle,
    timeout: Duration,
    wait_for_sign_in: bool,
) -> Result<sources::SessionSyncResult, sources::SourceError> {
    let (library_url, start_script, is_library_page): (&str, &str, fn(&Url) -> bool) =
        match provider {
            sources::SourceProvider::Ubisoft => (
                source_ubisoft::LIBRARY_URL,
                source_ubisoft::SYNC_START_SCRIPT,
                source_ubisoft::is_library_page,
            ),
            sources::SourceProvider::InstantGaming => (
                source_instant_gaming::LIBRARY_URL,
                source_instant_gaming::SYNC_START_SCRIPT,
                source_instant_gaming::is_library_page,
            ),
            other => return Err(sources::SourceError::Unsupported(other)),
        };

    let label = source_window_label(provider);
    let window = match app.get_webview_window(&label) {
        Some(window) => {
            eprintln!("[{}] focusing existing sign-in window", provider.token());
            let _ = window.show().and_then(|_| window.set_focus());
            window
        }
        None => {
            eprintln!(
                "[{}] opening sign-in window: {library_url}",
                provider.token()
            );
            let url =
                Url::parse(library_url).map_err(|_| sources::SourceError::Unsupported(provider))?;
            let builder = WebviewWindowBuilder::new(app, label.clone(), WebviewUrl::External(url));
            // Desktop-only size hints — see the Steam sign-in window: on iOS
            // they would leave the window offset and clipped instead of
            // filling the screen.
            #[cfg(not(target_os = "ios"))]
            let builder = builder
                .inner_size(900.0, 820.0)
                .min_inner_size(560.0, 620.0);
            let built = builder
                .title(format!("Connect {} to Orivo", provider.label()))
                // Deliberately *not* incognito: this store has no token to
                // keep, so its own signed-in session is the connection. It
                // lives in Orivo's WebView data store and is cleared when the
                // source is disconnected.
                .on_navigation(is_allowed_source_auth_navigation)
                .on_new_window(source_auth_new_window)
                .build();
            match built {
                Ok(window) => window,
                Err(error) => {
                    eprintln!(
                        "[{}] sign-in window build failed: {error}",
                        provider.token()
                    );
                    return Err(sources::SourceError::Network(provider));
                }
            }
        }
    };

    let deadline = Instant::now() + timeout;
    let mut last_settled = None;
    let mut failures = 0;
    while Instant::now() < deadline {
        if app.get_webview_window(&label).is_none() {
            return Err(last_settled.unwrap_or(sources::SourceError::NotConnected(provider)));
        }
        // Only run the sync on the store's own page. During sign-in the window
        // is on an identity host, where the script has nothing to read.
        if window.url().is_ok_and(|url| is_library_page(&url)) {
            let started = eval_string(&window, start_script, SOURCE_EVAL_TIMEOUT).await;
            if started.is_some() {
                let settle_deadline = Instant::now() + SOURCE_SESSION_SCRIPT_TIMEOUT;
                while Instant::now() < settle_deadline {
                    tokio::time::sleep(SOURCE_POLL_INTERVAL).await;
                    let Some(raw) =
                        eval_string(&window, sources::SESSION_POLL_SCRIPT, SOURCE_EVAL_TIMEOUT)
                            .await
                    else {
                        continue;
                    };
                    let result = sources::session_result_from_eval(provider, &raw);
                    match result.state {
                        sources::SessionSyncState::Ready => return Ok(result),
                        sources::SessionSyncState::Idle | sources::SessionSyncState::Pending => {
                            continue;
                        }
                        // The store answered in a shape this build cannot read.
                        // Waiting out the deadline would only make Orivo look
                        // stuck; say so now so the user can act on it.
                        sources::SessionSyncState::Unsupported => {
                            // The store's page moved. What was tried is the
                            // whole diagnosis, and the message on screen has no
                            // room for it, so it goes to the log.
                            eprintln!(
                                "[{}] no order history found: {raw}",
                                provider.token()
                            );
                            return Err(sources::SourceError::UnexpectedResponse(provider));
                        }
                        // Not signed in yet. While connecting that is the
                        // normal state, so keep the window open and retry; on a
                        // re-sync it means the session lapsed, and pretending
                        // otherwise would just spin behind a spinner.
                        sources::SessionSyncState::SignedOut if !wait_for_sign_in => {
                            eprintln!("[{}] session expired on re-sync", provider.token());
                            return Err(sources::SourceError::SessionExpired(provider));
                        }
                        state => {
                            if state == sources::SessionSyncState::Failed {
                                failures += 1;
                                eprintln!(
                                    "[{}] session sync failed ({failures}): {raw}",
                                    provider.token()
                                );
                            } else {
                                eprintln!("[{}] session settled: {state:?}", provider.token());
                            }
                            last_settled = sources::session_error(provider, state);
                            break;
                        }
                    }
                }
            }
        }
        // A re-sync that fails repeatedly is not going to succeed by being
        // asked again for another minute. During first sign-in the window must
        // stay open for the full connect timeout: a failed probe while the
        // user is still typing (or a stale session mid-write) is not grounds
        // to close the form after three quick retries.
        if failures >= MAX_SOURCE_SESSION_FAILURES && !wait_for_sign_in {
            let error = last_settled.unwrap_or(sources::SourceError::Network(provider));
            eprintln!("[{}] session sync giving up: {error}", provider.token());
            return Err(error);
        }
        tokio::time::sleep(SOURCE_SESSION_RETRY_INTERVAL).await;
    }

    let error = last_settled.unwrap_or(sources::SourceError::SessionExpired(provider));
    eprintln!("[{}] session sync deadline: {error}", provider.token());
    Err(error)
}

/// Evaluate one expression in a window and return its result. `eval_with_callback`
/// is callback-shaped, so the value is parked in a slot the caller polls; the
/// timeout keeps a page that never answers from stalling a sync.
async fn eval_string(window: &WebviewWindow, script: &str, timeout: Duration) -> Option<String> {
    let slot = Arc::new(Mutex::new(None::<String>));
    let sink = Arc::clone(&slot);
    window
        .eval_with_callback(script, move |result| {
            if let Ok(mut sink) = sink.lock() {
                *sink = Some(result);
            }
        })
        .ok()?;

    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(mut slot) = slot.lock()
            && let Some(value) = slot.take()
        {
            return Some(value);
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(SOURCE_EVAL_POLL_INTERVAL).await;
    }
}

/// Fold a connector's normalised library into the catalog through the single
/// catalog write path, exactly as a Steam sync does.
async fn import_source_library(
    state: &State<'_, AppState>,
    provider: sources::SourceProvider,
    mut library: sources::SourceLibrary,
) -> Result<sources::SourceSyncResponse, String> {
    fill_missing_source_artwork(&mut library).await;
    let total_games = library.games.len() as u32;
    let mut skipped_games = library.skipped;
    let mut imported_games = 0;
    let mut updated_games = 0;
    {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        for game in library.games {
            let record = source_library_game_to_catalog_game(provider, game);
            match next_catalog.upsert_source(record) {
                Ok(true) => imported_games += 1,
                Ok(false) => updated_games += 1,
                // One rejected record is a dropped game, never a failed sync.
                Err(error) => {
                    eprintln!("{} game was not imported: {error}", provider.label());
                    skipped_games = skipped_games.saturating_add(1);
                }
            }
        }
        if imported_games > 0 || updated_games > 0 {
            persist_catalog(&next_catalog, &state.catalog_path)
                .map_err(|error| error.to_string())?;
            let mut catalog = state
                .catalog
                .write()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            *catalog = next_catalog;
        }
    }

    Ok(sources::SourceSyncResponse {
        provider: provider.token().to_string(),
        label: provider.label().to_string(),
        total_games,
        imported_games,
        updated_games,
        skipped_games,
    })
}

/// Give a synced game real artwork when its own store published none.
///
/// Xbox and the Microsoft Store are the clear case: their title history returns
/// one small square image, or nothing, so those games arrived with no cover at
/// all. Resolving the title against Steam's public store yields the same three
/// CDN URLs an imported Steam game already uses — nothing is downloaded here.
///
/// It is bounded on purpose. A large library must not make a sync wait on one
/// lookup per game, and anything the budget does not reach is simply picked up
/// by the next sync, because only games that found artwork stop being missing.
async fn fill_missing_source_artwork(library: &mut sources::SourceLibrary) {
    let pending = library
        .games
        .iter()
        .enumerate()
        .filter(|(_, game)| game.cover_url.is_none() || game.landscape_url.is_none())
        .map(|(index, game)| (index, game.title.clone()))
        .take(MAX_SOURCE_ARTWORK_LOOKUPS)
        .collect::<Vec<_>>();
    if pending.is_empty() {
        return;
    }

    let lookups =
        futures_util::stream::iter(pending.into_iter().map(|(index, title)| async move {
            game_artwork::resolve_steam_only(&title)
                .await
                .map(|artwork| (index, artwork))
        }))
        .buffer_unordered(MAX_CONCURRENT_SOURCE_ARTWORK_LOOKUPS)
        .filter_map(|result| async move { result })
        .collect::<Vec<_>>();

    let resolved = match tokio::time::timeout(SOURCE_ARTWORK_BUDGET, lookups).await {
        Ok(resolved) => resolved,
        Err(_) => {
            eprintln!(
                "Artwork lookup exceeded the {} second sync budget; the next sync continues it",
                SOURCE_ARTWORK_BUDGET.as_secs()
            );
            Vec::new()
        }
    };

    for (index, artwork) in resolved {
        let Some(game) = library.games.get_mut(index) else {
            continue;
        };
        // Never overwrite art the store itself provided; only fill the gaps.
        if game.cover_url.is_none() {
            game.cover_url = artwork.cover.first().cloned();
        }
        if game.landscape_url.is_none() {
            game.landscape_url = artwork.landscape.first().cloned();
        }
        if game.hero_url.is_none() {
            game.hero_url = artwork.background.first().cloned();
        }
    }
}

fn source_library_game_to_catalog_game(
    provider: sources::SourceProvider,
    game: sources::SourceLibraryGame,
) -> Game {
    let mut extra = BTreeMap::new();
    for (key, value) in [
        (catalog::SOURCE_COVER_URL_KEY, game.cover_url),
        (catalog::SOURCE_HERO_URL_KEY, game.hero_url),
        (catalog::SOURCE_LANDSCAPE_URL_KEY, game.landscape_url),
        (catalog::SOURCE_GENRE_KEY, game.genre),
        (catalog::SOURCE_DEVELOPER_KEY, game.developer.clone()),
        (catalog::SOURCE_LOGO_URL_KEY, game.logo_url),
    ] {
        if let Some(value) = value {
            extra.insert(key.to_string(), serde_json::Value::String(value));
        }
    }
    if let Some(native_mac) = game.native_mac {
        extra.insert(
            catalog::SOURCE_NATIVE_MAC_KEY.to_string(),
            serde_json::Value::Bool(native_mac),
        );
    }
    // An empty list is the connector saying nothing, so nothing is written:
    // the key's absence is what the reader treats as "unknown".
    if !game.platforms.is_empty() {
        extra.insert(
            catalog::SOURCE_PLATFORMS_KEY.to_string(),
            serde_json::Value::Array(
                game.platforms
                    .iter()
                    .map(|platform| serde_json::Value::String(platform.token().to_owned()))
                    .collect(),
            ),
        );
    }
    // A download in flight is recorded so the library can paint its progress
    // without re-reading the store client for every tile. It is refreshed on
    // every sync, and the dedicated progress command is what a detail page
    // polls while the bar is moving.
    if let Some(install) = game.install.as_ref().filter(|install| install.installing) {
        extra.insert(
            catalog::SOURCE_INSTALLING_KEY.to_string(),
            serde_json::Value::Bool(true),
        );
        extra.insert(
            catalog::SOURCE_INSTALL_PERCENT_KEY.to_string(),
            serde_json::Value::Number(install.percent.into()),
        );
    }
    // Recorded as a flag, never as a path: a connected-source record is
    // forbidden from carrying a filesystem location, and a half-downloaded
    // directory must not make a game look ready to launch either way.
    if game
        .install
        .as_ref()
        .is_some_and(|install| install.installed)
    {
        extra.insert(
            catalog::SOURCE_INSTALLED_KEY.to_string(),
            serde_json::Value::Bool(true),
        );
    }

    Game {
        id: format!("{}:{}", provider.token(), game.source_id),
        title: game.title,
        executable_path: None,
        source: provider.catalog_source(),
        source_id: Some(game.source_id),
        alternate_launch_targets: Vec::new(),
        launch_target: LaunchTarget::Provider {
            provider: provider.token().to_string(),
            app_ref: game.launch_ref,
        },
        installation_path: None,
        working_directory: None,
        arguments: Vec::new(),
        description: game.description,
        // Kept for the catalog shape and for search, which still reads
        // `metadata`. The hero no longer does: the studio has its own
        // `developer` key, written just above, because this field is a mixed
        // bag — Steam fills it with install state, Wine with the runner name.
        metadata: game.developer,
        artwork_path: None,
        artwork_source_path: None,
        cover_path: None,
        cover_source_path: None,
        home_image_path: None,
        landscape_image_path: None,
        logo_path: None,
        hidden: false,
        hero_video_path: None,
        last_played_at: game.last_played_at,
        play_time_seconds: game.play_time_seconds,
        extra,
    }
}

/// Sign a store out. Games already imported stay in the library unless the user
/// explicitly asks to forget them, which mirrors how disconnecting Steam works.
#[tauri::command]
async fn disconnect_source_account(
    provider: String,
    forget_games: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<u32, String> {
    let provider = parse_source_provider(&provider)?;
    close_source_window(&app, provider);
    tauri::async_runtime::spawn_blocking(move || sources::disconnect(provider))
        .await
        .map_err(|error| format!("The disconnect did not finish: {error}"))?
        .map_err(|error| error.to_string())?;

    if !forget_games {
        return Ok(0);
    }
    let removed = {
        let _mutation = state
            .catalog_mutation
            .lock()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut next_catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .clone();
        let removed = next_catalog.remove_source_games(provider.catalog_source());
        if removed > 0 {
            persist_catalog(&next_catalog, &state.catalog_path)
                .map_err(|error| error.to_string())?;
            let mut catalog = state
                .catalog
                .write()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            *catalog = next_catalog;
        }
        removed
    };
    Ok(removed as u32)
}

/// `seconds` since the Unix epoch as an RFC 3339 UTC timestamp.
///
/// The Library's Activity shelves parse `lastPlayedAt` with `Date.parse`
/// (`lastPlayedTime` in `library-browse.ts`), which reads exactly this form.
/// Written by hand because the host carries no calendar crate for one format;
/// the day count is Howard Hinnant's `civil_from_days`.
fn rfc3339_utc(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

fn now_rfc3339() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    rfc3339_utc(seconds)
}

/// The seconds a finished session adds to a game's play time, or none when it
/// was too short to be a session at all (see `MIN_RECORDED_SESSION`).
fn countable_session_seconds(elapsed: Duration) -> Option<u64> {
    (elapsed >= MIN_RECORDED_SESSION).then(|| elapsed.as_secs())
}

/// Stamp one game as played at `played_at` and, when a session ended, add its
/// length to the play time. Reports whether the game was found.
fn apply_play_record(
    catalog: &mut Catalog,
    game_id: &str,
    played_at: &str,
    session_seconds: Option<u64>,
) -> bool {
    let Some(game) = catalog.games.iter_mut().find(|game| game.id == game_id) else {
        return false;
    };
    game.last_played_at = Some(played_at.to_string());
    if let Some(seconds) = session_seconds {
        game.play_time_seconds = game.play_time_seconds.saturating_add(seconds);
    }
    true
}

/// Persist a play record the way every other catalog edit is: under the
/// mutation lock, on a clone, swapped in only once it is on disk. Then tell the
/// WebView, which is what makes the shelves move without a restart.
///
/// Best effort on purpose: a game that has already started must never fail
/// because its bookkeeping could not be written.
fn record_play(app: &AppHandle, game_id: &str, session_seconds: Option<u64>) {
    let state = app.state::<AppState>();
    let Ok(_mutation) = state.catalog_mutation.lock() else {
        return;
    };
    let Ok(mut next) = state.catalog.read().map(|catalog| catalog.clone()) else {
        return;
    };
    if !apply_play_record(&mut next, game_id, &now_rfc3339(), session_seconds) {
        return;
    }
    if persist_catalog(&next, &state.catalog_path).is_err() {
        return;
    }
    if let Ok(mut catalog) = state.catalog.write() {
        *catalog = next;
    }
    let _ = app.emit_to(MAIN_WINDOW_LABEL, GAME_PLAY_RECORDED_EVENT, ());
}

/// A game Orivo started has just been handed over: it was played now. Where
/// Orivo does not own the process (Steam, Epic, streaming, an Android intent)
/// this is all that is known, and no play time is invented.
fn record_launch(app: &AppHandle, game_id: &str) {
    record_play(app, game_id, None);
}

/// A process Orivo owns has just ended: add the time it ran.
fn record_session(app: &AppHandle, game_id: &str, started: Instant) {
    let Some(seconds) = countable_session_seconds(started.elapsed()) else {
        return;
    };
    record_play(app, game_id, Some(seconds));
}

/// Wait for a game process Orivo started and record how long it ran. This also
/// reaps it, so a direct launch no longer leaves a zombie behind.
fn watch_game_session(
    app: AppHandle,
    game_id: String,
    mut child: launcher::GameProcess,
) {
    let started = Instant::now();
    thread::spawn(move || {
        let _ = child.wait();
        record_session(&app, &game_id, started);
    });
}

fn monitor_wine_startup(
    app: AppHandle,
    game_id: String,
    graphics_label: &'static str,
    mut child: std::process::Child,
) {
    let started = Instant::now();
    thread::spawn(move || {
        let deadline = started + WINE_EARLY_EXIT_WINDOW;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => {
                    let _ = app.emit_to(
            MAIN_WINDOW_LABEL,
                        WINE_LAUNCH_STATUS_EVENT,
                        WineLaunchStatusEvent {
                            game_id,
                            phase: "failed",
                            message: "The game closed before it finished starting. Try again in compatibility mode."
                                .into(),
                        },
                    );
                    return;
                }
                Err(_) => {
                    let _ = app.emit_to(
            MAIN_WINDOW_LABEL,
                        WINE_LAUNCH_STATUS_EVENT,
                        WineLaunchStatusEvent {
                            game_id,
                            phase: "failed",
                            message: "Orivo couldn't tell whether the game started. Try again in compatibility mode."
                                .into(),
                        },
                    );
                    return;
                }
                Ok(None) if Instant::now() >= deadline => {
                    let _ = app.emit_to(
                        MAIN_WINDOW_LABEL,
                        WINE_LAUNCH_STATUS_EVENT,
                        WineLaunchStatusEvent {
                            game_id: game_id.clone(),
                            phase: "started",
                            // Plain words: which translation layer and which
                            // renderer run the game is not the player's
                            // business (`graphics_label` is kept for logs).
                            message: "Running".into(),
                        },
                    );
                    eprintln!("[wine] {game_id} running with {graphics_label}");
                    // Reap the direct Wine process once it exits, but do not
                    // turn a normal end-of-session into a launch failure; say
                    // that it ended, so the "running" line goes away.
                    let _ = child.wait();
                    record_session(&app, &game_id, started);
                    let _ = app.emit_to(
                        MAIN_WINDOW_LABEL,
                        WINE_LAUNCH_STATUS_EVENT,
                        WineLaunchStatusEvent {
                            game_id,
                            phase: "ended",
                            message: String::new(),
                        },
                    );
                    return;
                }
                Ok(None) => thread::sleep(Duration::from_millis(75)),
            }
        }
    });
}

/// Start a game, and remember that it was started.
///
/// `launch_game_inner` has many branches and early returns, and every `Ok` it
/// gives back is a game that was handed over: the install-on-phone choice
/// answers with an error, and installs have their own commands. Recording here,
/// once, keeps a new branch from forgetting to.
#[tauri::command]
async fn launch_game(
    app: AppHandle,
    game_id: String,
    launch_option: Option<String>,
    state: State<'_, AppState>,
    runners: State<'_, Arc<runner_commands::ThirdPartyRunnerService>>,
) -> Result<LaunchResult, String> {
    let result =
        launch_game_inner(app.clone(), game_id.clone(), launch_option, state, runners).await;
    if result.is_ok() {
        record_launch(&app, &game_id);
    }
    result
}

async fn launch_game_inner(
    app: AppHandle,
    game_id: String,
    // Which of the game's own ways of starting to use, as offered by its view.
    // Absent means the card's own, which is every game with only one.
    mut launch_option: Option<String>,
    state: State<'_, AppState>,
    runners: State<'_, Arc<runner_commands::ThirdPartyRunnerService>>,
) -> Result<LaunchResult, String> {
    // A game moved since the last look is looked for now, before Play would
    // end on a path that is not there. The search reads the disk, so it runs
    // off the command executor.
    if starts_a_missing_program(&state, &game_id, launch_option.as_deref()) {
        let finder = app.clone();
        let id = game_id.clone();
        let (relocation, _) = tauri::async_runtime::spawn_blocking(move || {
            let places = game_folder_paths(&finder);
            match finder.try_state::<AppState>() {
                Some(state) => relocate_moved_cards(&state, &places, Some(&id)),
                None => Default::default(),
            }
        })
        .await
        .unwrap_or_default();
        if relocation.relocated.is_empty() {
            return Err(launcher::MOVED_GAME_MESSAGE.into());
        }
    }
    let mut stream_or_download: Option<String> = None;
    let (game, mut wine_launch, winlator_launch, console_launch, runner_launch) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let mut game = catalog
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .ok_or_else(|| {
                "This is a visual showcase. Import a local game to launch it.".to_string()
            })?;
        // A stream from the player's PC and the download to this phone are
        // offered beside a card's own targets rather than among them, so they
        // are answered before the substitution below would refuse them.
        // On an iPhone the card's own target starts nothing, so a card whose
        // iPhone version opened before is that version, asked for or not.
        let ios_version = cfg!(target_os = "ios") && ios_app::remembered(&game.id).is_some();
        if launch_option.as_deref() == Some(ios_app::PLAY_OPTION)
            || (launch_option.is_none() && ios_version)
        {
            stream_or_download = Some(ios_app::PLAY_OPTION.into());
            launch_option = None;
        }
        if matches!(
            launch_option.as_deref(),
            Some(moonlight_android::STREAM_OPTION) | Some(moonlight_android::INSTALL_ON_PHONE_OPTION)
        ) {
            stream_or_download = launch_option.clone();
            launch_option = None;
        }
        // The choice is substituted here, once, so every branch below reads the
        // launch the player asked for exactly as it reads a card's only one.
        // The handle is resolved against this game's own list and nothing else,
        // so it can only ever name a way of starting *this* game.
        if let Some(option) = launch_option.as_deref() {
            game.launch_target = launch_target_for_option(&game, option).ok_or_else(|| {
                "That way of starting this game is no longer available.".to_string()
            })?;
        }
        let game = game;
        let wine_launch = match &game.launch_target {
            LaunchTarget::Runner {
                runner_id,
                profile_id,
                game_ref,
            } if is_wine_runner_id(runner_id) => {
                let profile = catalog.wine_profile(profile_id).cloned().ok_or_else(|| {
                    "This Wine profile is no longer available. Review its setup and try again."
                        .to_string()
                })?;
                let inventory = catalog
                    .wine_inventory_entry(profile_id, game_ref)
                    .cloned()
                    .ok_or_else(|| {
                        "This Windows game needs to be reimported before it can launch.".to_string()
                    })?;
                Some((runner_id.clone(), profile, inventory, game_ref.clone()))
            }
            LaunchTarget::Direct
            | LaunchTarget::Steam { .. }
            | LaunchTarget::Runner { .. }
            | LaunchTarget::Provider { .. } => None,
        };
        // Winlator is resolved the same way and under the same read lock: an
        // opaque runner reference becomes host-private records here, or nothing.
        let winlator_launch = match &game.launch_target {
            LaunchTarget::Runner {
                runner_id,
                profile_id,
                game_ref,
            } if runner_id == WINLATOR_RUNNER_ID => {
                let profile = catalog.winlator_profile(profile_id).cloned().ok_or_else(|| {
                    "This Winlator profile is no longer available. Review its setup and try again."
                        .to_string()
                })?;
                let inventory = catalog
                    .winlator_inventory_entry(profile_id, game_ref)
                    .cloned()
                    .ok_or_else(|| {
                        "This Winlator game needs to be imported again before it can launch."
                            .to_string()
                    })?;
                Some((profile, inventory, game_ref.clone()))
            }
            LaunchTarget::Direct
            | LaunchTarget::Steam { .. }
            | LaunchTarget::Runner { .. }
            | LaunchTarget::Provider { .. } => None,
        };
        // A console emulator is resolved the same way and under the same read
        // lock: an opaque runner reference becomes host-private records here, or
        // nothing.
        let console_launch = match &game.launch_target {
            LaunchTarget::Runner {
                runner_id,
                profile_id,
                game_ref,
            } if is_console_runner_id(runner_id) => {
                let profile = catalog
                    .console_profile(profile_id)
                    .cloned()
                    .ok_or_else(|| {
                        "This emulator's setup is no longer available. Review it and try again."
                            .to_string()
                    })?;
                let inventory = catalog
                    .console_inventory_entry(profile_id, game_ref)
                    .cloned()
                    .ok_or_else(|| {
                        "This game needs to be added again before it can launch.".to_string()
                    })?;
                Some((profile, inventory, runner_id.clone(), game_ref.clone()))
            }
            LaunchTarget::Direct
            | LaunchTarget::Steam { .. }
            | LaunchTarget::Runner { .. }
            | LaunchTarget::Provider { .. } => None,
        };
        // A runner target that is none of the three native adapters belongs to
        // an installed plugin. Only its opaque ids leave the read lock: the
        // profile, the grant ledger and the inventory are read again by the
        // host, under the mutation lease, when it prepares the launch.
        let runner_launch = match &game.launch_target {
            LaunchTarget::Runner {
                runner_id,
                profile_id,
                game_ref,
            } if !is_wine_runner_id(runner_id)
                && runner_id != WINLATOR_RUNNER_ID
                && !is_console_runner_id(runner_id) =>
            {
                Some((runner_id.clone(), profile_id.clone(), game_ref.clone()))
            }
            LaunchTarget::Direct
            | LaunchTarget::Steam { .. }
            | LaunchTarget::Runner { .. }
            | LaunchTarget::Provider { .. } => None,
        };
        (
            game,
            wine_launch,
            winlator_launch,
            console_launch,
            runner_launch,
        )
    };
    let title = game.title.clone();

    match stream_or_download.as_deref() {
        Some(moonlight_android::STREAM_OPTION) => {
            let pc = moonlight_android::pc_name()
                .filter(|_| moonlight_android::streams(&game))
                .ok_or_else(|| "Name your PC in Settings › Libraries & Sources to stream from it.".to_string())?;
            use tauri_plugin_orivo_saf::OrivoSafExt;
            app.orivo_saf()
                .start_stream(&pc, Some(&title))
                .await
                .map_err(|error| {
                    if error.to_string().contains("moonlight-missing") {
                        "Install Moonlight and pair it with your PC to stream this game.".to_string()
                    } else {
                        format!("Moonlight could not be opened: {error}")
                    }
                })?;
            return Ok(LaunchResult {
                status: format!("Streaming {title} from {pc}"),
                handoff: Some(LaunchHandoff::Client),
            });
        }
        Some(moonlight_android::INSTALL_ON_PHONE_OPTION) => {
            return Err("Use Install to download this game to the phone.".into());
        }
        Some(ios_app::PLAY_OPTION) => {
            let opened = match ios_app::remembered(&game.id) {
                Some(link) => ios_app::open(&app, link).await,
                None => false,
            };
            if !opened {
                // Deleted since: the card goes back to Install.
                ios_app::forget(&game.id);
                return Err(format!("{title} {NOT_ON_DEVICE_SUFFIX}"));
            }
            return Ok(LaunchResult {
                status: format!("Opening {title}"),
                handoff: Some(LaunchHandoff::Client),
            });
        }
        _ => {}
    }

    if let Some((runner_id, profile_id, game_ref)) = runner_launch {
        let service = Arc::clone(&runners);
        // Loading and probing the component, asking it to prepare the launch and
        // resolving the game file are all blocking work, and none of it may run
        // on the command executor.
        let ids = (runner_id.clone(), profile_id.clone(), game_ref.clone());
        let (resolved_title, child, stream_quit) =
            tauri::async_runtime::spawn_blocking(move || {
                service.launch_owned(&runner_id, &profile_id, &game_ref)
            })
            .await
            .map_err(|_| "This runner launch did not finish. Try again.".to_string())?
            .map_err(|error| error.to_string())?;
        // A stream is followed to its picture and its end: Orivo stands in
        // front of Moonlight's own pages until then, and comes back after.
        #[cfg(desktop)]
        if let Some(quit) = stream_quit {
            let service = Arc::clone(&runners);
            let relaunch: stream_session::Relaunch = Box::new(move || {
                let (runner_id, profile_id, game_ref) = &ids;
                let (_, mut child, quit) = service
                    .launch_owned(runner_id, profile_id, game_ref)
                    .map_err(|error| error.to_string())?;
                match quit {
                    Some(quit) => Ok((child, quit)),
                    // The profile stopped streaming in between: this is not
                    // the launch that was asked for.
                    None => {
                        let _ = child.kill();
                        Err("Game streaming isn't set up properly. Open Settings › Plugins › Game streaming to finish setting it up.".into())
                    }
                }
            });
            stream_session::watch(
                app.clone(),
                game.id.clone(),
                child,
                quit,
                relaunch,
                record_session,
            );
            return Ok(LaunchResult {
                status: format!("Streaming {resolved_title}"),
                handoff: Some(LaunchHandoff::Stream),
            });
        }
        #[cfg(mobile)]
        let _ = (stream_quit, ids);
        // The emulator is Orivo's own child here, so its session is timed.
        watch_game_session(
            app.clone(),
            game.id.clone(),
            launcher::GameProcess::Child(child),
        );
        return Ok(LaunchResult {
            status: format!("Launching {resolved_title}"),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    if let Some((profile, inventory, game_ref)) = winlator_launch {
        require_winlator_runner_platform()?;
        // Building the intent hashes the shortcut file, so it belongs on a
        // blocking worker rather than the command executor.
        let resolved_title = tauri::async_runtime::spawn_blocking(move || {
            // Winlator is a trusted native reference adapter, not a Wasm
            // component: it constructs the same typed launch-intent shape that
            // WIT runner `prepare-launch` describes, from catalog-owned opaque
            // IDs only. No WIT mode string, path, or argument crosses this
            // boundary, and the result is a closed Android intent rather than a
            // command.
            let intent = winlator_runner::WinlatorLaunchIntent::new(&profile.id, &game_ref)?;
            // The source is resolved once and used for both halves of the
            // launch, so the pre-send recheck reads the shortcut exactly the way
            // the preparation did — through the storage access grant on a device,
            // through the filesystem where the folder is readable.
            let source = winlator_runner::shortcut_source_for_profile(&profile)?;
            let prepared = winlator_runner::prepare_winlator_launch(
                &profile,
                source.as_ref(),
                &inventory,
                &intent,
            )?;
            prepared.launch(source.as_ref())?;
            // The name Winlator wrote into the shortcut is what the player sees
            // on the other side of the hand-off, so it is what is worth
            // reporting back.
            Ok::<String, winlator_runner::WinlatorRunnerError>(prepared.title().to_string())
        })
        .await
        .map_err(|_| "Winlator launch did not finish. Try again.".to_string())?
        .map_err(|error| error.to_string())?;
        return Ok(LaunchResult {
            status: format!("Launching {resolved_title} with Winlator"),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    if let Some((profile, inventory, runner_id, game_ref)) = console_launch {
        console_commands::require_console_runner_platform()?;
        let emulator_label = profile.emulator.label();
        // Building the intent reads and hashes part of the ROM, so it belongs on
        // a blocking worker rather than the command executor.
        let resolved_title = tauri::async_runtime::spawn_blocking(move || {
            // A trusted native reference adapter, not a Wasm component: it builds
            // the same typed launch-intent shape the WIT runner `prepare-launch`
            // describes, from catalog-owned opaque ids only. No WIT mode string,
            // path or argument crosses this boundary, and the result is a closed
            // Android intent rather than a command.
            let intent =
                console_runner::ConsoleLaunchIntent::new(&runner_id, &profile.id, &game_ref)?;
            // The source is resolved once and used for both halves of the launch,
            // so the pre-send recheck reads the ROM exactly the way the
            // preparation did.
            let source = console_runner::rom_source_for_profile(&profile)?;
            // What the platform says about this emulator's packages: which are
            // installed, and where each one actually keeps its data. Read once,
            // here, because everything below it is pure.
            let packages = console_runner::installed_packages();
            let prepared = console_runner::prepare_console_launch(
                &profile,
                source.as_ref(),
                &inventory,
                &intent,
                packages.as_ref(),
            )?;
            prepared.launch(source.as_ref())?;
            Ok::<String, console_runner::ConsoleRunnerError>(prepared.title().to_string())
        })
        .await
        .map_err(|_| "That launch did not finish. Try again.".to_string())?
        .map_err(|error| error.to_string())?;
        return Ok(LaunchResult {
            status: format!("Launching {resolved_title} with {emulator_label}"),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    // A Windows executable must never fall through to the generic direct
    // launcher on macOS. Orivo applies Wine-Staging to every local .exe
    // automatically (at import, at startup, and whenever the library reloads),
    // so a game only stays a Direct record here when no Wine-Staging engine was
    // detected. This host-side check also keeps a forged/stale WebView request
    // from invoking a Windows binary as a native program.
    if cfg!(target_os = "macos") && is_local_direct_windows_game(&game) {
        return Err(
            "This is a Windows game. Install Wine-Staging so Orivo can run it automatically."
                .into(),
        );
    }

    if wine_launch.is_some() {
        require_wine_runner_platform()?;
        let prepared_dxvk = match wine_launch.as_ref() {
            Some((runner_id, profile, inventory, _)) if runner_id == WINE_STAGING_RUNNER_ID => {
                ensure_dxvk_macos_for_automatic_game(&app, &game.id, profile, inventory, &state)
                    .await?
            }
            _ => false,
        };

        // Preparing DXVK persists a new profile state and resets the closed
        // Auto choice for eligible games. Reload the host-owned records
        // before taking the launch lease, rather than launching with stale
        // clones that could race a disable/delete from Settings.
        if prepared_dxvk {
            let (runner_id, profile_id, game_ref) = wine_launch
                .as_ref()
                .map(|(runner_id, profile, _, game_ref)| {
                    (runner_id.clone(), profile.id.clone(), game_ref.clone())
                })
                .ok_or_else(|| {
                    "This Wine profile is no longer available. Review its setup and try again."
                        .to_string()
                })?;
            let catalog = state
                .catalog
                .read()
                .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
            let profile = catalog.wine_profile(&profile_id).cloned().ok_or_else(|| {
                "This Wine profile is no longer available. Review its setup and try again."
                    .to_string()
            })?;
            let inventory = catalog
                .wine_inventory_entry(&profile_id, &game_ref)
                .cloned()
                .ok_or_else(|| {
                    "This Windows game needs to be reimported before it can launch.".to_string()
                })?;
            wine_launch = Some((runner_id, profile, inventory, game_ref));
        }
    }

    if let Some((runner_id, profile, inventory, game_ref)) = wine_launch {
        let prefix_root = state.wine_prefix_root.clone();
        let catalog_path = state.catalog_path.clone();
        let current_catalog = Arc::clone(&state.catalog);
        let mutation = Arc::clone(&state.catalog_mutation);
        let app_for_monitor = app.clone();
        let game_id_for_monitor = game.id.clone();
        let is_whisky = runner_id == WHISKY_RUNNER_ID;
        let (selected_backend, macos_retina_mode_enabled) =
            tauri::async_runtime::spawn_blocking(move || {
                // Prefix mutation (DXVK initialization/copy) and a launch cannot
                // overlap. This lease is acquired in the worker, so the WebView
                // remains responsive while a conflicting operation finishes.
                let _mutation = mutation
                    .lock()
                    .map_err(|_| wine_runner::WineRunnerError::InvalidProfile)?;
                // Wine-Staging and Whisky are trusted native reference adapters,
                // not Wasm components. They construct the same typed
                // launch-intent shape that WIT runner `prepare-launch`
                // describes, directly from catalog-owned opaque IDs. No WIT
                // mode string, path, or argument crosses this boundary.
                let intent = if is_whisky {
                    wine_runner::WineLaunchIntent::whisky(&profile.id, &game_ref)?
                } else {
                    wine_runner::WineLaunchIntent::new(&profile.id, &game_ref)?
                };
                let prepared =
                    wine_runner::prepare_wine_launch(&profile, &inventory, &intent, &prefix_root)?;
                let selected_backend = prepared.graphics_backend();
                let macos_retina_mode_enabled = prepared.macos_retina_mode_enabled();
                // A concurrent disable/delete needs the mutation lease, so it
                // cannot revoke this profile between the final authorization
                // check and process start. Persist the closed selected backend
                // before spawning so an explicit retry can advance predictably
                // after an app restart; no WebView field selects that backend.
                let catalog = current_catalog
                    .read()
                    .map_err(|_| wine_runner::WineRunnerError::InvalidProfile)?;
                let profile_is_current = catalog.wine_profile(&profile.id) == Some(&profile);
                let inventory_is_current = catalog
                    .wine_inventory_entry(&profile.id, &inventory.game_ref)
                    == Some(&inventory);
                if !profile_is_current || !inventory_is_current {
                    return Err(wine_runner::WineRunnerError::InvalidProfile);
                }
                drop(catalog);
                let mut next = current_catalog
                    .read()
                    .map_err(|_| wine_runner::WineRunnerError::InvalidProfile)?
                    .clone();
                let current_profile = next
                    .wine_profiles
                    .iter_mut()
                    .find(|candidate| candidate.id == profile.id)
                    .ok_or(wine_runner::WineRunnerError::InvalidProfile)?;
                if *current_profile != profile {
                    return Err(wine_runner::WineRunnerError::InvalidProfile);
                }
                current_profile.macos_retina_mode_enabled = macos_retina_mode_enabled;
                let current_inventory = next
                    .wine_inventory
                    .iter_mut()
                    .find(|entry| {
                        entry.profile_id == inventory.profile_id
                            && entry.game_ref == inventory.game_ref
                    })
                    .ok_or(wine_runner::WineRunnerError::InvalidProfile)?;
                if *current_inventory != inventory {
                    return Err(wine_runner::WineRunnerError::InvalidProfile);
                }
                current_inventory.compatibility.last_backend = Some(selected_backend);
                persist_catalog(&next, &catalog_path)
                    .map_err(|_| wine_runner::WineRunnerError::InvalidProfile)?;
                let mut catalog = current_catalog
                    .write()
                    .map_err(|_| wine_runner::WineRunnerError::InvalidProfile)?;
                *catalog = next;
                drop(catalog);
                let child = prepared.spawn()?;
                monitor_wine_startup(
                    app_for_monitor,
                    game_id_for_monitor,
                    wine_graphics_backend_label(selected_backend),
                    child,
                );
                Ok((selected_backend, macos_retina_mode_enabled))
            })
            .await
            .map_err(|_| "Wine launch did not finish. Try again.".to_string())?
            .map_err(|error| error.to_string())?;
        let retina_status =
            matches!(macos_retina_mode_enabled, Some(true)).then_some(" · affichage Retina natif");
        let runner_name = if is_whisky { "Whisky" } else { "Wine-Staging" };
        return Ok(LaunchResult {
            status: format!(
                "Launching {title} with {runner_name} · {}{}",
                wine_graphics_backend_label(selected_backend),
                retina_status.unwrap_or_default(),
            ),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    // A game that is an app on this phone starts the way its home-screen icon
    // does, through the launch intent its own package declares.
    if cfg!(target_os = "android")
        && let LaunchTarget::Provider { provider, app_ref } = &game.launch_target
        && provider == android_games::PROVIDER
    {
        use tauri_plugin_orivo_saf::OrivoSafExt;
        app.orivo_saf()
            .launch_package(app_ref)
            .await
            .map_err(|error| {
                if error.to_string().contains("not-installed") {
                    format!("{title} is no longer installed on this phone.")
                } else {
                    format!("{title} could not be started: {error}")
                }
            })?;
        return Ok(LaunchResult {
            status: format!("Launching {title}"),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    // An Epic game a phone installed through Orivo starts from the shortcut
    // Orivo wrote beside it, in the container the player's other Winlator
    // games use (`epic_android.rs`).
    if cfg!(target_os = "android")
        && let LaunchTarget::Provider { provider, .. } = &game.launch_target
        && provider == "epic"
    {
        let app_name = game
            .source_id
            .clone()
            .ok_or_else(|| "This Epic game has no launcher reference.".to_string())?;
        let container = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())
            .map(|catalog| winlator_runner::preferred_container(&catalog))?;
        let status = tauri::async_runtime::spawn_blocking(move || epic_android::launch(&app_name, container))
            .await
            .map_err(|error| format!("Launch request did not finish: {error}"))??;
        return Ok(LaunchResult {
            status,
            handoff: Some(LaunchHandoff::Process),
        });
    }

    // An Epic game Orivo installed directly as a Windows build on macOS starts
    // straight through Whisky's Wine runtime with D3DMetal (no Epic launcher
    // inside Wine). One-time launch auth is requested in Rust and never leaves
    // this process except as child argv.
    if cfg!(target_os = "macos")
        && platform::CURRENT.epic_self_download
        && let LaunchTarget::Provider { provider, .. } = &game.launch_target
        && provider == "epic"
        && let Some(app_name) = game.source_id.clone()
        && epic_macos::record(&app_name).is_some()
    {
        let auth = source_epic::request_launch_auth().await.ok();
        let game_id_for_monitor = game.id.clone();
        let app_for_monitor = app.clone();
        let launched_title = tauri::async_runtime::spawn_blocking(move || {
            let (title, child) = epic_macos::launch(&app_name, auth.as_ref(), false)?;
            monitor_wine_startup(app_for_monitor, game_id_for_monitor, "D3DMetal", child);
            Ok::<_, String>(title)
        })
        .await
        .map_err(|error| format!("Launch request did not finish: {error}"))??;
        return Ok(LaunchResult {
            status: format!("Launching {launched_title} with Whisky · D3DMetal"),
            handoff: Some(LaunchHandoff::Process),
        });
    }

    // A game file, or an emulator with its game beside it, starts through the
    // emulator chosen for it (`emulators.rs`). The program and the game file
    // come from the host's own settings and the card, never from the page.
    if emulators::applies_to(&game) {
        match emulator_commands::resolve_for_launch(&app, &game) {
            emulators::Resolution::Plan(plan) => {
                let label = plan.label.clone();
                let mut started = game.clone();
                started.executable_path = Some(plan.program);
                started.arguments = plan.arguments;
                started.working_directory = plan.working_directory;
                let child = tauri::async_runtime::spawn_blocking(move || launcher::launch_owned(&started))
                    .await
                    .map_err(|error| format!("Launch request did not finish: {error}"))?
                    .map_err(|error| error.to_string())?;
                if let Some(child) = child {
                    watch_game_session(app.clone(), game.id.clone(), child);
                }
                return Ok(LaunchResult {
                    status: format!("Launching {title} with {label}"),
                    handoff: Some(LaunchHandoff::Process),
                });
            }
            emulators::Resolution::Missing(message) => return Err(message),
            emulators::Resolution::NotEmulated => {}
        }
    }

    // A shortcut Orivo opens rather than runs hands the game to a launcher or
    // to the shell, as a store client launch does: no process of Orivo's own.
    let handoff = match (&game.launch_target, game.executable_path.as_deref()) {
        (LaunchTarget::Direct, Some(path)) if launcher::is_shortcut_file(path) => {
            LaunchHandoff::Client
        }
        (target, _) => launch_handoff(target),
    };
    // `/usr/bin/open` can briefly wait while macOS checks whether the Steam
    // bundle accepted the URI. Keep that confirmation off the command/UI
    // executor, while direct launches still return once their process starts.
    let game_id_for_session = game.id.clone();
    // A Switch game nxnative built starts like a console's: no settings window,
    // on the desktop Orivo is on, and Orivo steps aside when its window is up.
    let nxnative_env = match (&game.launch_target, game.executable_path.as_deref()) {
        (LaunchTarget::Direct, Some(path)) if cfg!(target_os = "macos") => {
            nxnative_commands::console_env_for(&app, path)
        }
        _ => None,
    };
    let watch_window = nxnative_env.is_some();
    let handoff = if watch_window {
        LaunchHandoff::Window
    } else {
        handoff
    };
    let child = tauri::async_runtime::spawn_blocking(move || match nxnative_env {
        Some(env) => launcher::launch_direct_with_env(&game, &env),
        None => launcher::launch_owned(&game),
    })
        .await
        .map_err(|error| format!("Launch request did not finish: {error}"))?
        .map_err(|error| error.to_string())?;
    // Only a direct launch leaves a process of Orivo's own to time; a store
    // client's hand-off ends when the client has accepted the request.
    if let Some(child) = child {
        match child {
            // Only a plain child process has a window to watch for; nxnative
            // starts one on macOS, where there is no elevation prompt.
            launcher::GameProcess::Child(child) if watch_window => {
                nxnative_commands::watch_console_start(
                    app.clone(),
                    game_id_for_session,
                    child,
                    record_session,
                );
            }
            child => watch_game_session(app.clone(), game_id_for_session, child),
        }
    }
    Ok(LaunchResult {
        status: format!("Launching {title}"),
        handoff: Some(handoff),
    })
}

/// Get out of the way of a game that has started.
///
/// The WebView decides when: it knows whether the launch was accepted and
/// whether something else has taken the foreground since. This only does the
/// part it is not allowed to do itself.
///
/// macOS hides the app, as ⌘H would, rather than minimising its window: ⌘-Tab
/// and the Dock both bring a hidden app back exactly as it was, still covering
/// the screen on the same desktop, while ⌘-Tab leaves a minimised window where
/// it is. Windows and Linux minimise the window to the taskbar, which is what
/// stepping aside means there. A phone hands the screen to the game's app on
/// its own, so there is nothing to do.
#[tauri::command]
fn step_aside_for_game(app: AppHandle) -> Result<(), String> {
    // A stream's splash stood above every window until now; stepping aside
    // ends that, so Orivo comes back as an ordinary window.
    stream_session::cover(&app, false);
    #[cfg(target_os = "macos")]
    app.hide()
        .map_err(|error| format!("Orivo could not step aside: {error}"))?;
    #[cfg(all(desktop, not(target_os = "macos")))]
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        window
            .minimize()
            .map_err(|error| format!("Orivo could not step aside: {error}"))?;
    }
    #[cfg(mobile)]
    let _ = app;
    Ok(())
}

/// Ask the locally installed Steam client to begin an install for one owned
/// catalog entry. The WebView still supplies only a stable id; Rust validates
/// the source and constructs the fixed Steam URI itself.
#[tauri::command]
async fn install_steam_game(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<LaunchResult, String> {
    let game = {
        state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .ok_or_else(|| {
                "This game is no longer in your library. Refresh Steam and try again.".to_string()
            })?
    };
    let title = game.title.clone();
    let app_id = match game.launch_target {
        LaunchTarget::Steam { app_id } => app_id,
        LaunchTarget::Direct | LaunchTarget::Runner { .. } | LaunchTarget::Provider { .. } => {
            return Err("Only Steam library games can be installed from Orivo.".into());
        }
    };

    tauri::async_runtime::spawn_blocking(move || launcher::install_steam(app_id))
        .await
        .map_err(|error| format!("Steam install request did not finish: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(LaunchResult {
        status: format!("Opening Steam to install {title}"),
        handoff: None,
    })
}

/// Where an iPhone or an iPad can get a game it cannot run: the PC version in
/// Playport where Playport is installed, its iOS version when the App Store
/// has one, its Steam page always. See `store_choices`.
///
/// A Steam game always has an answer. A GOG or Epic Games game has one where
/// the App Store sells its iOS version (Fortnite) or Playport is installed:
/// neither store publishes a page the catalog can name.
#[tauri::command]
async fn get_store_choices(
    game_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<store_choices::StoreChoiceView>, String> {
    let (title, launch_target, developer, playport_game) = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        let game = catalog
            .games
            .iter()
            .find(|game| game.id == game_id)
            .ok_or_else(|| "This game is no longer in your library.".to_string())?;
        (
            game.title.clone(),
            game.launch_target.clone(),
            developer_of(game),
            playport::game_for(game, &supported_platforms(game)),
        )
    };
    // Asked only about a game Playport could take, and asked each time: the
    // app can have been installed or deleted since the last menu.
    let playport_game = match playport_game {
        Some(game) if playport::installed(&app).await => Some(game),
        _ => None,
    };
    let app_store_may_have_it = cfg!(target_os = "ios")
        && matches!(&launch_target, LaunchTarget::Provider { provider, .. } if provider == "epic" || provider == "gog");
    if playport_game.is_none()
        && !app_store_may_have_it
        && !matches!(launch_target, LaunchTarget::Steam { .. })
    {
        return Ok(Vec::new());
    }
    let region = store::store_region(&app)?;
    let http = store::ReqwestStoreHttp::new()?;
    let choices = store_choices::choices_for_game(
        &http,
        &title,
        &launch_target,
        &developer,
        &region,
        // The App Store is worth asking only on a device that installs from it.
        cfg!(target_os = "ios"),
        playport_game.as_ref(),
        &playport::COMPATIBILITY,
    )
    .await;
    store_choices::remember(&game_id, &choices);
    Ok(choices.iter().map(store_choices::StoreChoice::view).collect())
}

/// Open the choice the menu offered. The WebView names a game and a row; the
/// destination is the one the host built when it offered that row.
#[tauri::command]
///
/// Answers whether the game itself opened: an iOS version already on the
/// device is started rather than shown in the App Store, and its card offers
/// Play from then on (`ios_app.rs`).
async fn open_store_choice(
    game_id: String,
    choice_id: String,
    app: AppHandle,
) -> Result<bool, String> {
    let choice = store_choices::recall(&game_id, &choice_id)
        .ok_or_else(|| "That choice is no longer available. Press Install again.".to_string())?;
    if let store_choices::StoreChoice::AppStore { track_id, .. } = &choice {
        if let Some(link) = ios_app::link_of(*track_id) {
            if ios_app::open(&app, link).await {
                ios_app::remember(&game_id, *track_id);
                return Ok(true);
            }
            ios_app::forget(&game_id);
        }
    }
    match choice.destination() {
        store_choices::Destination::Page(url) => {
            store::open_store_url(&url, &store::SystemUrlOpener)
        }
        store_choices::Destination::Playport => {
            playport::open(playport::installed(&app).await, &store::SystemUrlOpener)
        }
    }
    .map(|()| false)
}

/// The PC a phone streams from through Moonlight, as the player named it.
#[tauri::command]
fn get_moonlight_stream_settings() -> moonlight_android::StreamSettings {
    moonlight_android::settings()
}

#[tauri::command]
fn set_moonlight_stream_settings(pc_name: String) -> Result<moonlight_android::StreamSettings, String> {
    moonlight_android::save(&pc_name)
}

/// What a look at the phone's own games found.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AndroidGamesSync {
    games: usize,
    changed: bool,
}

/// Bring the library's Android games in line with what is installed on this
/// phone. Called once the first page is up and again whenever Orivo comes back
/// to the foreground, which is when a game installed in the meantime appears.
/// Anywhere but Android there is nothing to look at.
#[tauri::command]
async fn sync_android_games(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AndroidGamesSync, String> {
    if !cfg!(target_os = "android") {
        return Ok(AndroidGamesSync {
            games: 0,
            changed: false,
        });
    }
    use tauri_plugin_orivo_saf::OrivoSafExt;
    let installed = app
        .orivo_saf()
        .list_installed_games()
        .await
        .map_err(|error| format!("Orivo could not list the games on this phone: {error}"))?;
    let media_dir = media_cache_dir(&app).map_err(|error| error.to_string())?;
    let games = android_games::games_from(&installed, &media_dir);
    let count = games.len();

    let _mutation = state
        .catalog_mutation
        .lock()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let mut next = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .clone();
    let changed = android_games::apply(&mut next, games);
    if changed {
        persist_catalog(&next, &state.catalog_path).map_err(|error| error.to_string())?;
        *state
            .catalog
            .write()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())? = next;
    }
    Ok(AndroidGamesSync {
        games: count,
        changed,
    })
}

/// Ask the locally installed Epic Games Launcher to begin a download for one
/// owned entitlement. The WebView supplies only a stable catalog id; Rust looks
/// up the validated launch reference and builds the fixed install URI itself.
#[tauri::command]
async fn install_epic_game(
    app: AppHandle,
    game_id: String,
    state: State<'_, AppState>,
) -> Result<LaunchResult, String> {
    let game = {
        state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .ok_or_else(|| {
                "This game is no longer in your library. Refresh Epic Games and try again."
                    .to_string()
            })?
    };
    let title = game.title.clone();
    let LaunchTarget::Provider { provider, app_ref } = game.launch_target else {
        return Err("Only Epic Games library entries can be installed this way.".into());
    };
    if provider != "epic" {
        return Err("Only Epic Games library entries can be installed this way.".into());
    }

    // A phone has no Epic Games Launcher to hand the download to, so Orivo
    // fetches the Windows build itself, for Winlator (`epic_android.rs`).
    if cfg!(target_os = "android") {
        let status = epic_android::start_install(app, title, &app_ref)?;
        return Ok(LaunchResult {
            status,
            handoff: None,
        });
    }

    // On direct macOS builds, an Epic game with no native Mac build (or when
    // the Epic launcher is absent) is downloaded directly by Orivo for Whisky.
    if cfg!(target_os = "macos")
        && platform::CURRENT.epic_self_download
        && game
            .extra
            .get(catalog::SOURCE_NATIVE_MAC_KEY)
            .and_then(serde_json::Value::as_bool)
            != Some(true)
    {
        let status = epic_macos::start_install(app, title, &app_ref, None)?;
        return Ok(LaunchResult {
            status,
            handoff: None,
        });
    }

    tauri::async_runtime::spawn_blocking(move || launcher::install_provider(&provider, &app_ref))
        .await
        .map_err(|error| format!("Epic install request did not finish: {error}"))?
        .map_err(|error| error.to_string())?;
    Ok(LaunchResult {
        status: format!("Opening Epic Games to install {title}"),
        handoff: None,
    })
}

/// Report whether Whisky / D3DMetal is ready to run Windows Epic builds on
/// this Mac. Returns only a closed status enum, never a filesystem path.
#[tauri::command]
async fn get_epic_pc_runner_status() -> epic_macos::EpicPcRunnerStatus {
    tauri::async_runtime::spawn_blocking(epic_macos::runner_status)
        .await
        .unwrap_or(epic_macos::EpicPcRunnerStatus {
            state: epic_macos::EpicPcRunnerState::Unavailable,
            ready: false,
        })
}

/// Download the Windows build of an owned Epic game on macOS, either into
/// Orivo's managed Whisky prefix (`drive_c/Games/<AppName>`) or a folder
/// chosen by the user via the native OS picker.
#[tauri::command]
async fn install_epic_pc_game(
    app: AppHandle,
    game_id: String,
    choose_folder: Option<bool>,
    state: State<'_, AppState>,
) -> Result<LaunchResult, String> {
    if !cfg!(target_os = "macos") || !platform::CURRENT.epic_self_download {
        return Err("PC version installs on macOS are not available on this build.".into());
    }
    let game = {
        state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .ok_or_else(|| {
                "This game is no longer in your library. Refresh Epic Games and try again."
                    .to_string()
            })?
    };
    let title = game.title.clone();
    let LaunchTarget::Provider { provider, app_ref } = game.launch_target else {
        return Err("Only Epic Games library entries can be installed this way.".into());
    };
    if provider != "epic" {
        return Err("Only Epic Games library entries can be installed this way.".into());
    }
    let custom_base = if choose_folder == Some(true) {
        #[cfg(desktop)]
        {
            let picked = rfd::FileDialog::new()
                .set_title("Choose an install folder")
                .pick_folder();
            let Some(folder) = picked else {
                return Err("cancelled".into());
            };
            Some(folder)
        }
        #[cfg(not(desktop))]
        {
            None
        }
    } else {
        None
    };
    let status = epic_macos::start_install(app, title, &app_ref, custom_base)?;
    Ok(LaunchResult {
        status,
        handoff: None,
    })
}

/// Remove one installed Epic game.
///
/// Epic publishes no uninstall URI — the launcher ignores one — so unlike
/// install, this cannot be handed off. Orivo deletes the directory the
/// launcher itself recorded, behind the guards in `epic_install::uninstall`,
/// and the WebView still only ever supplies a stable catalog id.
#[tauri::command]
async fn uninstall_epic_game(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<LaunchResult, String> {
    let game = {
        state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
            .games
            .iter()
            .find(|game| game.id == game_id)
            .cloned()
            .ok_or_else(|| "This game is no longer in your library.".to_string())?
    };
    let title = game.title.clone();
    let LaunchTarget::Provider { provider, app_ref } = game.launch_target else {
        return Err("Only Epic Games library entries can be uninstalled this way.".into());
    };
    if provider != "epic" {
        return Err("Only Epic Games library entries can be uninstalled this way.".into());
    }

    let app_name = game
        .source_id
        .clone()
        .ok_or_else(|| "This Epic game has no launcher reference.".to_string())?;
    let _ = app_ref;
    let _ = provider;

    if cfg!(target_os = "android") {
        tauri::async_runtime::spawn_blocking(move || epic_android::uninstall(&app_name))
            .await
            .map_err(|error| format!("Epic uninstall request did not finish: {error}"))??;
        refresh_epic_install_state(&state)?;
        return Ok(LaunchResult {
            status: format!("{title} has been removed from this phone"),
            handoff: None,
        });
    }

    tauri::async_runtime::spawn_blocking(move || epic_install::uninstall(&app_name))
        .await
        .map_err(|error| format!("Epic uninstall request did not finish: {error}"))?
        .map_err(|error| error.to_string())?;
    // The catalog still says "installed" until the manifests are re-read, and
    // the Library is what re-reads them.
    refresh_epic_install_state(&state)?;
    Ok(LaunchResult {
        status: format!("{title} has been uninstalled"),
        handoff: None,
    })
}

/// What the local Epic launcher reports for one owned entitlement right now:
/// installed, downloading with a measured percentage, or absent. This is what a
/// detail page polls while a progress bar is moving, so it reads the launcher's
/// manifests directly rather than the catalog snapshot.
#[tauri::command]
async fn get_epic_install_status(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<epic_install::EpicInstallStatus, String> {
    let app_name = {
        let catalog = state
            .catalog
            .read()
            .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
        catalog
            .games
            .iter()
            .find(|game| game.id == game_id && game.source == GameSource::Epic)
            .and_then(|game| game.source_id.clone())
            .ok_or_else(|| "This is not an Epic Games library entry.".to_string())?
    };

    tauri::async_runtime::spawn_blocking(move || epic_install::status(&app_name))
        .await
        .map_err(|error| format!("Epic install status did not finish: {error}"))
}

async fn scan_steam_in_worker() -> Result<steam::SteamDiscovery, String> {
    tauri::async_runtime::spawn_blocking(steam::discover_default)
        .await
        .map_err(|error| format!("Steam scan did not finish: {error}"))
}

#[derive(Debug)]
struct PreparedSteamAccountGames {
    games: Vec<Game>,
    total_games: usize,
    installed_games: usize,
}

async fn prepare_steam_account_games_in_worker(
    app: AppHandle,
    owned_games: Vec<steam_account::OwnedSteamGame>,
    discovery: steam::SteamDiscovery,
    store_metadata: BTreeMap<u32, steam_account::SteamStoreGameMetadata>,
) -> Result<PreparedSteamAccountGames, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let total_games = owned_games.len();
        let mut installed_by_app_id = discovery
            .games
            .into_iter()
            .map(|game| (game.app_id, game))
            .collect::<BTreeMap<_, _>>();
        let mut budget = MediaCacheBudget::new();
        let mut installed_games = 0;
        let mut games = Vec::with_capacity(total_games);

        for owned_game in owned_games {
            let installed_game = installed_by_app_id.remove(&owned_game.app_id);
            if installed_game.is_some() {
                installed_games += 1;
            }
            let metadata = store_metadata.get(&owned_game.app_id);
            let mut game = owned_steam_game_to_catalog_game(owned_game, installed_game);
            apply_steam_store_metadata(&mut game, metadata);
            // Local artwork remains an optional visual enhancement. Never let
            // a cache copy delay or prevent an account-library sync.
            if game.installation_path.is_some() {
                let _ = cache_game_media_with_budget(&app, &mut game, &mut budget);
            }
            games.push(game);
        }

        Ok(PreparedSteamAccountGames {
            games,
            total_games,
            installed_games,
        })
    })
    .await
    .map_err(|error| format!("Steam library preparation did not finish: {error}"))?
}

fn owned_steam_game_to_catalog_game(
    owned_game: steam_account::OwnedSteamGame,
    installed_game: Option<steam::SteamGame>,
) -> Game {
    let app_id = owned_game.app_id;
    let (installation_path, artwork_source_path, cover_source_path) = match installed_game {
        Some(installed_game) => (
            Some(installed_game.installation_path),
            installed_game.hero_path,
            installed_game.cover_path,
        ),
        None => (None, None, None),
    };
    let installed = installation_path.is_some();

    Game {
        id: format!("steam:{app_id}"),
        title: owned_game.title,
        executable_path: None,
        source: GameSource::Steam,
        source_id: Some(app_id.to_string()),
        launch_target: LaunchTarget::Steam { app_id },
        alternate_launch_targets: Vec::new(),
        installation_path,
        working_directory: None,
        arguments: Vec::new(),
        description: Some(
            if installed {
                "Installed through Steam."
            } else {
                "Owned on Steam. Install it in Steam to play."
            }
            .into(),
        ),
        metadata: Some(
            if installed {
                "Installed"
            } else {
                "Not installed"
            }
            .into(),
        ),
        artwork_path: None,
        artwork_source_path,
        cover_path: None,
        cover_source_path,
        home_image_path: None,
        landscape_image_path: None,
        logo_path: None,
        hidden: false,
        hero_video_path: None,
        last_played_at: None,
        play_time_seconds: owned_game.play_time_seconds,
        extra: BTreeMap::new(),
    }
}

fn steam_games_needing_store_metadata(
    state: &AppState,
    owned_games: &[steam_account::OwnedSteamGame],
) -> Result<Vec<u32>, String> {
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    let cached = catalog
        .games
        .iter()
        .filter_map(|game| match (&game.source, &game.launch_target) {
            (GameSource::Steam, LaunchTarget::Steam { app_id })
                if game
                    .extra
                    .contains_key(catalog::STEAM_STORE_METADATA_MARKER) =>
            {
                Some(*app_id)
            }
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    Ok(owned_games
        .iter()
        .map(|game| game.app_id)
        .filter(|app_id| !cached.contains(app_id))
        .collect())
}

fn apply_steam_store_metadata(
    game: &mut Game,
    metadata: Option<&steam_account::SteamStoreGameMetadata>,
) {
    let Some(metadata) = metadata else {
        return;
    };

    if let Some(description) = metadata.short_description.as_ref() {
        game.description = Some(description.clone());
    }
    if let Some(genre) = metadata.genre.as_ref() {
        game.extra.insert(
            catalog::STEAM_STORE_GENRE_KEY.into(),
            serde_json::Value::String(genre.clone()),
        );
    }
    if let Some(platforms) = metadata.platforms {
        let supported = [
            ("windows", platforms.windows),
            ("macos", platforms.macos),
            ("linux", platforms.linux),
        ]
        .into_iter()
        .filter_map(|(platform, supported)| {
            supported.then_some(serde_json::Value::String(platform.into()))
        })
        .collect();
        game.extra.insert(
            catalog::STEAM_STORE_PLATFORMS_KEY.into(),
            serde_json::Value::Array(supported),
        );
    }
    game.extra.insert(
        catalog::STEAM_STORE_METADATA_MARKER.into(),
        serde_json::Value::Bool(true),
    );
}

fn is_allowed_steam_auth_navigation(url: &Url) -> bool {
    // This is deliberately broader than the extraction check: Steam Guard
    // and CAPTCHA providers may use an HTTPS challenge iframe or redirect.
    // The WebView is capability-free and a credential is accepted only after
    // a completed `store.steampowered.com` page load.
    url.scheme() == "https"
}

fn is_steam_store_page(url: &Url) -> bool {
    url.scheme() == "https" && url.host_str() == Some("store.steampowered.com")
}

fn resolved_catalog_path(app: &AppHandle) -> Result<PathBuf, tauri::Error> {
    if let Some(path) = std::env::var_os("ORIVO_CATALOG_PATH") {
        return Ok(PathBuf::from(path));
    }
    Ok(app.path().app_data_dir()?.join(CATALOG_FILE))
}

/// What to tell the user when the catalog cannot be loaded at startup.
///
/// A catalog written by a newer Orivo is refused on purpose: an older build
/// must not rewrite a format it does not understand. The person only needs to
/// know that, and what to do about it. Any other failure (unreadable or
/// corrupt file) has no such single remedy, so the underlying error is shown.
fn startup_catalog_failure_message(error: &(dyn std::error::Error + 'static)) -> String {
    match error.downcast_ref::<catalog::CatalogError>() {
        Some(catalog::CatalogError::UnsupportedSchema { .. }) => "Your library was saved by a \
             newer version of Orivo. Install the latest version of Orivo to open it. Your \
             library has not been changed."
            .to_string(),
        _ => format!(
            "Orivo could not open your library.\n\n{error}\n\nYour library has not been \
             changed."
        ),
    }
}

/// Shows a blocking native message, then ends the process.
///
/// Startup has no window yet, so there is nowhere else to say it. It exits
/// instead of returning an error because an error out of `setup` becomes a
/// panic in a callback that cannot unwind (see `AppState::load`).
///
/// `kind` names what failed for Sentry, which never sees `message`: it can
/// quote a path under the player's home folder.
fn exit_with_startup_failure(kind: &'static str, message: &str) -> ! {
    eprintln!("{message}");
    crash_reporting::report_fatal(kind);
    #[cfg(desktop)]
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Orivo cannot start")
        .set_description(message)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    std::process::exit(1)
}

/// A migration that rewrites game ids also has to move the wishlist, media
/// selections and imported files that are keyed by them, so the catalog and the
/// game-state document are published as one unit rather than one at a time.
fn load_or_migrate_catalog(
    path: &Path,
    game_state_path: &Path,
) -> Result<Catalog, Box<dyn std::error::Error>> {
    if path.is_file() {
        let loaded = Catalog::load_with_migration(path)?;
        if let Some(migrated_from) = loaded.migrated_from {
            // The backup is not only an archive: it is what the commit falls
            // back to, so a migration that cannot be published leaves the
            // library exactly as the older build wrote it.
            let backup = backup_catalog(path, migrated_from)?;
            loaded.commit_migration_with_backup(path, game_state_path, &backup)?;
        }
        return Ok(loaded.catalog);
    }

    // Preserve installations of the Slint prototype without replacing the
    // original file. A copied, validated catalog is safer than silently
    // overwriting a malformed legacy library on the first Tauri launch.
    let legacy_path = catalog::default_path();
    if legacy_path != path && legacy_path.is_file() {
        let catalog = Catalog::load(&legacy_path)?;
        catalog.save_atomically(path)?;
        return Ok(catalog);
    }

    Ok(Catalog::default())
}

/// The pre-migration catalog is the only copy of the user's library in the
/// older format, so the backup is both versioned and published atomically: a
/// later migration cannot overwrite an earlier one, and a crash halfway through
/// leaves a `.part` file rather than a truncated backup.
fn backup_catalog(path: &Path, migrated_from: u32) -> Result<PathBuf, std::io::Error> {
    let bytes = fs::read(path)?;
    let backup = unused_backup_path(path, migrated_from)?;
    let staging = backup.with_extension("bak.part");
    let outcome = (|| -> Result<(), std::io::Error> {
        // `remove_file` unlinks a symlink instead of following it, and
        // `create_new` refuses anything that reappears underneath us.
        let _ = fs::remove_file(&staging);
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&staging)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, &backup)
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&staging);
    }
    outcome.map(|()| backup)
}

fn unused_backup_path(path: &Path, migrated_from: u32) -> Result<PathBuf, std::io::Error> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(CATALOG_FILE);
    for attempt in 0..MAX_CATALOG_BACKUPS_PER_SCHEMA {
        let suffix = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        let candidate = path.with_file_name(format!("{file_name}.v{migrated_from}{suffix}.bak"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "too many catalog backups already exist for this schema version",
    ))
}

fn media_cache_dir(app: &AppHandle) -> Result<PathBuf, tauri::Error> {
    Ok(app.path().app_cache_dir()?.join(MEDIA_DIRECTORY))
}

fn hydrate_catalog_media(
    app: &AppHandle,
    catalog: &mut Catalog,
) -> Result<bool, Box<dyn std::error::Error>> {
    let mut changed = false;
    let mut budget = MediaCacheBudget::new();
    for game in &mut catalog.games {
        // A large Steam library can contain hundreds of artworks. They are
        // cached on explicit import/refresh in a worker, never all copied on
        // application startup.
        if game.source == GameSource::Steam {
            continue;
        }
        changed |= cache_game_media_with_budget(app, game, &mut budget)?;
    }
    Ok(changed)
}

/// Copy only explicitly discovered artwork into `$APPCACHE/media`. The app
/// config grants the WebView access to this one directory and nowhere else.
fn cache_game_media(app: &AppHandle, game: &mut Game) -> Result<bool, std::io::Error> {
    let mut budget = MediaCacheBudget::new();
    cache_game_media_with_budget(app, game, &mut budget)
}

fn cache_game_media_with_budget(
    app: &AppHandle,
    game: &mut Game,
    budget: &mut MediaCacheBudget,
) -> Result<bool, std::io::Error> {
    let cache_dir = media_cache_dir(app).map_err(std::io::Error::other)?;
    fs::create_dir_all(&cache_dir)?;
    let artwork_changed = cache_media_role(
        &cache_dir,
        &game.id,
        "hero",
        &mut game.artwork_path,
        &mut game.artwork_source_path,
        budget,
    )?;
    let cover_changed = cache_media_role(
        &cache_dir,
        &game.id,
        "cover",
        &mut game.cover_path,
        &mut game.cover_source_path,
        budget,
    )?;
    Ok(artwork_changed || cover_changed)
}

/// Retain a private source path separately from the asset-protocol path that
/// the WebView may display. This lets a refresh repair a pruned cache without
/// ever passing the original Steam location across IPC.
fn cache_media_role(
    cache_dir: &Path,
    game_id: &str,
    role: &str,
    cached_path: &mut Option<PathBuf>,
    source_path: &mut Option<PathBuf>,
    budget: &mut MediaCacheBudget,
) -> Result<bool, std::io::Error> {
    let Some(source) = source_path.clone().or_else(|| cached_path.clone()) else {
        return Ok(false);
    };

    if source.starts_with(cache_dir) {
        if source.is_file() {
            *cached_path = Some(source);
        }
        return Ok(false);
    }

    match cache_media_file(cache_dir, game_id, role, &source, budget)? {
        Some(cached) => {
            let changed = cached_path.as_ref() != Some(&cached);
            *source_path = Some(source);
            *cached_path = Some(cached);
            Ok(changed)
        }
        None => {
            // Do not retain a raw source path in the presentation slot. The
            // source is still kept privately for a later refresh if it exists
            // again, while the UI receives its stable visual fallback.
            if cached_path
                .as_ref()
                .is_some_and(|path| !path.starts_with(cache_dir))
            {
                *cached_path = None;
            }
            Ok(false)
        }
    }
}

fn cache_media_file(
    cache_dir: &Path,
    game_id: &str,
    role: &str,
    source: &Path,
    budget: &mut MediaCacheBudget,
) -> Result<Option<PathBuf>, std::io::Error> {
    if source.starts_with(cache_dir) && source.is_file() {
        return Ok(Some(source.to_path_buf()));
    }
    if !source.is_file() {
        // Missing artwork should not make an otherwise valid local game
        // unlaunchable. The frontend will use its stable dark fallback.
        return Ok(None);
    }

    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| matches!(*extension, "png" | "jpg" | "jpeg" | "webp" | "bmp"))
        .unwrap_or("jpg");
    let target = cache_dir.join(format!("{:016x}-{role}.{extension}", stable_hash(game_id)));
    let source_metadata = source.metadata()?;

    if target.is_file()
        && let Ok(target_metadata) = target.metadata()
    {
        let source_changed = source_metadata.len() != target_metadata.len()
            || matches!(
                (source_metadata.modified(), target_metadata.modified()),
                (Ok(source_modified), Ok(target_modified)) if source_modified > target_modified
            );
        if !source_changed {
            return Ok(Some(target));
        }
    }

    let source_size = source_metadata.len();
    if source_size > MAX_MEDIA_FILE_BYTES || !budget.can_copy(source_size) {
        return Ok(None);
    }

    // A preview hydration and an import may reach the same stable cache name
    // concurrently. Copy to a unique sibling first, then publish atomically
    // so the WebView can never observe a half-written asset.
    let sequence = MEDIA_CACHE_WRITE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = cache_dir.join(format!(
        ".{:016x}-{role}-{}-{sequence}.tmp",
        stable_hash(game_id),
        std::process::id(),
    ));
    let copy_limit = MAX_MEDIA_FILE_BYTES.min(budget.remaining_bytes);
    let copy_result = (|| -> Result<u64, std::io::Error> {
        let source_file = fs::File::open(source)?;
        let mut reader = source_file.take(copy_limit.saturating_add(1));
        let mut temporary_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let copied = std::io::copy(&mut reader, &mut temporary_file)?;
        if copied > copy_limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "media file exceeds the cache budget",
            ));
        }
        Ok(copied)
    })();
    let copied = match copy_result {
        Ok(copied) => copied,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            if error.kind() == std::io::ErrorKind::InvalidData {
                return Ok(None);
            }
            return Err(error);
        }
    };
    budget.remaining_bytes -= copied;

    match fs::rename(&temporary, &target) {
        Ok(()) => Ok(Some(target)),
        Err(_error) if target.is_file() => {
            let _ = fs::remove_file(&temporary);
            Ok(Some(target))
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

#[derive(Debug)]
struct MediaCacheBudget {
    remaining_bytes: u64,
}

impl MediaCacheBudget {
    fn new() -> Self {
        Self {
            remaining_bytes: MAX_MEDIA_CACHE_BYTES_PER_OPERATION,
        }
    }

    fn can_copy(&self, bytes: u64) -> bool {
        bytes <= self.remaining_bytes
    }
}

fn stable_hash(value: &str) -> u64 {
    value
        .as_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

fn library_state(app: &AppHandle, stored_catalog: &Catalog) -> LibraryState {
    let cache_dir = media_cache_dir(app).ok();
    let include_showcase = preferences::PreferencesService::from_app(app)
        .and_then(|service| service.load())
        .map(|preferences| preferences.show_showcase_games)
        .unwrap_or(false);
    let presentation = presentation_catalog(stored_catalog, include_showcase);
    LibraryState {
        games: presentation
            .games
            .iter()
            // A hidden game keeps everything it had and is simply not projected.
            .filter(|game| !game.hidden)
            .map(|game| game_view(game, &presentation, cache_dir.as_deref()))
            .collect(),
    }
}

/// The library, reduced to what the store needs in order never to sell a game
/// twice. It is derived from exactly the rows `get_library` returns — the same
/// catalog handle, read through the same projection — so the store and the
/// library can never disagree about what is owned.
fn owned_library_games(app: &AppHandle, state: &AppState) -> Result<Vec<store::OwnedGame>, String> {
    let catalog = state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?;
    Ok(library_state(app, &catalog)
        .games
        .into_iter()
        .map(|game| store::OwnedGame {
            id: game.id,
            title: game.title,
        })
        .collect())
}

/// Artwork carried over from a Store card. These are frontend asset routes,
/// not filesystem paths, so they are stored beside the record rather than in
/// the media cache and are handed to the WebView unchanged.
const STORE_COVER_URL_KEY: &str = "storeCoverUrl";
const STORE_HERO_URL_KEY: &str = "storeHeroUrl";
const STORE_LANDSCAPE_URL_KEY: &str = "storeLandscapeUrl";

/// Only a rooted, relative asset route is accepted: a record must never turn
/// into a request for an arbitrary origin.
fn store_artwork_url(game: &Game, key: &str) -> Option<String> {
    let value = game.extra.get(key)?.as_str()?.trim();
    (value.starts_with('/') && !value.starts_with("//")).then(|| value.to_string())
}

/// Whether one way of starting this game could work right now.
///
/// Each arm asks the cheapest authoritative question for its kind, and none of
/// them stats the filesystem: this runs once per way of starting per rendered
/// tile, and a library is thousands of tiles.
fn target_launchable(target: &LaunchTarget, game: &Game, catalog: &Catalog) -> bool {
    match target {
        // A Steam URI can still be launched after an uninstall, but that
        // would hand users a dead-end client error. The source refresh is
        // the cheap, authoritative state boundary; no filesystem stat per
        // rendered card is needed here.
        LaunchTarget::Steam { .. } => game.installation_path.is_some(),
        // The background pass marks a card whose program is gone; the mark is
        // read here instead of the disk.
        LaunchTarget::Direct => {
            !game.id.starts_with("showcase-") && !moved_games::marked_missing(game)
        }
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } if is_wine_runner_id(runner_id) => {
            !moved_games::marked_missing(game)
                && catalog
                    .wine_profile(profile_id)
                    .is_some_and(|profile| profile.enabled)
                && catalog.wine_inventory_entry(profile_id, game_ref).is_some()
                && cfg!(target_os = "macos")
                && !cfg!(feature = "app-store")
        }
        // Winlator is the Android answer to the same question Wine answers
        // on macOS, and the same two host-private records have to be there.
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } if runner_id == WINLATOR_RUNNER_ID => {
            cfg!(target_os = "android")
                && game_detail::winlator_game_launchable(catalog, profile_id, game_ref)
        }
        // A console emulator answers the same two questions: is its profile
        // still here and enabled, and does its private ROM record exist.
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } if is_console_runner_id(runner_id) => {
            cfg!(target_os = "android")
                && game_detail::console_game_launchable(catalog, profile_id, game_ref)
        }
        // A third-party runner answers the same two questions as the native
        // ones: is the profile that owns this game still here and enabled,
        // and does its host-private inventory record exist. The profile also
        // has to belong to the plugin the card names, so a card left behind
        // by one runner cannot be launched through another's profile.
        //
        // This used to be a flat `false`, from before the WIT host could
        // resolve a typed intent and its grants. It can
        // (`runner_host::prepare_runner_launch`), and `launch_game` has
        // routed to it for a while — so the card was saying "no" about a
        // path that works, which both killed Play and dropped every
        // third-party runner game out of the "Play Next" shelf.
        //
        // Deliberately *not* checked here: that the plugin is installed and
        // its component still compiles. The launch re-resolves the package
        // and refuses if it cannot, while asking per rendered card would
        // put a component probe behind every tile in the library.
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } => {
            catalog
                .runner_profile(profile_id)
                .is_some_and(|profile| profile.enabled && profile.plugin_id == *runner_id)
                && catalog
                    .runner_inventory_entry(profile_id, game_ref)
                    .is_some()
        }
        // A connected-store game is launchable only where that store's own
        // client is installed. Xbox and Instant Gaming have no client to
        // hand a launch to at all, so they are never launchable.
        // Same rule the detail page applies, through the same helper: the
        // client has to be here *and* not be telling us the game is still
        // missing.
        LaunchTarget::Provider { provider, .. } => {
            game_detail::provider_game_launchable(game, provider)
        }
    }
}

/// One way to start a game, as the WebView is told about it.
///
/// `id` is opaque and derived from the launch target's own content, never an
/// index: the list is rebuilt on every render, and an index would quietly mean
/// something else if a profile were removed between the card being drawn and
/// Play being pressed. The target itself never crosses the boundary — it is
/// launch data, and the host resolves the id back against its own catalog.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchOptionView {
    id: String,
    label: String,
    launchable: bool,
    /// Whether the game runs on another machine rather than this one.
    ///
    /// This is what lets a card say "Play" for a game that ships no build for
    /// this OS: the build runs where it is supported, and this machine is only
    /// the screen. It is deliberately narrower than "launchable" — a store
    /// game can be launchable because its client is installed, which says
    /// nothing about whether a build exists for this platform.
    remote: bool,
}

/// Whether this way of starting a game runs it somewhere else. Only a profile
/// the user set to launch streams does, and the mode is read from the profile
/// rather than the target, because the target is the same shape either way.
fn launch_target_is_remote(target: &LaunchTarget, catalog: &Catalog) -> bool {
    match target {
        LaunchTarget::Runner { profile_id, .. } => {
            catalog.runner_profile(profile_id).is_some_and(|profile| {
                profile.settings.launch_mode == catalog::RunnerLaunchMode::Stream
            })
        }
        LaunchTarget::Direct | LaunchTarget::Steam { .. } | LaunchTarget::Provider { .. } => false,
    }
}

/// Every way to start a game, the card's own first.
fn launch_targets_of(game: &Game) -> impl Iterator<Item = &LaunchTarget> {
    std::iter::once(&game.launch_target).chain(game.alternate_launch_targets.iter())
}

/// The consoles a game is for, from what the catalog actually holds: the
/// system an emulator profile was set up for, the console Ryujinx emulates,
/// and Xbox for an entitlement the Xbox store reported. Any way of starting the
/// game counts, so a Switch game that can also be streamed is still one.
fn systems_of(game: &Game, catalog: &Catalog) -> Vec<String> {
    let mut systems = BTreeSet::new();
    if game.source == GameSource::Xbox {
        systems.insert("xbox");
    }
    for target in launch_targets_of(game) {
        let LaunchTarget::Runner {
            runner_id,
            profile_id,
            ..
        } = target
        else {
            continue;
        };
        if is_console_runner_id(runner_id)
            && let Some(profile) = catalog.console_profile(profile_id)
        {
            systems.insert(profile.system.slug());
        } else if runner_id == catalog::RYUJINX_RUNNER_ID {
            systems.insert("switch");
        }
    }
    systems.into_iter().map(str::to_owned).collect()
}

fn launch_option_id(target: &LaunchTarget) -> String {
    let encoded = serde_json::to_string(target).unwrap_or_default();
    let mut digest = Sha256::new();
    digest.update(encoded.as_bytes());
    format!("launch-{}", &format!("{:x}", digest.finalize())[..16])
}

/// Resolve the handle a WebView sent back to the launch it names, or nothing.
/// Only this game's own ways of starting are ever considered, so a handle
/// copied from another card names nothing here.
fn launch_target_for_option(game: &Game, option_id: &str) -> Option<LaunchTarget> {
    launch_targets_of(game)
        .find(|target| launch_option_id(target) == option_id)
        .cloned()
}

/// What to call one way of starting a game, in the player's terms: where it
/// runs, not how. A runner's own profile name is the best answer it has —
/// "Moonlight" says more than "third-party runner".
fn launch_option_label(target: &LaunchTarget, catalog: &Catalog) -> String {
    match target {
        LaunchTarget::Direct => "This computer".into(),
        LaunchTarget::Steam { .. } => "Steam".into(),
        // On a phone, an Epic game Orivo installed runs right here, through
        // Winlator; on macOS, only games Orivo installed as Windows builds run
        // through Whisky / D3DMetal (native Mac Epic games still use Epic).
        LaunchTarget::Provider { provider, app_ref }
            if launcher::orivo_installs_on_this_device(provider) =>
        {
            if cfg!(target_os = "android") {
                "This phone · Winlator".into()
            } else if epic_android::parse_app_ref(app_ref)
                .is_some_and(|(_, _, app_name)| epic_macos::record(&app_name).is_some())
            {
                "Whisky · D3DMetal".into()
            } else {
                "Epic Games".into()
            }
        }
        LaunchTarget::Provider { provider, .. } if provider == android_games::PROVIDER => {
            "This phone".into()
        }
        LaunchTarget::Provider { provider, .. } => sources::SourceProvider::from_token(provider)
            .map(|provider| provider.label().to_owned())
            .unwrap_or_else(|| "Its store".into()),
        LaunchTarget::Runner {
            runner_id,
            profile_id,
            ..
        } => {
            if runner_id == WINE_STAGING_RUNNER_ID {
                return "Wine-Staging".into();
            }
            if runner_id == WHISKY_RUNNER_ID {
                return "Whisky".into();
            }
            catalog
                .runner_profile(profile_id)
                .map(|profile| profile.display_name.clone())
                .or_else(|| {
                    catalog
                        .wine_profile(profile_id)
                        .map(|profile| profile.display_name.clone())
                })
                .unwrap_or_else(|| "Another runner".into())
        }
    }
}

/// Every way a card offers to start its game: its own targets, then — on a
/// phone that knows the player's PC — a stream from that PC through Moonlight,
/// and for an Epic game not yet downloaded, the download itself, so one menu
/// answers both "play it here" and "play it from my PC".
fn launch_options_of(game: &Game, catalog: &Catalog) -> Vec<LaunchOptionView> {
    let mut options: Vec<LaunchOptionView> = launch_targets_of(game)
        .map(|target| LaunchOptionView {
            id: launch_option_id(target),
            label: launch_option_label(target, catalog),
            launchable: target_launchable(target, game, catalog),
            remote: launch_target_is_remote(target, catalog),
        })
        .collect();
    if cfg!(target_os = "ios") && ios_app::remembered(&game.id).is_some() {
        options.push(LaunchOptionView {
            id: ios_app::PLAY_OPTION.into(),
            label: "iPhone & iPad version".into(),
            launchable: true,
            remote: false,
        });
    }
    if let Some(label) = moonlight_android::stream_label(game) {
        let downloadable = matches!(
            &game.launch_target,
            LaunchTarget::Provider { provider, .. } if launcher::orivo_installs_on_this_device(provider)
        ) && game_detail::install_state_of(game) == game_detail::InstallStateView::NotInstalled;
        if downloadable {
            options.push(LaunchOptionView {
                id: moonlight_android::INSTALL_ON_PHONE_OPTION.into(),
                label: "Download to this phone".into(),
                launchable: true,
                remote: false,
            });
        }
        options.push(LaunchOptionView {
            id: moonlight_android::STREAM_OPTION.into(),
            label,
            launchable: true,
            remote: true,
        });
    }
    options
}

fn game_view(game: &Game, catalog: &Catalog, cache_dir: Option<&Path>) -> GameView {
    let launch_options = launch_options_of(game, catalog);
    // Wallpapers the user deliberately chose on the detail page. Each role is
    // independent: the background never overrides a card cover and vice versa.
    let home_image = media_source_url(game.home_image_path.as_deref(), cache_dir);
    let landscape_image = media_source_url(game.landscape_image_path.as_deref(), cache_dir);
    let local_hero = media_source_url(game.artwork_path.as_deref(), cache_dir)
        .or_else(|| store_artwork_url(game, STORE_HERO_URL_KEY));
    let local_cover = media_source_url(game.cover_path.as_deref(), cache_dir)
        .or_else(|| store_artwork_url(game, STORE_COVER_URL_KEY));
    let store_landscape = store_artwork_url(game, STORE_LANDSCAPE_URL_KEY);
    // Steam exposes distinct artwork roles for its library. Its landscape
    // capsule is the publisher's official branded wallpaper, while the wide
    // library hero belongs to the selected horizontal card. Do not reuse a
    // low-resolution `header.jpg` for all three positions: it both looks soft
    // as a wallpaper and makes the selected card collapse into the background.
    let steam_wallpaper = steam_store_asset_url(game, "capsule_616x353.jpg");
    let steam_cover = steam_store_asset_url(game, "library_600x900.jpg");
    let steam_landscape = steam_store_asset_url(game, "library_hero.jpg");
    // The one Steam asset published without the title burned into it: the
    // client composites `logo.png` over it rather than shipping it pre-branded.
    // That makes it the right wallpaper now that Orivo draws the logo itself.
    let steam_clean_hero = steam_landscape.clone();
    // The wordmark, on transparency, to be drawn over the scene.
    let steam_logo = steam_store_asset_url(game, "logo.png");
    let source_logo = source_asset_url(game, catalog::SOURCE_LOGO_URL_KEY);
    // A wordmark the user reset outranks both: it is the one they asked for.
    let local_logo = media_source_url(game.logo_path.as_deref(), cache_dir);
    // Artwork a connected store published for its own game, already held to
    // that provider's host allowlist when the sync persisted it.
    let source_cover = source_asset_url(game, catalog::SOURCE_COVER_URL_KEY);
    let source_hero = source_asset_url(game, catalog::SOURCE_HERO_URL_KEY);
    let source_landscape = source_asset_url(game, catalog::SOURCE_LANDSCAPE_URL_KEY);
    let host_platform = current_host_platform();
    let supported_platforms = supported_platforms(game);
    let compatible_with_host = host_compatibility(host_platform, &supported_platforms);
    GameView {
        id: game.id.clone(),
        title: game.title.clone(),
        description: game.description.clone().unwrap_or_default(),
        metadata: game
            .metadata
            .clone()
            .unwrap_or_else(|| "Ready to play".into()),
        developer: developer_of(game),
        genre: genre_for_game(game),
        source: match &game.launch_target {
            LaunchTarget::Runner { runner_id, .. } if is_wine_runner_id(runner_id) => "wine",
            LaunchTarget::Direct
            | LaunchTarget::Steam { .. }
            | LaunchTarget::Runner { .. }
            | LaunchTarget::Provider { .. } => match &game.source {
                GameSource::Steam => "steam",
                GameSource::Local => "local",
                // Every connected store answers with its own provider token, so
                // the badge, the Sources list and the launch target can never
                // name the same game differently.
                connected => connected.provider_token().unwrap_or("local"),
            },
        }
        .into(),
        runner: match &game.launch_target {
            LaunchTarget::Runner { runner_id, .. } => runner_id.clone(),
            LaunchTarget::Direct | LaunchTarget::Steam { .. } | LaunchTarget::Provider { .. } => {
                String::new()
            }
        },
        systems: systems_of(game, catalog),
        // A wallpaper the player picked outranks everything. After that the
        // scene prefers art with no title burned into it — the capsule is the
        // publisher's branded key art and only stands in when nothing cleaner
        // exists.
        hero_url: home_image
            .or_else(|| steam_clean_hero.clone())
            .or_else(|| source_hero.clone())
            .or_else(|| steam_wallpaper.clone())
            .or_else(|| local_hero.clone()),
        logo_url: local_logo
            .or(steam_logo)
            .or(source_logo)
            .unwrap_or_default(),
        cover_url: local_cover
            .clone()
            .or_else(|| steam_cover.clone())
            .or_else(|| source_cover.clone())
            .or_else(|| local_hero.clone())
            .or_else(|| steam_wallpaper.clone())
            .or_else(|| source_hero.clone()),
        landscape_url: landscape_image
            // A wallpaper picked in the Store outranks anything a provider
            // published, because it is the one the player chose by hand.
            .or_else(|| store_landscape)
            .or_else(|| steam_landscape)
            .or_else(|| source_landscape.clone())
            .or_else(|| local_hero.clone())
            .or_else(|| steam_wallpaper.clone())
            .or_else(|| source_hero.clone())
            .or_else(|| local_cover.clone())
            .or(steam_cover),
        last_played_at: game.last_played_at.clone().unwrap_or_default(),
        play_time_seconds: game.play_time_seconds,
        launchable: launch_options.iter().any(|option| option.launchable),
        launch_options,
        host_platform: host_platform.into(),
        supported_platforms,
        compatible_with_host,
        wine_attachable: cfg!(target_os = "macos") && is_local_direct_windows_game(game),
        install_state: game_detail::install_state_of(game),
        install_percent: game_detail::install_percent_of(game),
        mac_compatibility: game_detail::mac_compatibility_of(game),
        missing: moved_games::marked_missing(game),
    }
}

/// This is the machine actually running Orivo, not a Steam account preference.
/// Steam's Store flags only declare native support; they do not promise that a
/// title will work through compatibility layers such as Proton.
fn current_host_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        "linux" => "linux",
        _ => "other",
    }
}

/// The same machine, named the way a sentence names it: "Runs natively on
/// Windows", never "Runs natively on windows" and never a guess about macOS.
fn current_host_platform_label() -> &'static str {
    match current_host_platform() {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        _ => "this machine",
    }
}

/// The studio, if a store named one.
///
/// The bare `developer` key is read too, only because the detail page has
/// always read it. Nothing writes it today — every `extra` key Orivo persists
/// is namespaced — so it is a courtesy to a hand-edited catalog, not a
/// migration path.
fn developer_of(game: &Game) -> String {
    game.extra
        .get(catalog::SOURCE_DEVELOPER_KEY)
        .or_else(|| game.extra.get("developer"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|developer| !developer.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Every platform this game is known to ship a build for.
///
/// Two stores answer, in their own keys and their own vocabulary-sharing
/// tokens: Steam through its store metadata, and any connected store that
/// publishes a platform matrix through the connector. Reading only the Steam
/// key is what left the library's Platform mode empty for an Epic or GOG
/// library — the answers were in the catalog, and the view model dropped them.
fn supported_platforms(game: &Game) -> Vec<String> {
    let steam = (game.source == GameSource::Steam)
        .then(|| game.extra.get(catalog::STEAM_STORE_PLATFORMS_KEY))
        .flatten();
    let mut platforms = Vec::new();
    for platform in steam
        .into_iter()
        .chain(game.extra.get(catalog::SOURCE_PLATFORMS_KEY))
        .filter_map(serde_json::Value::as_array)
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|platform| matches!(*platform, "windows" | "macos" | "linux"))
    {
        // First-seen order, not sorted: `dedup` alone would keep the second
        // "windows" when both keys answer, and file the same game twice.
        if !platforms.iter().any(|seen| seen == platform) {
            platforms.push(platform.to_owned());
        }
    }
    platforms
}

/// Whether the store's platform matrix puts this game on the machine actually
/// running Orivo. Only a non-empty matrix can answer; `None` means "never
/// told", never "no". Every source that published a matrix is judged the same
/// way — Steam's store flags, an Epic entitlement list, a GOG connector answer
/// — because the question is about the game and this host, not about Steam.
fn host_compatibility(host_platform: &str, supported: &[String]) -> Option<bool> {
    (matches!(host_platform, "windows" | "macos" | "linux") && !supported.is_empty())
        .then(|| supported.iter().any(|platform| platform == host_platform))
}

/// All remote artwork URLs are derived from a validated numeric Steam AppID,
/// never taken from a Steam response. This narrow host is explicitly allowed
/// in the app CSP and lets a newly synced, non-installed library paint without
/// downloading thousands of images into the local cache first.
fn steam_store_asset_url(game: &Game, asset: &str) -> Option<String> {
    match &game.launch_target {
        LaunchTarget::Steam { app_id } if *app_id > 0 => Some(format!(
            "https://cdn.cloudflare.steamstatic.com/steam/apps/{app_id}/{asset}"
        )),
        LaunchTarget::Steam { .. }
        | LaunchTarget::Direct
        | LaunchTarget::Runner { .. }
        | LaunchTarget::Provider { .. } => None,
    }
}

/// The Library counterpart of the detail projection's rule: a connected store's
/// artwork URL is returned only when it is still an absolute HTTPS URL. The
/// host allowlist was applied when the sync wrote it; this guards a record that
/// predates the check or was edited on disk.
fn source_asset_url(game: &Game, key: &str) -> Option<String> {
    let url = game.extra.get(key)?.as_str()?;
    (url.starts_with("https://") && !url.chars().any(char::is_control)).then(|| url.to_owned())
}

fn genre_for_game(game: &Game) -> String {
    if let Some(genre) = game
        .extra
        .get(catalog::STEAM_STORE_GENRE_KEY)
        .or_else(|| game.extra.get(catalog::SOURCE_GENRE_KEY))
        .and_then(serde_json::Value::as_str)
        .filter(|genre| !genre.trim().is_empty())
    {
        return genre.to_string();
    }

    match game_key(&game.title).as_str() {
        "eldenring" | "baldursgate3" | "thewitcher3" => "RPG",
        "cyberpunk2077" => "Action RPG",
        "hadesii" => "Roguelike",
        "reddeadredemption2" | "horizonforbiddenwest" => "Adventure",
        "godofwar" | "astroduel2" => "Action",
        "unrailed" => "Co-op",
        _ => "Library",
    }
    .into()
}

/// The fixed rail is a visual fixture, not persisted user data. Local records
/// of matching games retain their launch configuration while borrowing the
/// bundled editorial artwork. Steam records replace a matching fixture whole:
/// their Store artwork, source badge and no-session state must stay authentic.
fn presentation_catalog(stored_catalog: &Catalog, include_showcase: bool) -> Catalog {
    // The bundled demo (showcase) games are a debug fixture, off by default so a
    // real library shows only the user's own games.
    let mut presentation = showcase_catalog();
    if !include_showcase {
        presentation.games.clear();
    }
    // Profiles and the private executable inventory do not change rail
    // presentation, but they let runner cards derive a safe launchable state
    // without projecting a path across IPC.
    presentation.wine_profiles = stored_catalog.wine_profiles.clone();
    presentation.wine_inventory = stored_catalog.wine_inventory.clone();
    presentation.winlator_profiles = stored_catalog.winlator_profiles.clone();
    presentation.winlator_inventory = stored_catalog.winlator_inventory.clone();
    presentation.console_profiles = stored_catalog.console_profiles.clone();
    presentation.console_inventory = stored_catalog.console_inventory.clone();
    // Third-party runners answer the same question from the same two records,
    // and they were missing here: their cards used to report a hardcoded "not
    // launchable", so nothing needed them. Once that became a real question,
    // every third-party runner game in the library answered it with "no" —
    // the profile and the record exist, just not in the catalog the view was
    // being built against.
    presentation.runner_profiles = stored_catalog.runner_profiles.clone();
    presentation.runner_inventory = stored_catalog.runner_inventory.clone();

    // An explicit Direct → Wine association keeps the original local record
    // for a reversible fallback, but the library should surface one card.
    // If the profile is deleted, its inventory and runner card disappear and
    // this filtering naturally stops on the next reload.
    let associated_direct_ids = stored_catalog
        .wine_inventory
        .iter()
        .filter_map(|entry| {
            let has_runner_card = stored_catalog.games.iter().any(|game| {
                matches!(
                    &game.launch_target,
                    LaunchTarget::Runner {
                        runner_id,
                        profile_id,
                        game_ref,
                    } if is_wine_runner_id(runner_id)
                        && profile_id == &entry.profile_id
                        && game_ref == &entry.game_ref
                )
            });
            has_runner_card
                .then_some(entry.origin_direct_game_id.as_deref())
                .flatten()
        })
        .collect::<BTreeSet<_>>();

    for local_game in &stored_catalog.games {
        if associated_direct_ids.contains(local_game.id.as_str())
            && is_local_direct_windows_game(local_game)
        {
            continue;
        }
        if let Some(showcase_game) = presentation
            .games
            .iter_mut()
            .find(|showcase_game| game_key(&showcase_game.title) == game_key(&local_game.title))
        {
            if local_game.source == GameSource::Steam {
                *showcase_game = local_game.clone();
                continue;
            }
            let mut merged = local_game.clone();
            merged.description = local_game
                .description
                .clone()
                .or_else(|| showcase_game.description.clone());
            merged.metadata = local_game
                .metadata
                .clone()
                .or_else(|| showcase_game.metadata.clone());
            merged.artwork_path = showcase_game.artwork_path.clone();
            merged.cover_path = showcase_game.cover_path.clone();
            if merged.last_played_at.is_none() {
                merged.last_played_at = showcase_game.last_played_at.clone();
            }
            if merged.play_time_seconds == 0 {
                merged.play_time_seconds = showcase_game.play_time_seconds;
            }
            *showcase_game = merged;
        } else {
            presentation.games.push(local_game.clone());
        }
    }

    // A local record with no discovered or fetched artwork borrows the bundled
    // plate whose title matches its own (case-insensitive, loose). One with no
    // match keeps its empty slots, so the frontend draws its own generated
    // per-game fallback instead of every such card sharing one image. This is
    // presentation-only: the stored record is untouched, so the post-import
    // artwork search still sees the gap and can fill it with real art.
    for game in &mut presentation.games {
        if game.source != GameSource::Local
            || (game.cover_path.is_some() && game.artwork_path.is_some())
        {
            continue;
        }
        let Some(matched) = bundled_artwork_for_title(&game.title) else {
            continue;
        };
        let cover = matched.cover.clone();
        let hero = matched.hero.clone();
        if game.cover_path.is_none() {
            game.cover_path = cover.clone().or_else(|| hero.clone()).map(PathBuf::from);
        }
        if game.artwork_path.is_none() {
            game.artwork_path = hero.or(cover).map(PathBuf::from);
        }
    }

    presentation
}

fn showcase_catalog() -> Catalog {
    Catalog {
        schema_version: catalog::CURRENT_SCHEMA_VERSION,
        games: vec![
            showcase_game(
                "elden-ring",
                "Elden Ring",
                "A vast world full of mystery and peril. What will you discover?",
                "Achievements 67/82",
                "2 days ago",
                128,
                "elden-ring.jpg",
                Some("elden-ring-wallpaper.jpg"),
            ),
            showcase_game(
                "cyberpunk-2077",
                "Cyberpunk 2077",
                "Night City is yours for the taking. Choose your legend.",
                "Achievements 41/57",
                "5 days ago",
                85,
                "cyberpunk-2077.jpg",
                Some("cyberpunk-2077.webp"),
            ),
            showcase_game(
                "baldurs-gate-3",
                "Baldur's Gate 3",
                "Gather your party and return to the Forgotten Realms.",
                "Achievements 39/54",
                "1 week ago",
                97,
                "baldurs-gate-3.jpg",
                Some("baldurs-gate-3.jpg"),
            ),
            showcase_game(
                "hades-2",
                "Hades II",
                "Defy the Titan of Time beneath a moonlit underworld.",
                "Achievements 26/50",
                "1 week ago",
                51,
                "hades-2.jpg",
                Some("hades-2.jpg"),
            ),
            showcase_game(
                "red-dead-redemption-2",
                "Red Dead Redemption 2",
                "Outlaws for life in a fading American frontier.",
                "Achievements 35/51",
                "2 weeks ago",
                110,
                "red-dead-redemption-2.jpg",
                Some("red-dead-redemption-2.jpg"),
            ),
            showcase_game(
                "the-witcher-3",
                "The Witcher 3",
                "Track monsters and chase the Wild Hunt across the Continent.",
                "Achievements 56/78",
                "3 weeks ago",
                200,
                "the-witcher-3-wild-hunt.jpg",
                Some("the-witcher-3-wild-hunt.jpg"),
            ),
            showcase_game(
                "horizon-forbidden-west",
                "Horizon Forbidden West",
                "Explore a vibrant frontier ruled by colossal machines.",
                "Achievements 33/59",
                "1 month ago",
                68,
                "horizon-forbidden-west.jpg",
                Some("horizon-forbidden-west.jpg"),
            ),
            showcase_game(
                "god-of-war",
                "God of War",
                "A deeply personal journey through the Norse realms.",
                "Achievements 28/37",
                "1 month ago",
                120,
                "god-of-war.jpg",
                Some("god-of-war.jpg"),
            ),
            showcase_game(
                "unrailed",
                "Unrailed!",
                "Build a railway together before the runaway train reaches the end.",
                "Local co-op • Railway 18",
                "2 months ago",
                24,
                "unrailed.jpg",
                None,
            ),
            showcase_game(
                "astro-duel-2",
                "Astro Duel 2",
                "A high-speed space battle where pilots jump between ship and body.",
                "Versus • Campaign",
                "2 months ago",
                12,
                "astro-duel-2.jpg",
                None,
            ),
        ],
        wine_profiles: Vec::new(),
        wine_inventory: Vec::new(),
        winlator_profiles: Vec::new(),
        winlator_inventory: Vec::new(),
        console_profiles: Vec::new(),
        console_inventory: Vec::new(),
        runner_profiles: Vec::new(),
        runner_inventory: Vec::new(),
        plugin_grants: Vec::new(),
        unreadable_games: Vec::new(),
        extra: BTreeMap::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn showcase_game(
    id: &str,
    title: &str,
    description: &str,
    metadata: &str,
    last_played_at: &str,
    hours: u64,
    cover_file: &str,
    hero_file: Option<&str>,
) -> Game {
    // The selected card intentionally echoes the cinematic Elden Ring scene,
    // matching the reference selector rather than showing a logo-heavy box art.
    let cover_path = if id == "elden-ring" {
        PathBuf::from("/media/igdb/heroes/elden-ring-wallpaper.jpg")
    } else {
        PathBuf::from(format!("/media/igdb/covers/{cover_file}"))
    };
    let artwork_path = hero_file
        .map(|file| PathBuf::from(format!("/media/igdb/heroes/{file}")))
        .or_else(|| Some(cover_path.clone()));

    Game {
        id: format!("showcase-{id}"),
        title: title.into(),
        executable_path: Some(PathBuf::from(format!("showcase://{id}"))),
        source: GameSource::Local,
        source_id: None,
        launch_target: LaunchTarget::Direct,
        alternate_launch_targets: Vec::new(),
        installation_path: None,
        working_directory: None,
        arguments: Vec::new(),
        description: Some(description.into()),
        metadata: Some(metadata.into()),
        artwork_path,
        artwork_source_path: None,
        cover_path: Some(cover_path),
        cover_source_path: None,
        home_image_path: None,
        landscape_image_path: None,
        logo_path: None,
        hidden: false,
        hero_video_path: None,
        last_played_at: Some(last_played_at.into()),
        play_time_seconds: hours * 3_600,
        extra: BTreeMap::new(),
    }
}

fn game_key(title: &str) -> String {
    title
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The bundled IGDB artwork manifest shipped with the app. It names the titles
/// whose covers and heroes exist as `/media/igdb` public assets.
const BUNDLED_ARTWORK_MANIFEST: &str = include_str!("../../assets/igdb/sources.json");

/// One bundled title from the manifest, keyed by its normalized title.
struct BundledArtwork {
    key: String,
    cover: Option<String>,
    hero: Option<String>,
}

fn bundled_artwork_index() -> &'static [BundledArtwork] {
    static INDEX: OnceLock<Vec<BundledArtwork>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let Ok(manifest) = serde_json::from_str::<serde_json::Value>(BUNDLED_ARTWORK_MANIFEST)
        else {
            return Vec::new();
        };
        let file_of = |asset: &serde_json::Value, slot: &str| {
            asset
                .get(slot)
                .and_then(|slot| slot.get("file"))
                .and_then(serde_json::Value::as_str)
                .filter(|file| !file.contains("..") && !file.contains('\\'))
                .map(|file| format!("/media/igdb/{file}"))
        };
        manifest
            .get("assets")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|asset| {
                let title = asset.get("title").and_then(serde_json::Value::as_str)?;
                let key = game_key(title);
                (!key.is_empty()).then(|| BundledArtwork {
                    key,
                    cover: file_of(asset, "cover"),
                    hero: file_of(asset, "hero"),
                })
            })
            .collect()
    })
}

/// Case-insensitive, punctuation-free title lookup with a loose containment
/// fallback, so an executable-style name ("EldenRing", "witcher3") still finds
/// its bundled artwork. A containment match requires a stem of at least five
/// characters so a short junk title cannot alias onto a manifest entry.
fn bundled_artwork_for_title(title: &str) -> Option<&'static BundledArtwork> {
    const MIN_LOOSE_KEY: usize = 5;
    let key = game_key(title);
    if key.is_empty() {
        return None;
    }
    let index = bundled_artwork_index();
    if let Some(exact) = index.iter().find(|entry| entry.key == key) {
        return Some(exact);
    }
    index.iter().find(|entry| {
        let (short, long) = if entry.key.len() <= key.len() {
            (entry.key.as_str(), key.as_str())
        } else {
            (key.as_str(), entry.key.as_str())
        };
        short.len() >= MIN_LOOSE_KEY && long.contains(short)
    })
}

/// `pub(crate)` only so a sibling module's tests can reuse the fixtures below —
/// an `AppState` with nothing behind it but a temporary directory, above all.
/// Writing a second copy of that per module is how a test helper drifts from the
/// struct it builds.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// src/sentry.ts filters this refusal by its prefix; the player-facing text
    /// must stay the same.
    #[test]
    fn no_artwork_message_keeps_the_prefix_the_frontend_filters_on() {
        assert_eq!(
            no_artwork_message("Death Road to Canada-3611"),
            "No cover art was found for \u{201c}Death Road to Canada-3611\u{201d}."
        );
    }

    #[test]
    fn not_on_device_suffix_matches_the_frontend_filter() {
        // src/sentry.ts compares against this text to skip the report.
        assert_eq!(
            NOT_ON_DEVICE_SUFFIX,
            "is no longer on this device. Press Install to get it again."
        );
    }

    /// The Library's Source mode files a game by the runner it starts through,
    /// and its Platform mode by the console it is for. Both come out of the
    /// catalog — the runner a card's own launch names, the system its emulator
    /// profile was set up for — never out of text a plugin wrote.
    #[test]
    fn a_game_view_names_its_runner_and_the_consoles_it_is_for() {
        use catalog::{ConsoleEmulator, ConsoleEmulatorProfile, ConsoleSystem};

        let runner = |runner_id: &str, profile_id: &str| LaunchTarget::Runner {
            runner_id: runner_id.into(),
            game_ref: "game".into(),
            profile_id: profile_id.into(),
        };
        let mut catalog = Catalog::default();
        catalog.console_profiles.push(ConsoleEmulatorProfile {
            id: "snes".into(),
            display_name: "SNES (RetroArch)".into(),
            emulator: ConsoleEmulator::RetroArch,
            system: ConsoleSystem::Snes,
            rom_directories: Vec::new(),
            rom_trees: Vec::new(),
            enabled: true,
            last_imported_at: None,
        });

        let mut streamed = Game::from_executable("/bin/sh").unwrap();
        streamed.launch_target = runner("com.orivo.gamestream", "moonlight");
        let view = game_view(&streamed, &catalog, None);
        assert_eq!(view.runner, "com.orivo.gamestream");
        assert!(view.systems.is_empty());

        let mut emulated = Game::from_executable("/bin/sh").unwrap();
        emulated.launch_target = runner(catalog::RETROARCH_RUNNER_ID, "snes");
        assert_eq!(game_view(&emulated, &catalog, None).systems, vec!["snes"]);

        // A Switch game is one through any of its ways of starting.
        let mut switch = Game::from_executable("/bin/sh").unwrap();
        switch.alternate_launch_targets = vec![runner(catalog::RYUJINX_RUNNER_ID, "ryujinx")];
        let view = game_view(&switch, &catalog, None);
        assert_eq!(view.runner, "", "the card's own launch is direct");
        assert_eq!(view.systems, vec!["switch"]);

        let mut entitlement = Game::from_executable("/bin/sh").unwrap();
        entitlement.source = GameSource::Xbox;
        assert_eq!(game_view(&entitlement, &catalog, None).systems, vec!["xbox"]);

        // A profile that is gone says nothing rather than guessing a console.
        emulated.launch_target = runner(catalog::RETROARCH_RUNNER_ID, "deleted");
        assert!(game_view(&emulated, &catalog, None).systems.is_empty());
    }

    /// The WebView reads "Orivo lost focus" as "the game is on screen" only
    /// for a game Orivo started itself. A store's client is activated the
    /// moment it is asked, long before the game it was asked for exists.
    #[test]
    fn a_launch_names_whoever_puts_the_game_on_screen() {
        assert_eq!(
            launch_handoff(&LaunchTarget::Steam { app_id: 480 }),
            LaunchHandoff::Client
        );
        assert_eq!(
            launch_handoff(&LaunchTarget::Provider {
                provider: "epic".into(),
                app_ref: "d5241c:a1b2c3:Sugar".into(),
            }),
            LaunchHandoff::Client
        );
        assert_eq!(
            launch_handoff(&LaunchTarget::Direct),
            LaunchHandoff::Process
        );
        assert_eq!(
            launch_handoff(&LaunchTarget::Runner {
                runner_id: WINE_STAGING_RUNNER_ID.into(),
                game_ref: "game".into(),
                profile_id: "profile".into(),
            }),
            LaunchHandoff::Process
        );
    }

    #[test]
    fn only_a_launch_says_who_puts_the_game_on_screen() {
        let launch = LaunchResult {
            status: "Launching Spacewar".into(),
            handoff: Some(LaunchHandoff::Client),
        };
        assert_eq!(
            serde_json::to_value(launch).unwrap(),
            serde_json::json!({ "status": "Launching Spacewar", "handoff": "client" })
        );
        let install = LaunchResult {
            status: "Opening Steam to install Spacewar".into(),
            handoff: None,
        };
        assert_eq!(
            serde_json::to_value(install).unwrap(),
            serde_json::json!({ "status": "Opening Steam to install Spacewar" })
        );
    }

    /// Signing in with Google opens a popup. Refusing every one of them meant
    /// the button did nothing at all, which is not a safety property: the popup
    /// carries no Orivo capability either way.
    #[test]
    fn a_store_sign_in_may_open_an_identity_provider_popup() {
        let allow = |url: &str| may_open_source_auth_window(&Url::parse(url).unwrap());
        assert!(allow("https://accounts.google.com/o/oauth2/v2/auth"));
        assert!(allow("https://appleid.apple.com/auth/authorize"));
        // Not every scheme is a sign-in: only HTTPS may open a window at all.
        assert!(!allow("http://www.instant-gaming.com/en/"));
        assert!(!allow("file:///etc/passwd"));
    }

    /// A game the launcher has no manifest for must lose any install state a
    /// previous scan wrote, or a game uninstalled in Epic would stay "ready to
    /// play" in Orivo forever.
    #[test]
    fn an_epic_record_drops_install_state_the_launcher_no_longer_reports() {
        let mut catalog = Catalog::default();
        let mut game = Game::from_executable("/bin/sh").unwrap();
        game.id = "epic:not-installed-anywhere".into();
        game.source = GameSource::Epic;
        game.source_id = Some("notinstalledanywhere".into());
        game.extra.insert(
            catalog::SOURCE_INSTALLED_KEY.to_string(),
            serde_json::Value::Bool(true),
        );
        game.extra.insert(
            catalog::SOURCE_INSTALLING_KEY.to_string(),
            serde_json::Value::Bool(true),
        );
        game.extra.insert(
            catalog::SOURCE_INSTALL_PERCENT_KEY.to_string(),
            serde_json::Value::from(42u8),
        );
        catalog.games.push(game);

        assert!(apply_epic_install_state(&mut catalog));
        let game = &catalog.games[0];
        assert!(!game.extra.contains_key(catalog::SOURCE_INSTALLED_KEY));
        assert!(!game.extra.contains_key(catalog::SOURCE_INSTALLING_KEY));
        assert!(!game.extra.contains_key(catalog::SOURCE_INSTALL_PERCENT_KEY));
        // A second pass has nothing left to change, so opening the Library
        // twice must not rewrite the catalog file twice.
        assert!(!apply_epic_install_state(&mut catalog));
    }

    #[test]
    fn a_non_epic_record_is_never_touched_by_the_epic_manifest_scan() {
        let mut catalog = Catalog::default();
        let mut game = Game::from_executable("/bin/sh").unwrap();
        game.installation_path = Some(PathBuf::from("/Applications"));
        catalog.games.push(game);

        assert!(!apply_epic_install_state(&mut catalog));
        assert_eq!(
            catalog.games[0].installation_path.as_deref(),
            Some(Path::new("/Applications"))
        );
        assert!(catalog.games[0].extra.is_empty());
    }

    #[test]
    fn an_extra_key_is_written_once_and_removed_when_it_stops_being_reported() {
        let mut game = Game::from_executable("/bin/sh").unwrap();

        assert!(set_or_remove_extra(
            &mut game,
            "k",
            Some(serde_json::Value::from(7u8))
        ));
        assert!(!set_or_remove_extra(
            &mut game,
            "k",
            Some(serde_json::Value::from(7u8))
        ));
        assert!(set_or_remove_extra(
            &mut game,
            "k",
            Some(serde_json::Value::from(8u8))
        ));
        assert!(set_or_remove_extra(&mut game, "k", None));
        assert!(!set_or_remove_extra(&mut game, "k", None));
    }

    /// The Activity shelves hand `lastPlayedAt` to `Date.parse`, so the only
    /// thing that matters is that the host writes the form it reads.
    #[test]
    fn a_launch_timestamp_is_rfc3339_utc() {
        assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339_utc(1_000_000_000), "2001-09-09T01:46:40Z");
        assert_eq!(rfc3339_utc(1_792_000_000), "2026-10-14T17:46:40Z");
        assert_eq!(rfc3339_utc(4_102_444_799), "2099-12-31T23:59:59Z");
        let now = now_rfc3339();
        assert_eq!(now.len(), 20);
        assert!(now.ends_with('Z') && now.as_bytes()[10] == b'T');
    }

    #[test]
    fn a_session_shorter_than_ten_seconds_is_a_failed_start() {
        assert_eq!(countable_session_seconds(Duration::from_secs(0)), None);
        assert_eq!(countable_session_seconds(Duration::from_millis(9_999)), None);
        assert_eq!(countable_session_seconds(Duration::from_secs(10)), Some(10));
        assert_eq!(
            countable_session_seconds(Duration::from_millis(3_600_900)),
            Some(3_600)
        );
    }

    #[test]
    fn a_play_record_stamps_the_date_and_adds_only_session_time() {
        let mut played = Game::from_executable("/bin/sh").unwrap();
        played.play_time_seconds = 600;
        let mut other = Game::from_executable("/bin/ls").unwrap();
        other.play_time_seconds = 42;
        let id = played.id.clone();
        let mut catalog = Catalog::default();
        catalog.games.push(played);
        catalog.games.push(other);

        // A launch alone dates the game and leaves its time as it was.
        assert!(apply_play_record(&mut catalog, &id, "2026-10-25T10:00:00Z", None));
        assert_eq!(
            catalog.games[0].last_played_at.as_deref(),
            Some("2026-10-25T10:00:00Z")
        );
        assert_eq!(catalog.games[0].play_time_seconds, 600);

        // A finished session adds to what is there.
        assert!(apply_play_record(&mut catalog, &id, "2026-10-25T11:00:00Z", Some(3_000)));
        assert_eq!(
            catalog.games[0].last_played_at.as_deref(),
            Some("2026-10-25T11:00:00Z")
        );
        assert_eq!(catalog.games[0].play_time_seconds, 3_600);

        // The other game, and an id that is not in the catalog, are untouched.
        assert!(catalog.games[1].last_played_at.is_none());
        assert_eq!(catalog.games[1].play_time_seconds, 42);
        assert!(!apply_play_record(&mut catalog, "missing", "2026-10-25T12:00:00Z", Some(5)));
    }

    #[test]
    fn showcase_is_stable_and_never_exposes_a_launch_target() {
        let showcase = showcase_catalog();
        assert_eq!(showcase.games.len(), 10);
        assert!(
            showcase
                .games
                .iter()
                .all(|game| game.id.starts_with("showcase-"))
        );
        assert!(showcase.games.iter().all(|game| {
            game.executable_path
                .as_ref()
                .is_some_and(|path| path.to_string_lossy().starts_with("showcase://"))
        }));
    }

    #[test]
    fn game_media_scheme_accepts_only_an_opaque_file_inside_its_own_directory() {
        // The three URL shapes the platforms produce for one minted preview.
        assert_eq!(
            game_media_requested_file("game-media:cover-abc123.jpg"),
            Some("cover-abc123.jpg")
        );
        assert_eq!(
            game_media_requested_file("game-media://localhost/cover-abc123.jpg"),
            Some("cover-abc123.jpg")
        );
        assert_eq!(
            game_media_requested_file("http://game-media.localhost/cover-abc123.jpg?v=2"),
            Some("cover-abc123.jpg")
        );

        for hostile in [
            "game-media:../../catalog.json",
            "game-media://localhost/..%2f..%2fcatalog.json",
            "game-media:/etc/passwd",
            "game-media:.hidden",
            "game-media:",
            "game-media://localhost/",
        ] {
            assert_eq!(game_media_requested_file(hostile), None, "{hostile}");
        }
    }

    #[test]
    fn media_range_requests_stay_inside_the_file_and_below_one_chunk() {
        assert_eq!(parse_media_byte_range("bytes=0-99", 1_000), Some((0, 99)));
        assert_eq!(
            parse_media_byte_range("bytes=990-", 1_000),
            Some((990, 999))
        );
        assert_eq!(parse_media_byte_range("bytes=-10", 1_000), Some((990, 999)));
        // A clamped end is a legal short answer and bounds the response size.
        assert_eq!(
            parse_media_byte_range("bytes=0-", 64 * 1_024 * 1_024),
            Some((0, MAX_MEDIA_RANGE_CHUNK_BYTES - 1))
        );
        for unusable in [
            "bytes=1000-1200",
            "bytes=500-100",
            "bytes=0-10,20-30",
            "items=0-10",
            "bytes=-",
            "bytes=abc-def",
        ] {
            assert_eq!(parse_media_byte_range(unusable, 1_000), None, "{unusable}");
        }
    }

    #[test]
    fn cached_media_name_is_stable_without_leaking_the_source_path() {
        let first = stable_hash("/Games/Example.app/Contents/MacOS/Example");
        let second = stable_hash("/Games/Example.app/Contents/MacOS/Example");
        assert_eq!(first, second);
        assert_ne!(
            first,
            stable_hash("/Games/Another.app/Contents/MacOS/Another")
        );
    }

    #[test]
    fn cache_media_respects_its_budget_before_publishing_an_asset() {
        let root = std::env::temp_dir().join(format!(
            "orivo-media-budget-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cache_dir = root.join("cache");
        let source = root.join("source.jpg");
        fs::create_dir_all(&cache_dir).unwrap();
        fs::write(&source, b"image").unwrap();

        let mut too_small = MediaCacheBudget { remaining_bytes: 4 };
        assert_eq!(
            cache_media_file(&cache_dir, "steam:480", "cover", &source, &mut too_small).unwrap(),
            None
        );
        assert!(fs::read_dir(&cache_dir).unwrap().next().is_none());

        let mut enough = MediaCacheBudget { remaining_bytes: 5 };
        let cached = cache_media_file(&cache_dir, "steam:480", "cover", &source, &mut enough)
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&cached).unwrap(), b"image");

        fs::write(&source, b"updated").unwrap();
        let mut refresh_budget = MediaCacheBudget { remaining_bytes: 7 };
        let refreshed = cache_media_file(
            &cache_dir,
            "steam:480",
            "cover",
            &source,
            &mut refresh_budget,
        )
        .unwrap()
        .unwrap();
        assert_eq!(refreshed, cached);
        assert_eq!(fs::read(&refreshed).unwrap(), b"updated");
        fs::remove_dir_all(root).unwrap();
    }

    /// `presentation_catalog` starts from a fresh catalog and copies across only
    /// what a card needs to derive its state without projecting a path. Forget
    /// one of the Winlator arrays and the launch gate reads an empty catalog, so
    /// every Winlator card silently turns into "Unavailable" — which is exactly
    /// what the emulator showed.
    #[test]
    fn the_presentation_catalog_carries_the_records_a_winlator_card_needs() {
        let mut stored = Catalog::default();
        stored
            .upsert_winlator_profile(WinlatorProfile {
                id: AUTO_WINLATOR_PROFILE_ID.into(),
                display_name: AUTO_WINLATOR_PROFILE_NAME.into(),
                distribution: WinlatorDistribution::Cmod,
                container_id: None,
                shortcut_directories: vec![PathBuf::from(
                    "/storage/emulated/0/Download/Winlator/Frontend",
                )],
                shortcut_trees: Vec::new(),
                enabled: true,
                last_imported_at: None,
            })
            .unwrap();
        stored
            .upsert_winlator_inventory(WinlatorShortcutInventoryEntry {
                profile_id: AUTO_WINLATOR_PROFILE_ID.into(),
                game_ref: "shortcut:abc".into(),
                title: "Celeste".into(),
                shortcut_path: PathBuf::from(
                    "/storage/emulated/0/Download/Winlator/Frontend/Celeste.desktop",
                ),
                fingerprint: "sha256:abc".into(),
                container_id: Some(2),
                imported_at: None,
            })
            .unwrap();
        stored
            .upsert_runner(winlator_catalog_game(
                AUTO_WINLATOR_PROFILE_ID,
                &winlator_runner::ScannedWinlatorShortcut {
                    game_ref: "shortcut:abc".into(),
                    title: "Celeste".into(),
                    directory_label: "Frontend".into(),
                    shortcut_path: PathBuf::from(
                        "/storage/emulated/0/Download/Winlator/Frontend/Celeste.desktop",
                    ),
                    fingerprint: "sha256:abc".into(),
                    container_id: Some(2),
                },
            ))
            .unwrap();

        let presentation = presentation_catalog(&stored, false);
        assert_eq!(presentation.winlator_profiles, stored.winlator_profiles);
        assert_eq!(presentation.winlator_inventory, stored.winlator_inventory);
        assert!(game_detail::winlator_game_launchable(
            &presentation,
            AUTO_WINLATOR_PROFILE_ID,
            "shortcut:abc"
        ));
    }

    #[test]
    fn owned_steam_games_stay_visible_without_an_installation() {
        let game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        let view = game_view(&game, &Catalog::default(), None);

        assert_eq!(game.id, "steam:480");
        assert!(game.installation_path.is_none());
        assert_eq!(game.metadata.as_deref(), Some("Not installed"));
        assert_eq!(game.play_time_seconds, 4_200);
        assert!(!view.launchable);
        // The scene takes the artwork Steam publishes without the title burned
        // into it. The capsule is the branded key art and would put a second
        // wordmark behind the one Orivo now draws itself.
        assert_eq!(
            view.hero_url.as_deref(),
            Some("https://cdn.cloudflare.steamstatic.com/steam/apps/480/library_hero.jpg")
        );
        assert_eq!(
            view.logo_url,
            "https://cdn.cloudflare.steamstatic.com/steam/apps/480/logo.png"
        );
        assert_eq!(
            view.cover_url.as_deref(),
            Some("https://cdn.cloudflare.steamstatic.com/steam/apps/480/library_600x900.jpg")
        );
        assert_eq!(
            view.landscape_url.as_deref(),
            Some("https://cdn.cloudflare.steamstatic.com/steam/apps/480/library_hero.jpg")
        );
        assert_eq!(view.source, "steam");
    }

    #[test]
    fn owned_steam_games_merge_the_local_install_state_by_app_id() {
        let game =
            owned_steam_game_to_catalog_game(owned_game_fixture(), Some(steam_game_fixture()));
        let view = game_view(&game, &Catalog::default(), None);

        assert!(game.installation_path.is_some());
        assert_eq!(game.metadata.as_deref(), Some("Installed"));
        assert!(view.launchable);
        assert_eq!(game.launch_target, LaunchTarget::Steam { app_id: 480 });
    }

    /// The bug this covers: a third-party runner's games were reported
    /// unlaunchable no matter what, from before the WIT host could resolve a
    /// typed intent. `launch_game` had routed through
    /// `prepare_runner_launch` for a while by then, so every imported game of
    /// every third-party runner had a dead Play button and fell out of the
    /// "Play Next" shelf, which keeps only what the library says can start.
    #[test]
    fn a_third_party_runner_game_is_launchable_once_its_profile_and_record_are_there() {
        use catalog::{
            RunnerGameInventoryEntry, RunnerProfile, RunnerProfileSettings, RunnerProfileStatus,
        };

        let entry = RunnerGameInventoryEntry {
            profile_id: "profile-1".into(),
            game_ref: "x:4120".into(),
            title: "A Way Out".into(),
            provider_id: "com.orivo.gamestream".into(),
            external_id: "x:4120".into(),
            game_path: std::path::PathBuf::from("/Users/someone/Games/A Way Out.stream"),
            directory_grant_id: "games".into(),
            platform: None,
            imported_at: None,
        };
        // Built by the same function the import writes with, so the card under
        // test is the card an import actually produces.
        let game = runner_host::runner_catalog_game("com.orivo.gamestream", "profile-1", &entry);
        let profile = RunnerProfile {
            id: "profile-1".into(),
            plugin_id: "com.orivo.gamestream".into(),
            display_name: "Moonlight".into(),
            application: std::path::PathBuf::from("/Applications/Moonlight.app"),
            game_directories: Vec::new(),
            settings: RunnerProfileSettings::default(),
            status: RunnerProfileStatus::Valid,
            status_message: None,
            enabled: true,
            import_cursor: None,
            import_complete: true,
            last_imported_at: None,
            package_fingerprint: None,
        };

        // Nothing recorded yet: a card with no profile behind it cannot start.
        assert!(!game_view(&game, &Catalog::default(), None).launchable);

        let mut catalog = Catalog::default();
        catalog.runner_profiles.push(profile.clone());
        assert!(
            !game_view(&game, &catalog, None).launchable,
            "a profile without the game's own record is not enough"
        );

        catalog.runner_inventory.push(entry);
        assert!(game_view(&game, &catalog, None).launchable);

        // A disabled profile keeps its games visible and stops them starting.
        catalog.runner_profiles[0].enabled = false;
        assert!(!game_view(&game, &catalog, None).launchable);
        catalog.runner_profiles[0].enabled = true;

        // And the profile has to belong to the plugin the card names, so a card
        // left behind by one runner cannot start through another's profile.
        catalog.runner_profiles[0].plugin_id = "com.orivo.some-other-runner".into();
        assert!(!game_view(&game, &catalog, None).launchable);
    }

    /// The bug this covers: the library is projected from a *presentation*
    /// catalog, which copies the profiles and private records a runner card
    /// needs in order to say whether it can start. Every runner had its pair
    /// copied except third-party ones — nobody had needed them, because their
    /// cards used to answer with a hardcoded "no". Once that became a real
    /// question, the answer was computed against a catalog where the profile
    /// and the record did not exist, so every third-party runner game in the
    /// library read as unavailable while the catalog behind it was perfectly
    /// in order.
    #[test]
    fn a_third_party_runner_game_is_still_launchable_through_the_presentation_catalog() {
        use catalog::{
            RunnerGameInventoryEntry, RunnerProfile, RunnerProfileSettings, RunnerProfileStatus,
        };

        let entry = RunnerGameInventoryEntry {
            profile_id: "profile-1".into(),
            game_ref: "x:4120".into(),
            title: "A Way Out".into(),
            provider_id: "com.orivo.gamestream".into(),
            external_id: "x:4120".into(),
            game_path: std::path::PathBuf::from("/Users/someone/Games/A Way Out.stream"),
            directory_grant_id: "games".into(),
            platform: None,
            imported_at: None,
        };
        let game = runner_host::runner_catalog_game("com.orivo.gamestream", "profile-1", &entry);
        let mut stored = Catalog::default();
        stored.games.push(game.clone());
        stored.runner_profiles.push(RunnerProfile {
            id: "profile-1".into(),
            plugin_id: "com.orivo.gamestream".into(),
            display_name: "Moonlight".into(),
            application: std::path::PathBuf::from("/Applications/Moonlight.app"),
            game_directories: Vec::new(),
            settings: RunnerProfileSettings::default(),
            status: RunnerProfileStatus::Valid,
            status_message: None,
            enabled: true,
            import_cursor: None,
            import_complete: true,
            last_imported_at: None,
            package_fingerprint: None,
        });
        stored.runner_inventory.push(entry);

        // Asserted through the projection the library actually uses, not
        // against the stored catalog: the stored one was always right.
        let presentation = presentation_catalog(&stored, false);
        let view = game_view(&game, &presentation, None);
        assert!(view.launchable);
        // And the profile's own name reaches the choice, rather than the
        // fallback a missing profile would have produced.
        assert_eq!(
            view.launch_options
                .iter()
                .map(|option| option.label.as_str())
                .collect::<Vec<_>>(),
            vec!["Moonlight"]
        );
    }

    #[test]
    fn a_connected_stores_platform_matrix_reaches_the_library_view() {
        // The bug this covers: the library view read only Steam's key, so an
        // Epic or GOG library declared no platforms at all and the Library's
        // Platform mode had nothing to offer but "All Games".
        let mut game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        game.source = catalog::GameSource::Gog;
        game.extra.insert(
            catalog::SOURCE_PLATFORMS_KEY.into(),
            serde_json::json!(["windows", "macos"]),
        );

        let view = game_view(&game, &Catalog::default(), None);

        assert_eq!(view.supported_platforms, ["windows", "macos"]);
    }

    #[test]
    fn a_game_both_stores_answered_for_is_listed_once_per_platform() {
        let mut game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        game.extra.insert(
            catalog::STEAM_STORE_PLATFORMS_KEY.into(),
            serde_json::json!(["windows", "macos"]),
        );
        game.extra.insert(
            catalog::SOURCE_PLATFORMS_KEY.into(),
            serde_json::json!(["windows", "linux"]),
        );

        let view = game_view(&game, &Catalog::default(), None);

        assert_eq!(view.supported_platforms, ["windows", "macos", "linux"]);
    }

    #[test]
    fn store_metadata_replaces_the_generic_owned_game_copy_and_genre() {
        let mut game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        let metadata = steam_account::SteamStoreGameMetadata {
            app_id: 480,
            short_description: Some("A real short description from Steam.".into()),
            genre: Some("Racing".into()),
            platforms: Some(steam_account::SteamStorePlatforms {
                windows: true,
                macos: true,
                linux: true,
            }),
        };

        apply_steam_store_metadata(&mut game, Some(&metadata));
        let view = game_view(&game, &Catalog::default(), None);

        assert_eq!(
            game.description.as_deref(),
            Some("A real short description from Steam.")
        );
        assert_eq!(view.genre, "Racing");
        assert_eq!(view.metadata, "Not installed");
        assert_eq!(view.supported_platforms, ["windows", "macos", "linux"]);
        assert_eq!(
            view.compatible_with_host,
            matches!(current_host_platform(), "windows" | "macos" | "linux").then_some(true)
        );
        assert_eq!(
            host_compatibility("macos", &["windows".into()]),
            Some(false)
        );
        assert!(
            game.extra
                .contains_key(catalog::STEAM_STORE_METADATA_MARKER)
        );
    }

    #[test]
    fn host_compatibility_answers_only_from_a_real_platform_matrix() {
        assert_eq!(
            host_compatibility("windows", &["windows".into()]),
            Some(true)
        );
        assert_eq!(
            host_compatibility("macos", &["windows".into()]),
            Some(false)
        );
        // No matrix is no answer, never "incompatible".
        assert_eq!(host_compatibility("macos", &[]), None);
        // A host outside the three desktop OSes cannot be judged against it.
        assert_eq!(host_compatibility("other", &["windows".into()]), None);
    }

    #[test]
    fn matching_steam_games_keep_their_own_store_presentation() {
        let mut catalog = Catalog::default();
        let mut steam_game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        steam_game.title = "Elden Ring".into();
        catalog.games.push(steam_game);

        let presentation = presentation_catalog(&catalog, true);
        let game = presentation
            .games
            .iter()
            .find(|game| game.title == "Elden Ring")
            .unwrap();
        let view = game_view(game, &presentation, None);

        assert_eq!(game.source, GameSource::Steam);
        assert!(game.artwork_path.is_none());
        assert!(game.last_played_at.is_none());
        assert_eq!(
            view.hero_url.as_deref(),
            Some("https://cdn.cloudflare.steamstatic.com/steam/apps/480/library_hero.jpg")
        );
        assert_eq!(view.last_played_at, "");
    }

    #[test]
    fn steam_auth_navigation_allows_secure_challenges_but_not_local_schemes() {
        assert!(is_allowed_steam_auth_navigation(
            &Url::parse("https://store.steampowered.com/explore/").unwrap()
        ));
        assert!(is_steam_store_page(
            &Url::parse("https://store.steampowered.com/explore/").unwrap()
        ));
        assert!(is_allowed_steam_auth_navigation(
            &Url::parse("https://captcha.example.test/challenge").unwrap()
        ));
        assert!(!is_steam_store_page(
            &Url::parse("https://captcha.example.test/challenge").unwrap()
        ));
        assert!(!is_allowed_steam_auth_navigation(
            &Url::parse("http://store.steampowered.com/explore/").unwrap()
        ));
        assert!(!is_allowed_steam_auth_navigation(
            &Url::parse("file:///Users/example/private.html").unwrap()
        ));
    }

    #[test]
    fn catalog_migration_writes_a_versioned_backup_before_persisting_current_schema() {
        let root = temporary_directory("catalog-migration");
        let catalog_path = root.join("catalog.json");
        fs::write(
            &catalog_path,
            r#"{"schema_version":1,"games":[{"id":"local","title":"Local","executable_path":"/Games/Local"}]}"#,
        )
        .unwrap();

        let catalog = load_or_migrate_catalog(&catalog_path, &root.join(GAME_STATE_FILE)).unwrap();
        let backup = root.join("catalog.json.v1.bak");

        assert_eq!(catalog.schema_version, catalog::CURRENT_SCHEMA_VERSION);
        let backed_up = fs::read_to_string(&backup).unwrap();
        assert!(backed_up.contains("\"schema_version\":1"));
        assert!(backed_up.contains("\"id\":\"local\""));
        let persisted: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&catalog_path).unwrap()).unwrap();
        assert_eq!(
            persisted["schema_version"],
            serde_json::Value::from(catalog::CURRENT_SCHEMA_VERSION)
        );
        // Nothing half-written survives a successful backup.
        assert!(!root.join("catalog.json.v1.bak.part").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_migration_that_rewrites_ids_moves_the_game_state_with_it() {
        let root = temporary_directory("catalog-migration-state");
        let catalog_path = root.join("catalog.json");
        let state_path = root.join(GAME_STATE_FILE);
        fs::write(
            &catalog_path,
            r#"{"schema_version":1,"games":[{"id":"local","title":"Local","executable_path":"/Games/Local"}]}"#,
        )
        .unwrap();
        fs::write(
            &state_path,
            r#"{"schema_version":1,"games":{"local":{"wishlisted":true}}}"#,
        )
        .unwrap();

        let catalog = load_or_migrate_catalog(&catalog_path, &state_path).unwrap();
        let migrated_id = catalog.games[0].id.clone();
        assert_ne!(migrated_id, "local");

        // Wishlist and media selections are keyed by game id, so an id rewrite
        // that left them behind would silently drop them.
        let state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert!(state["games"].get("local").is_none());
        assert_eq!(
            state["games"][migrated_id.as_str()]["wishlisted"],
            serde_json::Value::Bool(true)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_newer_catalog_is_explained_and_left_untouched() {
        let root = temporary_directory("catalog-newer-schema");
        let catalog_path = root.join("catalog.json");
        let contents = format!(
            r#"{{"schema_version":{},"games":[]}}"#,
            catalog::CURRENT_SCHEMA_VERSION + 1
        );
        fs::write(&catalog_path, &contents).unwrap();

        let error = load_or_migrate_catalog(&catalog_path, &root.join(GAME_STATE_FILE))
            .expect_err("a newer schema must be refused");

        assert!(matches!(
            error.downcast_ref::<catalog::CatalogError>(),
            Some(catalog::CatalogError::UnsupportedSchema { .. })
        ));
        assert!(startup_catalog_failure_message(&*error).contains("newer version of Orivo"));
        assert_eq!(fs::read_to_string(&catalog_path).unwrap(), contents);
    }

    #[test]
    fn an_unreadable_catalog_failure_message_carries_the_error() {
        let error = catalog::CatalogError::Invalid("broken".into());

        assert!(startup_catalog_failure_message(&error).contains("invalid catalog: broken"));
    }

    #[test]
    fn a_later_migration_never_clobbers_an_earlier_backup() {
        let root = temporary_directory("catalog-backup-versions");
        let catalog_path = root.join("catalog.json");
        fs::write(
            &catalog_path,
            r#"{"schema_version":1,"games":[{"id":"first","title":"First","executable_path":"/Games/First"}]}"#,
        )
        .unwrap();
        load_or_migrate_catalog(&catalog_path, &root.join(GAME_STATE_FILE)).unwrap();

        // A restored, still-legacy file is migrated again later. The only copy
        // of the first pre-migration library must survive that.
        fs::write(
            &catalog_path,
            r#"{"schema_version":1,"games":[{"id":"second","title":"Second","executable_path":"/Games/Second"}]}"#,
        )
        .unwrap();
        load_or_migrate_catalog(&catalog_path, &root.join(GAME_STATE_FILE)).unwrap();

        assert!(
            fs::read_to_string(root.join("catalog.json.v1.bak"))
                .unwrap()
                .contains("\"id\":\"first\"")
        );
        assert!(
            fs::read_to_string(root.join("catalog.json.v1-1.bak"))
                .unwrap()
                .contains("\"id\":\"second\"")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_fresh_profile_resolves_every_library_card_on_the_detail_page() {
        // A fresh profile has no `catalog.json`, so every card the Library
        // paints comes from the showcase rail. Projecting the stored catalog
        // instead of the presentation one left all of them dead on click.
        let stored = Catalog::default();
        let detail = detail_projection();
        project_presentation_catalog(&detail, &stored).unwrap();

        let library = presentation_catalog(&stored, true);
        assert!(!library.games.is_empty());
        for game in &library.games {
            let view = game_detail::get_game_detail(&detail, game.id.clone())
                .unwrap()
                .unwrap_or_else(|| panic!("{} has no detail page", game.id));
            assert_eq!(view.summary.id, game.id);
            assert!(!view.summary.cover_url.is_empty(), "{}", game.id);
            assert!(
                game_detail::set_game_wishlist(&detail, game.id.clone(), true, false).is_ok(),
                "{}",
                game.id
            );
        }
    }

    #[test]
    fn the_detail_projection_uses_the_same_identities_as_the_library() {
        // A Steam record replaces the fixture it matches by title, so the
        // fixture id stops existing the moment the library is rendered.
        let mut stored = Catalog::default();
        let mut steam_game = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        steam_game.title = "Elden Ring".into();
        stored.games.push(steam_game);

        let detail = detail_projection();
        project_presentation_catalog(&detail, &stored).unwrap();

        assert!(detail.contains("steam:480").unwrap());
        assert!(!detail.contains("showcase-elden-ring").unwrap());
        assert!(detail.contains("showcase-cyberpunk-2077").unwrap());
    }

    #[test]
    fn one_unprojectable_record_does_not_freeze_the_whole_projection() {
        let detail = detail_projection();
        let mut stored = Catalog::default();
        let mut broken = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        broken.id = "not an opaque id".into();
        broken.title = "Broken".into();
        stored.games.push(broken);
        let mut healthy = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        healthy.id = "steam:570".into();
        healthy.title = "Healthy".into();
        stored.games.push(healthy);

        project_presentation_catalog(&detail, &stored).unwrap();
        assert!(!detail.contains("not an opaque id").unwrap());
        assert!(detail.contains("steam:570").unwrap());
        assert!(detail.contains("showcase-elden-ring").unwrap());

        // The projection keeps following later writes rather than freezing on
        // the record it had to drop.
        let mut added = owned_steam_game_to_catalog_game(owned_game_fixture(), None);
        added.id = "steam:571".into();
        added.title = "Added Later".into();
        stored.games.push(added);
        project_presentation_catalog(&detail, &stored).unwrap();
        assert!(detail.contains("steam:571").unwrap());
        assert!(detail.contains("steam:570").unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn the_media_scheme_never_follows_a_symlink_planted_in_its_directory() {
        let root = temporary_directory("media-symlink");
        let media = root.join(game_media::MEDIA_DIRECTORY);
        fs::create_dir_all(&media).unwrap();
        let outside = root.join("catalog.json");
        fs::write(&outside, b"\x89PNG\r\n\x1a\nprivate").unwrap();
        std::os::unix::fs::symlink(&outside, media.join("cover-planted.png")).unwrap();
        fs::write(media.join("cover-real.png"), b"\x89PNG\r\n\x1a\nreal").unwrap();

        let planted = game_media_response(&media, &media_request("cover-planted.png", None));
        assert_eq!(planted.status(), tauri::http::StatusCode::NOT_FOUND);
        assert!(planted.body().is_empty());

        // The file the app wrote itself is still served.
        let real = game_media_response(&media, &media_request("cover-real.png", None));
        assert_eq!(real.status(), tauri::http::StatusCode::OK);
        assert_eq!(real.body(), b"\x89PNG\r\n\x1a\nreal");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_media_request_without_a_range_header_is_clamped_to_one_chunk() {
        let root = temporary_directory("media-chunk");
        let media = root.join(game_media::MEDIA_DIRECTORY);
        fs::create_dir_all(&media).unwrap();
        let large = media_bytes(
            MP4_MAGIC,
            usize::try_from(MAX_MEDIA_RANGE_CHUNK_BYTES).unwrap() + 4_096,
        );
        fs::write(media.join("trailer-large.mp4"), &large).unwrap();
        fs::write(media.join("cover-small.png"), b"\x89PNG\r\n\x1a\nsmall").unwrap();

        // No `Range` header: a 250 MB video must not be buffered whole on the
        // protocol thread just because the WebView did not ask for a window.
        // The format is sniffed from the bytes, so the file name cannot opt out.
        let response = game_media_response(&media, &media_request("trailer-large.mp4", None));
        assert_eq!(response.status(), tauri::http::StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.body().len(),
            usize::try_from(MAX_MEDIA_RANGE_CHUNK_BYTES).unwrap()
        );
        assert_eq!(
            response
                .headers()
                .get(tauri::http::header::CONTENT_RANGE)
                .unwrap(),
            format!(
                "bytes 0-{}/{}",
                MAX_MEDIA_RANGE_CHUNK_BYTES - 1,
                large.len()
            )
            .as_str()
        );

        // Anything that already fits in one chunk is still answered whole.
        let small = game_media_response(&media, &media_request("cover-small.png", None));
        assert_eq!(small.status(), tauri::http::StatusCode::OK);
        assert_eq!(small.body(), b"\x89PNG\r\n\x1a\nsmall");
        fs::remove_dir_all(root).unwrap();
    }

    /// A 12 MB cover is over the video chunk bound but well under the image
    /// import cap. Answering it with a 206 nobody asked for is what a WebView
    /// renders as a broken `<img>`, so the whole file must come back as a 200.
    #[test]
    fn an_image_larger_than_one_chunk_is_served_whole_without_a_range_header() {
        let root = temporary_directory("media-whole-image");
        let media = root.join(game_media::MEDIA_DIRECTORY);
        fs::create_dir_all(&media).unwrap();
        let image = media_bytes(PNG_MAGIC, 12 * 1_024 * 1_024);
        assert!(u64::try_from(image.len()).unwrap() > MAX_MEDIA_RANGE_CHUNK_BYTES);
        assert!(u64::try_from(image.len()).unwrap() <= game_media::MAX_IMAGE_BYTES);
        fs::write(media.join("hero-large.png"), &image).unwrap();

        let response = game_media_response(&media, &media_request("hero-large.png", None));
        assert_eq!(response.status(), tauri::http::StatusCode::OK);
        assert_eq!(response.body().as_slice(), image.as_slice());
        assert!(
            response
                .headers()
                .get(tauri::http::header::CONTENT_RANGE)
                .is_none()
        );
        assert_eq!(
            response
                .headers()
                .get(tauri::http::header::CONTENT_TYPE)
                .unwrap(),
            "image/png"
        );

        // A ranged request is still answered as a bounded 206.
        let ranged =
            game_media_response(&media, &media_request("hero-large.png", Some("bytes=0-")));
        assert_eq!(ranged.status(), tauri::http::StatusCode::PARTIAL_CONTENT);
        fs::remove_dir_all(root).unwrap();
    }

    /// A freshly imported local game must never wear another game's art: a
    /// title matching a bundled plate borrows that plate, and an unknown title
    /// keeps empty slots rather than wearing another game's art.
    #[test]
    fn local_games_without_artwork_get_bundled_or_neutral_presentation_art() {
        let mut stored = Catalog::default();
        let mut matched = imported_local_game_fixture();
        matched.id = "local-elden".into();
        matched.title = "EldenRing".into();
        let mut unknown = imported_local_game_fixture();
        unknown.id = "local-hozy".into();
        unknown.title = "Hozy Playtest".into();
        stored.games.push(matched);
        stored.games.push(unknown);

        let presentation = presentation_catalog(&stored, false);
        let matched = presentation
            .games
            .iter()
            .find(|game| game.id == "local-elden")
            .unwrap();
        assert_eq!(
            matched.cover_path.as_deref(),
            Some(Path::new("/media/igdb/covers/elden-ring.jpg"))
        );
        assert_eq!(
            matched.artwork_path.as_deref(),
            Some(Path::new("/media/igdb/heroes/elden-ring-wallpaper.jpg"))
        );
        let unknown = presentation
            .games
            .iter()
            .find(|game| game.id == "local-hozy")
            .unwrap();
        // No slot is filled for an unknown title, so the frontend draws its own
        // generated fallback for it instead of a shared image.
        assert!(unknown.cover_path.is_none());
        assert!(unknown.artwork_path.is_none());
        // Presentation enrichment must stay out of the stored catalog so the
        // post-import artwork search still sees the gap.
        assert!(stored.games.iter().all(|game| game.cover_path.is_none()));
    }

    /// The Library and the detail page resolve artwork through one function.
    /// Asserting both here is what stops the two projections from drifting back
    /// apart: imported art used to be a `cache:` token in the Library and an
    /// empty string on the detail page.
    #[test]
    fn imported_cache_artwork_resolves_identically_on_the_library_and_the_detail_page() {
        let root = temporary_directory("media-agreement");
        let cache_dir = root.join(MEDIA_DIRECTORY);
        fs::create_dir_all(&cache_dir).unwrap();
        let artwork = cache_dir.join("0123456789abcdef-hero.jpg");
        let cover = cache_dir.join("0123456789abcdef-cover.jpg");
        fs::write(&artwork, b"\xff\xd8\xffhero").unwrap();
        fs::write(&cover, b"\xff\xd8\xffcover").unwrap();

        let mut game = imported_local_game_fixture();
        game.artwork_path = Some(artwork);
        game.cover_path = Some(cover);
        let mut stored = Catalog::default();
        stored.games.push(game.clone());

        let presentation = presentation_catalog(&stored, true);
        let library = game_view(&game, &presentation, Some(cache_dir.as_path()));

        let detail = Arc::new(
            GameDetailService::new(Arc::new(game_detail::GameStateStore::in_memory_for_tests()))
                .with_media_cache_dir(Some(cache_dir.clone())),
        );
        project_presentation_catalog(&detail, &stored).unwrap();
        let projected = game_detail::get_game_detail(&detail, game.id.clone())
            .unwrap()
            .unwrap();

        assert_eq!(
            library.cover_url.as_deref(),
            Some("cache:0123456789abcdef-cover.jpg")
        );
        assert_eq!(
            library.hero_url.as_deref(),
            Some("cache:0123456789abcdef-hero.jpg")
        );
        assert_eq!(projected.summary.cover_url, library.cover_url.unwrap());
        assert_eq!(projected.summary.hero_url, library.hero_url.unwrap());
        assert_eq!(
            projected.summary.landscape_url,
            library.landscape_url.unwrap()
        );
        assert_eq!(projected.media.len(), 2);
    }

    #[test]
    fn the_shared_media_resolver_refuses_traversal_and_anything_outside_its_roots() {
        let root = temporary_directory("media-resolver");
        let cache_dir = root.join(MEDIA_DIRECTORY);
        fs::create_dir_all(&cache_dir).unwrap();
        let outside = root.join("catalog.json");
        fs::write(&outside, b"private").unwrap();
        let cached = cache_dir.join("0123456789abcdef-cover.jpg");
        fs::write(&cached, b"\xff\xd8\xffcover").unwrap();
        let resolve =
            |path: PathBuf| media_source_url(Some(path.as_path()), Some(cache_dir.as_path()));

        // The two accepted shapes.
        assert_eq!(
            resolve(PathBuf::from("/media/igdb/covers/elden-ring.jpg")).as_deref(),
            Some("/media/igdb/covers/elden-ring.jpg")
        );
        assert_eq!(
            resolve(cached.clone()).as_deref(),
            Some("cache:0123456789abcdef-cover.jpg")
        );

        // Traversal out of either root, a Windows separator, a control
        // character, a file that only looks like it is in the cache, and a
        // directory are all refused rather than reinterpreted.
        assert_eq!(resolve(PathBuf::from("/media/../../etc/passwd")), None);
        assert_eq!(resolve(PathBuf::from("/media/..\\secret.png")), None);
        assert_eq!(resolve(PathBuf::from("/media/cover\n.png")), None);
        assert_eq!(resolve(cache_dir.join("..").join("catalog.json")), None);
        assert_eq!(resolve(outside), None);
        assert_eq!(resolve(cache_dir.clone()), None);
        assert_eq!(resolve(cache_dir.join("missing.jpg")), None);
        // A cache token may only ever name a bare opaque file.
        assert_eq!(resolve(cache_dir.join(".hidden.jpg")), None);
        // Without a cache directory only bundled media stays addressable.
        assert_eq!(media_source_url(Some(cached.as_path()), None), None);
        fs::remove_dir_all(root).unwrap();
    }

    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
    /// An MP4 is recognised by `ftyp` at offset four, never by its extension.
    const MP4_MAGIC: &[u8] = b"\0\0\0\x18ftypisom";

    fn media_bytes(magic: &[u8], length: usize) -> Vec<u8> {
        let mut bytes = magic.to_vec();
        bytes.resize(length, 0x42);
        bytes
    }

    /// A local record whose artwork was copied into Orivo's own media cache.
    /// The title deliberately matches no showcase fixture, so the presentation
    /// catalog keeps the imported paths instead of borrowing bundled artwork.
    pub(crate) fn imported_local_game_fixture() -> Game {
        Game {
            id: "local-imported-artwork".into(),
            title: "Imported Artwork Fixture".into(),
            executable_path: Some(PathBuf::from("/Applications/Fixture.app")),
            source: GameSource::Local,
            source_id: None,
            launch_target: LaunchTarget::Direct,
            alternate_launch_targets: Vec::new(),
            installation_path: None,
            working_directory: None,
            arguments: Vec::new(),
            description: Some("An imported local game.".into()),
            metadata: Some("Ready to play".into()),
            artwork_path: None,
            artwork_source_path: None,
            cover_path: None,
            cover_source_path: None,
            home_image_path: None,
            landscape_image_path: None,
            logo_path: None,
            hidden: false,
            hero_video_path: None,
            last_played_at: None,
            play_time_seconds: 0,
            extra: BTreeMap::new(),
        }
    }

    /// A folder that is readable by pathname: what a desktop test has, and what
    /// a device has only if shared storage happens to be reachable. The storage
    /// access grant is exercised in `winlator_saf`, against a fake provider.
    fn readable(directory: &Path) -> WinlatorExportFolder {
        WinlatorExportFolder {
            directory: directory.to_path_buf(),
            tree_uri: None,
        }
    }

    fn exported_winlator_shortcut(name: &str, container_id: u32) -> String {
        format!(
            "[Desktop Entry]\nName={name}\nType=Application\n\n[Extra Data]\ncontainer_id={container_id}\n"
        )
    }

    /// A Direct game pointing at a local `.exe` — the exact shape both the
    /// launch guard (`is_local_direct_windows_game`) and the auto-apply pass
    /// look for.
    fn direct_windows_game_fixture(id: &str, executable: PathBuf) -> Game {
        Game {
            id: id.into(),
            title: "A Windows Game".into(),
            executable_path: Some(executable),
            source: GameSource::Local,
            source_id: None,
            launch_target: LaunchTarget::Direct,
            alternate_launch_targets: Vec::new(),
            installation_path: None,
            working_directory: None,
            arguments: Vec::new(),
            description: None,
            metadata: None,
            artwork_path: None,
            artwork_source_path: None,
            cover_path: None,
            cover_source_path: None,
            home_image_path: None,
            landscape_image_path: None,
            logo_path: None,
            hidden: false,
            hero_video_path: None,
            last_played_at: None,
            play_time_seconds: 0,
            extra: BTreeMap::new(),
        }
    }

    /// A managed default profile that already carries a validated
    /// Wine-Staging binary, the shape every startup after the first one
    /// finds. Seeding it directly is what lets these tests skip
    /// `detect_wine_staging`'s disk probe (a dozen conventional macOS paths,
    /// none of which exist on a bench or CI machine) and exercise the part of
    /// the pass that is actually under test.
    fn seeded_auto_wine_profile(home: &Path, wine_binary: PathBuf) -> WineProfile {
        WineProfile {
            id: AUTO_WINE_PROFILE_ID.to_string(),
            display_name: AUTO_WINE_PROFILE_NAME.to_string(),
            wine_binary,
            prefix: home.join("wine-prefixes").join(AUTO_WINE_PROFILE_ID),
            game_directories: Vec::new(),
            graphics: WineGraphicsOptions::default(),
            dxmt_engine_supported: None,
            macos_retina_mode_enabled: None,
            enabled: true,
            last_imported_at: None,
        }
    }

    /// The launch guard's own predicate must still see a pending `.exe` as a
    /// Windows game right up until the background pass converts it — this is
    /// what keeps `launch_game` from ever handing it to the generic direct
    /// launcher during the window between the first paint and the pass
    /// completing (see `spawn_wine_auto_apply`'s doc comment).
    #[test]
    fn a_shortcut_into_an_install_folder_the_library_knows_is_not_a_new_game() {
        let known = KnownGames {
            ids: BTreeSet::new(),
            local_paths: vec![PathBuf::from("/Games/Control/Control_DX12.exe")],
            visible_local_paths: vec![PathBuf::from("/Games/Control/Control_DX12.exe")],
            steam_app_ids: BTreeSet::new(),
            epic_app_names: BTreeSet::new(),
            missing_ids: BTreeSet::new(),
        };
        let shortcut = game_folder::FoundGame {
            entry: PathBuf::from("/Shortcuts/Control.exe.lnk"),
            path: PathBuf::from("/Shortcuts/Control.exe.lnk"),
            title: None,
        };
        let mut game = direct_windows_game_fixture("control", PathBuf::from("/Games/Control/Control.exe"));
        assert!(known.has_game(&game, &shortcut));

        game.executable_path = Some(PathBuf::from("/Games/Hades/Hades.exe"));
        assert!(!known.has_game(&game, &shortcut));

        // A hidden Control_DX12 keeps itself out, not Control.exe.
        let hidden = KnownGames {
            ids: BTreeSet::new(),
            local_paths: known.local_paths.clone(),
            visible_local_paths: Vec::new(),
            steam_app_ids: BTreeSet::new(),
            epic_app_names: BTreeSet::new(),
            missing_ids: BTreeSet::new(),
        };
        game.executable_path = Some(PathBuf::from("/Games/Control/Control.exe"));
        assert!(!hidden.has_game(&game, &shortcut));

        // Inside the games folder, a game's own folder is its identity: two
        // loose executables side by side are two games.
        let loose = game_folder::FoundGame {
            entry: PathBuf::from("/Games/Control/Control.exe"),
            path: PathBuf::from("/Games/Control/Control.exe"),
            title: None,
        };
        game.executable_path = Some(PathBuf::from("/Games/Control/Control.exe"));
        assert!(!known.has_game(&game, &loose));
    }

    #[test]
    fn is_local_direct_windows_game_flags_a_pending_exe_before_the_pass_runs() {
        let game = direct_windows_game_fixture("pending-exe", PathBuf::from("/Games/Foo/Foo.exe"));
        assert!(is_local_direct_windows_game(&game));

        // A native macOS/Linux binary, or a game already handed to another
        // launch target, must never trip the same guard.
        let mut native = game.clone();
        native.executable_path = Some(PathBuf::from("/Games/Foo/Foo"));
        assert!(!is_local_direct_windows_game(&native));

        let mut already_runner = game;
        already_runner.launch_target = LaunchTarget::Runner {
            runner_id: WINE_STAGING_RUNNER_ID.into(),
            game_ref: "exe:deadbeef".into(),
            profile_id: AUTO_WINE_PROFILE_ID.into(),
        };
        assert!(!is_local_direct_windows_game(&already_runner));
    }

    /// The core contract this lot changes: the pass, run explicitly rather
    /// than on the synchronous startup path, still converts a pending `.exe`
    /// into a Wine-Staging card — and the original Direct record survives
    /// underneath it, so the association stays reversible.
    ///
    /// macOS only, like the runner: `wine_auto_apply_candidates` finds nothing
    /// anywhere else, which
    /// `background_wine_auto_apply_leaves_a_pending_exe_alone_off_macos` holds.
    #[cfg(target_os = "macos")]
    #[test]
    fn background_wine_auto_apply_converts_a_pending_exe_and_keeps_it_reversible() {
        let home = temporary_directory("wine-auto-apply-convert");
        let games = home.join("Games");
        fs::create_dir_all(&games).unwrap();
        let executable = games.join("Foo.exe");
        fs::write(&executable, "pretend windows binary").unwrap();

        let state = state_for(&home);
        {
            let mut catalog = state.catalog.write().unwrap();
            catalog
                .games
                .push(direct_windows_game_fixture("direct-foo", executable));
            catalog.wine_profiles.push(seeded_auto_wine_profile(
                &home,
                wine_runner::write_staging_binary(&home),
            ));
        }

        // Nothing has run yet: the game is still exactly what import left it as.
        {
            let catalog = state.catalog.read().unwrap();
            assert_eq!(catalog.wine_inventory.len(), 0);
            assert!(
                catalog
                    .games
                    .iter()
                    .any(|game| game.id == "direct-foo" && is_local_direct_windows_game(game))
            );
        }

        run_wine_auto_apply(&state);

        let catalog = state.catalog.read().unwrap();
        assert_eq!(catalog.wine_inventory.len(), 1);
        assert_eq!(
            catalog.wine_inventory[0].origin_direct_game_id.as_deref(),
            Some("direct-foo")
        );
        // The original Direct record is untouched: deleting the managed
        // profile would restore exactly this card.
        assert!(
            catalog
                .games
                .iter()
                .any(|game| game.id == "direct-foo" && game.launch_target == LaunchTarget::Direct)
        );
        // And its Wine-Staging card is what the library now also carries.
        assert!(catalog.games.iter().any(|game| matches!(
            &game.launch_target,
            LaunchTarget::Runner { runner_id, .. } if runner_id == WINE_STAGING_RUNNER_ID
        )));
        // Persisted, not just applied in memory: a restart must see the same
        // association without waiting for the pass to run again.
        let persisted = Catalog::load_with_migration(&state.catalog_path)
            .unwrap()
            .catalog;
        assert_eq!(persisted.wine_inventory.len(), 1);
    }

    /// A backlog bigger than one page must not lose or starve candidates past
    /// the first page — the risk a fixed-offset, snapshot-once design exists
    /// to avoid (see `wine_auto_apply_candidates`'s doc comment).
    #[cfg(target_os = "macos")]
    #[test]
    fn background_wine_auto_apply_pages_through_a_backlog_larger_than_one_page() {
        let home = temporary_directory("wine-auto-apply-paging");
        let total = WINE_AUTO_APPLY_PAGE_SIZE + 5;
        let state = state_for(&home);
        {
            let mut catalog = state.catalog.write().unwrap();
            for index in 0..total {
                let directory = home.join(format!("Games/Game{index}"));
                fs::create_dir_all(&directory).unwrap();
                let executable = directory.join("Game.exe");
                fs::write(&executable, format!("binary {index}")).unwrap();
                catalog.games.push(direct_windows_game_fixture(
                    &format!("direct-{index}"),
                    executable,
                ));
            }
            catalog.wine_profiles.push(seeded_auto_wine_profile(
                &home,
                wine_runner::write_staging_binary(&home),
            ));
        }

        run_wine_auto_apply(&state);

        let catalog = state.catalog.read().unwrap();
        assert_eq!(catalog.wine_inventory.len(), total);
    }

    /// Off macOS there is no built-in Wine-Staging runner, so the pass must
    /// leave a pending `.exe` exactly as import left it — even with a seeded
    /// profile whose binary would validate — rather than hand it to a runner
    /// the platform cannot start.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn background_wine_auto_apply_leaves_a_pending_exe_alone_off_macos() {
        let home = temporary_directory("wine-auto-apply-off-macos");
        let games = home.join("Games");
        fs::create_dir_all(&games).unwrap();
        let executable = games.join("Foo.exe");
        fs::write(&executable, "pretend windows binary").unwrap();

        let state = state_for(&home);
        {
            let mut catalog = state.catalog.write().unwrap();
            catalog
                .games
                .push(direct_windows_game_fixture("direct-foo", executable));
            catalog.wine_profiles.push(seeded_auto_wine_profile(
                &home,
                wine_runner::write_staging_binary(&home),
            ));
        }

        run_wine_auto_apply(&state);

        let catalog = state.catalog.read().unwrap();
        assert_eq!(catalog.wine_inventory.len(), 0);
        assert!(
            catalog
                .games
                .iter()
                .all(|game| game.launch_target == LaunchTarget::Direct)
        );
    }

    /// Two overlapping passes must not both mutate the catalog: the `in_flight`
    /// guard is what `spawn_wine_auto_apply`'s `started` check relies on to make
    /// "runs once per launch" true even if it were ever called twice.
    #[test]
    fn background_wine_auto_apply_does_not_run_twice_at_once() {
        let home = temporary_directory("wine-auto-apply-in-flight");
        let games = home.join("Games");
        fs::create_dir_all(&games).unwrap();
        let executable = games.join("Foo.exe");
        fs::write(&executable, "pretend windows binary").unwrap();

        let state = state_for(&home);
        {
            let mut catalog = state.catalog.write().unwrap();
            catalog
                .games
                .push(direct_windows_game_fixture("direct-foo", executable));
            catalog.wine_profiles.push(seeded_auto_wine_profile(
                &home,
                wine_runner::write_staging_binary(&home),
            ));
        }
        state
            .wine_auto_apply
            .in_flight
            .store(true, Ordering::Release);

        run_wine_auto_apply(&state);

        assert_eq!(state.catalog.read().unwrap().wine_inventory.len(), 0);
    }

    /// A pass told to stop before it starts must leave the catalog untouched —
    /// "bounded and cancellable" means a cancellation is honoured before the
    /// first page, not only between pages.
    #[test]
    fn background_wine_auto_apply_stops_when_cancelled_before_it_starts() {
        let home = temporary_directory("wine-auto-apply-cancelled");
        let games = home.join("Games");
        fs::create_dir_all(&games).unwrap();
        let executable = games.join("Foo.exe");
        fs::write(&executable, "pretend windows binary").unwrap();

        let state = state_for(&home);
        {
            let mut catalog = state.catalog.write().unwrap();
            catalog
                .games
                .push(direct_windows_game_fixture("direct-foo", executable));
            catalog.wine_profiles.push(seeded_auto_wine_profile(
                &home,
                wine_runner::write_staging_binary(&home),
            ));
        }
        state
            .wine_auto_apply
            .cancelled
            .store(true, Ordering::Release);

        run_wine_auto_apply(&state);

        assert_eq!(state.catalog.read().unwrap().wine_inventory.len(), 0);
    }

    /// An `AppState` with nothing behind it but a temporary directory. It is
    /// what lets the Winlator flow — which is all state, locks and a folder —
    /// be exercised without a device or a Tauri app.
    pub(crate) fn state_for(directory: &Path) -> AppState {
        AppState {
            catalog_path: directory.join("catalog.json"),
            wine_prefix_root: directory.join("wine-prefixes"),
            plugin_root: directory.join("plugins"),
            plugin_discovery_in_flight: Arc::new(AtomicBool::new(false)),
            catalog: Arc::new(RwLock::new(Catalog::default())),
            catalog_mutation: Arc::new(Mutex::new(())),
            steam_auth_settled: Mutex::new(None),
            source_logins: Mutex::new(BTreeMap::new()),
            wine_setups: Arc::new(Mutex::new(BTreeMap::new())),
            winlator_adoption: Arc::new(WinlatorAdoption::default()),
            wine_auto_apply: Arc::new(WineAutoApply::default()),
            winlator_preview: Mutex::new(None),
            winlator_preview_token: AtomicU64::new(0),
            console_preview: console_commands::ConsoleImportState::default(),
            wine_scan_jobs: Mutex::new(BTreeMap::new()),
            wine_operation_sequence: AtomicU64::new(0),
        }
    }

    /// The whole connected flow, without a device: connect the folder, look at
    /// what came back, add the ones that were chosen.
    #[test]
    fn connecting_a_folder_asks_before_it_adds_anything() {
        let home = temporary_directory("winlator-flow");
        let granted = temporary_directory("winlator-flow-folder");
        for name in ["Celeste", "Braid"] {
            fs::write(
                granted.join(format!("{name}.desktop")),
                exported_winlator_shortcut(name, 2),
            )
            .unwrap();
        }
        let state = state_for(&home);
        let view = preview_winlator_shortcuts(&state, Some(&readable(&granted))).unwrap();

        assert!(view.connected);
        assert_eq!(view.found.len(), 2);
        assert!(view.found.iter().all(|found| !found.already_imported));
        // Connecting a folder is not importing it.
        assert!(state.catalog.read().unwrap().games.is_empty());

        let chosen = vec![view.found[0].game_ref.clone()];
        let imported = import_winlator_shortcuts_now(&state, view.token, &chosen).unwrap();
        assert_eq!(imported.imported_ids.len(), 1);
        assert!(imported.skipped_refs.is_empty());

        let catalog = state.catalog.read().unwrap();
        assert_eq!(catalog.games.len(), 1);
        assert_eq!(managed_inventory(&catalog).len(), 1);
        // And the other one is still only waiting.
        assert_eq!(
            winlator_shortcut_report(&state).unwrap(),
            WinlatorShortcutReport {
                pending: 1,
                changed: 0
            }
        );
    }

    /// `Name=` is not an identity. A file dropped into the connected folder can
    /// carry the name of a game the user already has, or of another file in the
    /// same list, and a confirmation showing only that name cannot be answered.
    /// So the confirmation carries what the user can go and check — the file and
    /// the folder holding it — and says which names collide.
    #[test]
    fn the_confirmation_names_the_file_its_folder_and_a_name_already_taken() {
        let home = temporary_directory("winlator-spoof");
        let granted = temporary_directory("winlator-spoof-folder");
        let nested = granted.join("new");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        // The same displayed name, a different file, one folder down.
        fs::write(
            nested.join("Free Coins.desktop"),
            exported_winlator_shortcut("Celeste", 3),
        )
        .unwrap();
        fs::write(
            granted.join("Braid.desktop"),
            exported_winlator_shortcut("Braid", 4),
        )
        .unwrap();

        let state = state_for(&home);
        // A game the library already holds under that exact name.
        {
            let mut catalog = state.catalog.write().unwrap();
            catalog.games.push(Game {
                id: "already-here".into(),
                title: "Braid".into(),
                ..imported_local_game_fixture()
            });
        }
        let view = preview_winlator_shortcuts(&state, Some(&readable(&granted))).unwrap();

        let celeste_in_root = view
            .found
            .iter()
            .find(|found| found.file_name == "Celeste.desktop")
            .expect("the shortcut in the connected folder");
        assert_eq!(celeste_in_root.folder_path, "");
        assert_eq!(
            celeste_in_root.duplicate_title,
            source_review::SourceTitleCollision::Folder
        );

        let planted = view
            .found
            .iter()
            .find(|found| found.file_name == "Free Coins.desktop")
            .expect("the planted shortcut");
        assert_eq!(planted.title, "Celeste");
        assert_eq!(planted.folder_path, "new");
        assert_eq!(
            planted.duplicate_title,
            source_review::SourceTitleCollision::Folder
        );

        let braid = view
            .found
            .iter()
            .find(|found| found.file_name == "Braid.desktop")
            .expect("the shortcut named like a game already in the library");
        assert_eq!(
            braid.duplicate_title,
            source_review::SourceTitleCollision::Library
        );
    }

    /// Two reviews can overlap — the second starts while the first is still
    /// hashing a folder — and the answer belongs to the list the user read.
    /// Without a token the newer snapshot's contents, and so the `Name=` the
    /// confirmation was checked against, would be imported against the older list.
    #[test]
    fn an_answer_to_a_winlator_list_that_was_replaced_imports_nothing() {
        let home = temporary_directory("winlator-token");
        let first = temporary_directory("winlator-token-first");
        fs::write(
            first.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let second = temporary_directory("winlator-token-second");
        fs::write(
            second.join("Braid.desktop"),
            exported_winlator_shortcut("Braid", 3),
        )
        .unwrap();

        let state = state_for(&home);
        let stale = preview_winlator_shortcuts(&state, Some(&readable(&first))).unwrap();
        let fresh = preview_winlator_shortcuts(&state, Some(&readable(&second))).unwrap();
        assert_ne!(stale.token, fresh.token);

        let answer = vec![stale.found[0].game_ref.clone()];
        assert!(import_winlator_shortcuts_now(&state, stale.token, &answer).is_err());
        assert!(state.catalog.read().unwrap().games.is_empty());
    }

    /// Any app can drop a file into a shared folder, so the window between "Add
    /// “Celeste”?" and the tap on it is one somebody else can write in. What the
    /// user vouched for is a file's contents, and the import says no when the
    /// contents moved under it — rather than importing whatever is there now
    /// under the name that was confirmed.
    #[test]
    fn a_shortcut_rewritten_between_the_question_and_the_answer_is_not_imported() {
        let home = temporary_directory("winlator-swapped");
        let granted = temporary_directory("winlator-swapped-folder");
        let shortcut = granted.join("Celeste.desktop");
        fs::write(&shortcut, exported_winlator_shortcut("Celeste", 2)).unwrap();
        let state = state_for(&home);
        let view = preview_winlator_shortcuts(&state, Some(&readable(&granted))).unwrap();
        assert_eq!(view.found.len(), 1);
        assert_eq!(view.found[0].title, "Celeste");

        fs::write(&shortcut, exported_winlator_shortcut("Not Celeste", 9)).unwrap();
        let chosen = vec![view.found[0].game_ref.clone()];
        let imported = import_winlator_shortcuts_now(&state, view.token, &chosen).unwrap();

        assert!(imported.imported_ids.is_empty());
        assert_eq!(imported.skipped_refs, chosen);
        assert!(state.catalog.read().unwrap().games.is_empty());
        assert!(state.catalog.read().unwrap().winlator_inventory.is_empty());
    }

    /// A reference the WebView made up is not a shortcut. The preview is the
    /// host's own snapshot, and anything outside it resolves to nothing.
    #[test]
    fn an_invented_reference_imports_nothing() {
        let home = temporary_directory("winlator-invented");
        let granted = temporary_directory("winlator-invented-folder");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let state = state_for(&home);
        let view = preview_winlator_shortcuts(&state, Some(&readable(&granted))).unwrap();

        let imported =
            import_winlator_shortcuts_now(&state, view.token, &["shortcut:deadbeef".to_string()])
                .unwrap();
        assert!(imported.imported_ids.is_empty());
        assert_eq!(imported.skipped_refs, ["shortcut:deadbeef"]);
        assert!(state.catalog.read().unwrap().games.is_empty());
    }

    /// The background pass and the user's scan cancel separately. Stopping the
    /// pass — which is what connecting a folder does first — must not cancel the
    /// scan the user is waiting on, which is how the first connect on a device
    /// came back having read nothing at all.
    #[test]
    fn stopping_the_background_pass_does_not_cancel_the_scan_the_user_asked_for() {
        let home = temporary_directory("winlator-cancel");
        let granted = temporary_directory("winlator-cancel-folder");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let state = state_for(&home);

        cancel_winlator_adoption(&state);
        assert!(state.winlator_adoption.cancelled.load(Ordering::Acquire));

        let view = preview_winlator_shortcuts(&state, Some(&readable(&granted))).unwrap();
        assert_eq!(view.found.len(), 1);
    }

    /// Connect a folder and read what is in it, the way the command does
    /// without a device: point the managed profile at the folder, then scan it.
    fn scan_connected(
        catalog: &mut Catalog,
        directory: &Path,
    ) -> Vec<winlator_runner::ScannedWinlatorShortcut> {
        point_managed_winlator_profile_at(catalog, &readable(directory)).unwrap();
        let profile = catalog
            .winlator_profile(AUTO_WINLATOR_PROFILE_ID)
            .cloned()
            .unwrap();
        let source = winlator_runner::shortcut_source_for_profile(&profile).unwrap();
        winlator_runner::scan_winlator_shortcuts(
            &profile,
            source.as_ref(),
            &AtomicBool::new(false),
            winlator_runner::ScanLimits::default(),
            |_| {},
        )
        .unwrap()
        .shortcuts
    }

    fn managed_inventory(catalog: &Catalog) -> Vec<WinlatorShortcutInventoryEntry> {
        catalog
            .winlator_inventory
            .iter()
            .filter(|entry| entry.profile_id == AUTO_WINLATOR_PROFILE_ID)
            .cloned()
            .collect()
    }

    /// The security property this whole flow rests on: a `.desktop` file is a
    /// program Winlator will run, so finding one is never enough to make it a
    /// card. Only the references the user chose are written.
    #[test]
    fn imports_only_the_shortcuts_that_were_chosen() {
        let granted = temporary_directory("winlator-chosen");
        for name in ["Celeste", "Braid", "Doom"] {
            fs::write(
                granted.join(format!("{name}.desktop")),
                exported_winlator_shortcut(name, 2),
            )
            .unwrap();
        }
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        assert_eq!(found.len(), 3);

        // Nothing is in the library yet: a scan is a scan.
        assert!(catalog.winlator_inventory.is_empty());
        assert!(catalog.games.is_empty());

        let chosen = found
            .iter()
            .filter(|shortcut| shortcut.title == "Celeste")
            .cloned()
            .collect::<Vec<_>>();
        let (imported, rejected) =
            apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &chosen, 1).unwrap();

        assert_eq!(imported.len(), 1);
        assert!(rejected.is_empty());
        assert_eq!(managed_inventory(&catalog).len(), 1);
        assert_eq!(managed_inventory(&catalog)[0].title, "Celeste");
        assert_eq!(catalog.games.len(), 1);
        catalog.validate().unwrap();
    }

    /// The background pass reports and writes nothing at all. What it finds is
    /// waiting for an answer, not already in the library.
    #[test]
    fn the_background_pass_reports_what_is_waiting_instead_of_importing_it() {
        let granted = temporary_directory("winlator-waiting");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 1).unwrap();

        // A second shortcut appears in the folder Winlator exports into.
        fs::write(
            granted.join("Braid.desktop"),
            exported_winlator_shortcut("Braid", 3),
        )
        .unwrap();
        let found = scan_connected(&mut catalog, &granted);
        let before = catalog.clone();
        let report = winlator_report_for(&found, &managed_inventory(&catalog));

        assert_eq!(
            report,
            WinlatorShortcutReport {
                pending: 1,
                changed: 0
            }
        );
        assert_eq!(catalog, before);
    }

    /// Winlator rewrites a shortcut whenever the user re-exports it, and the new
    /// file can point at another executable. Refreshing the stored fingerprint
    /// in the background would re-arm it silently, so the pass only counts it —
    /// and the launch guard keeps refusing until the user has looked.
    #[test]
    fn a_rewritten_shortcut_is_reported_and_never_silently_re_armed() {
        let granted = temporary_directory("winlator-rewritten");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 1).unwrap();
        let imported = managed_inventory(&catalog)[0].clone();

        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 9),
        )
        .unwrap();
        let found = scan_connected(&mut catalog, &granted);
        let report = winlator_report_for(&found, &managed_inventory(&catalog));

        assert_eq!(
            report,
            WinlatorShortcutReport {
                pending: 0,
                changed: 1
            }
        );
        assert_eq!(managed_inventory(&catalog)[0], imported);
        assert_ne!(found[0].fingerprint, imported.fingerprint);
    }

    /// Importing the same shortcut twice refreshes one card rather than making a
    /// second, and importing a reference the folder no longer holds is skipped
    /// rather than fabricated.
    #[test]
    fn a_second_import_refreshes_one_card_and_skips_what_is_gone() {
        let granted = temporary_directory("winlator-second-import");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 1).unwrap();
        let (imported, rejected) =
            apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 2).unwrap();

        assert_eq!(imported.len(), 1);
        assert!(rejected.is_empty());
        assert_eq!(managed_inventory(&catalog).len(), 1);
        assert_eq!(catalog.games.len(), 1);

        // A candidate that names a folder outside the profile's grant cannot be
        // written, whatever the preview said.
        let elsewhere = temporary_directory("winlator-second-import-elsewhere");
        let mut stray = found[0].clone();
        stray.game_ref = "shortcut:deadbeef".into();
        stray.shortcut_path = elsewhere.join("Doom.desktop");
        let (imported, rejected) =
            apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &[stray], 3).unwrap();
        assert!(imported.is_empty());
        assert_eq!(rejected, ["shortcut:deadbeef"]);
        catalog.validate().unwrap();
    }

    /// Connecting another folder is allowed to leave cards behind, but never a
    /// card whose shortcut is outside the new grant: it could not be launched,
    /// and the catalog's own scope check would refuse the whole write.
    #[test]
    fn connecting_another_folder_drops_the_cards_from_the_old_one() {
        let granted = temporary_directory("winlator-repoint");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 1).unwrap();
        assert_eq!(catalog.winlator_inventory.len(), 1);

        let elsewhere = temporary_directory("winlator-repoint-elsewhere");
        point_managed_winlator_profile_at(&mut catalog, &readable(&elsewhere)).unwrap();

        assert!(catalog.winlator_inventory.is_empty());
        assert!(!catalog.games.iter().any(|game| matches!(
            &game.launch_target,
            LaunchTarget::Runner { runner_id, .. } if runner_id == WINLATOR_RUNNER_ID
        )));
        assert_eq!(
            catalog.winlator_profiles[0].shortcut_directories,
            vec![fs::canonicalize(&elsewhere).unwrap()]
        );
        // The profile itself survives, so its id — and every card imported into
        // it next — stays stable across the change of folder.
        assert_eq!(catalog.winlator_profiles[0].id, AUTO_WINLATOR_PROFILE_ID);
        catalog.validate().unwrap();
    }

    /// Re-pointing a profile at a folder that still holds its shortcut keeps the
    /// card: the grant changed, the game did not.
    #[test]
    fn reconnecting_the_same_folder_keeps_its_cards() {
        let granted = temporary_directory("winlator-reconnect");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        let found = scan_connected(&mut catalog, &granted);
        apply_winlator_import(&mut catalog, AUTO_WINLATOR_PROFILE_ID, &found, 1).unwrap();
        let before = catalog.clone();

        // What a real reconnect adds: the tree URI for the folder already stored.
        point_managed_winlator_profile_at(
            &mut catalog,
            &WinlatorExportFolder {
                directory: before.winlator_profiles[0].shortcut_directories[0].clone(),
                tree_uri: Some(
                    "content://com.android.externalstorage.documents/tree/primary%3AWinlator"
                        .into(),
                ),
            },
        )
        .unwrap();
        assert_eq!(catalog.winlator_inventory, before.winlator_inventory);
        assert_eq!(catalog.games, before.games);
        catalog.validate().unwrap();
    }

    /// A disabled managed profile is a user saying "not these": the folder is
    /// not read, so nothing is ever waiting for them.
    #[test]
    fn a_disabled_managed_winlator_profile_is_not_scanned() {
        let granted = temporary_directory("winlator-disabled");
        fs::write(
            granted.join("Celeste.desktop"),
            exported_winlator_shortcut("Celeste", 2),
        )
        .unwrap();
        let mut catalog = Catalog::default();
        scan_connected(&mut catalog, &granted);
        catalog.winlator_profiles[0].enabled = false;

        let profile = catalog
            .winlator_profile(AUTO_WINLATOR_PROFILE_ID)
            .cloned()
            .unwrap();
        let source = winlator_runner::shortcut_source_for_profile(&profile).unwrap();
        assert_eq!(
            winlator_runner::scan_winlator_shortcuts(
                &profile,
                source.as_ref(),
                &AtomicBool::new(false),
                winlator_runner::ScanLimits::default(),
                |_| {}
            ),
            Err(winlator_runner::WinlatorRunnerError::ProfileDisabled)
        );
    }

    pub(crate) fn temporary_directory(label: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "orivo-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn detail_projection() -> Arc<GameDetailService> {
        Arc::new(GameDetailService::new(Arc::new(
            game_detail::GameStateStore::in_memory_for_tests(),
        )))
    }

    /// The http-origin form the platforms rewrite `game-media:` into.
    fn media_request(file_name: &str, range: Option<&str>) -> tauri::http::Request<Vec<u8>> {
        let mut builder =
            tauri::http::Request::builder().uri(format!("http://game-media.localhost/{file_name}"));
        if let Some(range) = range {
            builder = builder.header(tauri::http::header::RANGE, range);
        }
        builder.body(Vec::new()).unwrap()
    }

    fn steam_game_fixture() -> steam::SteamGame {
        steam::SteamGame {
            app_id: 480,
            title: "Spacewar".into(),
            installation_path: PathBuf::from("/Users/example/Steam/steamapps/common/Spacewar"),
            manifest_path: PathBuf::from("/Users/example/Steam/steamapps/appmanifest_480.acf"),
            last_updated: Some(1_710_000_000),
            cover_path: Some(PathBuf::from(
                "/Users/example/Steam/appcache/librarycache/480_library_600x900.jpg",
            )),
            hero_path: Some(PathBuf::from(
                "/Users/example/Steam/appcache/librarycache/480_library_hero.jpg",
            )),
        }
    }

    fn owned_game_fixture() -> steam_account::OwnedSteamGame {
        steam_account::OwnedSteamGame {
            app_id: 480,
            title: "Spacewar".into(),
            play_time_seconds: 4_200,
        }
    }
}
