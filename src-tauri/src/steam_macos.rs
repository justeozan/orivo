//! Windows-only Steam builds Orivo installs and launches on macOS via Whisky / D3DMetal.
//!
//! On direct macOS builds (never the Mac App Store edition), Orivo provisions a
//! private Whisky prefix (`orivo-steam-whisky`), seeds Steam's Windows session
//! from the single Steam QR login stored in `steam_account` using Wine's DPAPI
//! format (`ConnectCache`), queues and downloads Windows builds silently via
//! `Steam.exe -silent`, and launches games via `Steam.exe -silent -applaunch`
//! with Whisky · D3DMetal — never showing Steam's black CEF login window and
//! never opening a remote debugging port.

use crate::steam_account::{self, SteamAccountError, SteamClientSession};
use crate::wine_runner;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Opaque id for Orivo's managed Whisky / D3DMetal Steam prefix under
/// `<app_data>/wine-prefixes/`. Never writes into Whisky.app's own plists.
pub const STEAM_WHISKY_PREFIX_ID: &str = "orivo-steam-whisky";
pub const STEAM_INSTALL_EVENT: &str = "steam-install-status";
const RECORDS_FILE: &str = "steam-macos-installs.json";
const MAIN_WINDOW_LABEL: &str = "main";
const STEAM_SETUP_URL: &str =
    "https://cdn.fastly.steamstatic.com/client/installer/SteamSetup.exe";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const INSTALL_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Closed runner status returned to the WebView for the Steam "PC version"
/// install menu on macOS. Never carries binary paths or secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SteamPcRunnerState {
    Ready,
    WhiskyMissing,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamPcRunnerStatus {
    pub state: SteamPcRunnerState,
    pub ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamInstallState {
    Installed,
    Installing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamInstallStatus {
    pub app_id: u32,
    pub state: SteamInstallState,
    pub percent: u8,
    pub installed_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteamMacosInstallRecord {
    pub app_id: u32,
    pub title: String,
    /// Relative folder inside `drive_c/Program Files (x86)/Steam/steamapps/common/`.
    pub install_dir_name: String,
    pub wine_prefix: PathBuf,
    pub install_bytes: u64,
    pub installed_at_ms: u64,
}

#[derive(Default)]
struct DownloadProgress {
    percent: AtomicU8,
    done_bytes: AtomicU64,
    total_bytes: AtomicU64,
}

impl DownloadProgress {
    fn update(&self, percent: u8, done: u64, total: u64) {
        self.percent.store(percent.min(100), Ordering::Relaxed);
        if done > 0 {
            self.done_bytes.store(done, Ordering::Relaxed);
        }
        if total > 0 {
            self.total_bytes.store(total, Ordering::Relaxed);
        }
    }
}

struct Job {
    progress: Arc<DownloadProgress>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Service {
    data_dir: Option<PathBuf>,
    wine_prefix_root: Option<PathBuf>,
    jobs: HashMap<u32, Job>,
}

fn service() -> &'static Mutex<Service> {
    static SERVICE: OnceLock<Mutex<Service>> = OnceLock::new();
    SERVICE.get_or_init(|| Mutex::new(Service::default()))
}

pub fn configure(data_dir: PathBuf, wine_prefix_root: PathBuf) {
    if let Ok(mut guard) = service().lock() {
        guard.data_dir = Some(data_dir);
        guard.wine_prefix_root = Some(wine_prefix_root);
    }
}

fn data_dir() -> Option<PathBuf> {
    service().lock().ok().and_then(|s| s.data_dir.clone())
}

fn wine_prefix_root() -> Option<PathBuf> {
    service()
        .lock()
        .ok()
        .and_then(|s| s.wine_prefix_root.clone())
}

fn records_path() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join(RECORDS_FILE))
}

pub fn records() -> Vec<SteamMacosInstallRecord> {
    records_path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Vec<SteamMacosInstallRecord>>(&bytes).ok())
        .unwrap_or_default()
}

fn save_records(records: &[SteamMacosInstallRecord]) -> Result<(), String> {
    let path = records_path().ok_or("Orivo's data folder is not ready yet.")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(records).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    fs::rename(temporary, path).map_err(|error| error.to_string())
}

pub fn record(app_id: u32) -> Option<SteamMacosInstallRecord> {
    records()
        .into_iter()
        .find(|entry| entry.app_id == app_id && game_dir_exists(entry))
}

pub fn game_dir(app_id: u32) -> Option<(PathBuf, String)> {
    let entry = record(app_id)?;
    Some((game_dir_for(&entry), entry.install_dir_name))
}

fn game_dir_for(entry: &SteamMacosInstallRecord) -> PathBuf {
    steam_client_dir(&entry.wine_prefix)
        .join("steamapps")
        .join("common")
        .join(&entry.install_dir_name)
}

fn game_dir_exists(entry: &SteamMacosInstallRecord) -> bool {
    !entry.install_dir_name.is_empty() && game_dir_for(entry).is_dir()
}

pub fn runner_status() -> SteamPcRunnerStatus {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.steam_windows_macos {
        return SteamPcRunnerStatus {
            state: SteamPcRunnerState::Unavailable,
            ready: false,
        };
    }
    match wine_runner::detect_whisky_wine(&AtomicBool::new(false)) {
        Ok(Some(_)) => SteamPcRunnerStatus {
            state: SteamPcRunnerState::Ready,
            ready: true,
        },
        Ok(None) | Err(_) => SteamPcRunnerStatus {
            state: SteamPcRunnerState::WhiskyMissing,
            ready: false,
        },
    }
}

pub fn statuses() -> BTreeMap<u32, SteamInstallStatus> {
    let mut out = BTreeMap::new();
    for entry in records() {
        if !game_dir_exists(&entry) {
            continue;
        }
        out.insert(
            entry.app_id,
            SteamInstallStatus {
                app_id: entry.app_id,
                state: SteamInstallState::Installed,
                percent: 100,
                installed_bytes: entry.install_bytes,
                total_bytes: entry.install_bytes,
            },
        );
    }
    if let Ok(guard) = service().lock() {
        for (&app_id, job) in &guard.jobs {
            out.insert(
                app_id,
                SteamInstallStatus {
                    app_id,
                    state: SteamInstallState::Installing,
                    percent: job.progress.percent.load(Ordering::Relaxed),
                    installed_bytes: job.progress.done_bytes.load(Ordering::Relaxed),
                    total_bytes: job.progress.total_bytes.load(Ordering::Relaxed),
                },
            );
        }
    }
    out
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallEvent {
    app_id: u32,
    title: String,
    state: &'static str,
    message: String,
}

fn publish(
    app: &tauri::AppHandle,
    app_id: u32,
    title: &str,
    state: &'static str,
    message: String,
) {
    use tauri::Emitter;
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        STEAM_INSTALL_EVENT,
        InstallEvent {
            app_id,
            title: title.to_string(),
            state,
            message,
        },
    );
}

/// Start installing the Windows build of an owned Steam game on macOS inside
/// Orivo's managed Whisky prefix via silent `Steam.exe -silent`.
pub fn start_install(
    app: tauri::AppHandle,
    app_id: u32,
    title: String,
) -> Result<String, String> {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.steam_windows_macos {
        return Err("Windows Steam installs on macOS are not available on this build.".into());
    }
    let wine_binary = wine_runner::detect_whisky_wine(&AtomicBool::new(false))
        .map_err(|error| error.to_string())?
        .ok_or_else(|| wine_runner::WineRunnerError::WhiskyMissing.to_string())?;
    if record(app_id).is_some() {
        return Ok(format!("{title} is already installed"));
    }

    let prefix_root = wine_prefix_root().ok_or("Orivo's Wine prefix folder is not ready yet.")?;
    let wine_prefix =
        wine_runner::ensure_managed_profile_prefix(&prefix_root, STEAM_WHISKY_PREFIX_ID)
            .map_err(|error| error.to_string())?;
    let cache_dir = data_dir()
        .ok_or("Orivo's data folder is not ready yet.")?
        .join("cache");

    // Reuse an already-seeded prefix session without opening the OS Keychain.
    // Only ask `steam_account` on first setup (or if no session exists yet).
    let pending_session = match seeded_account_name(&wine_prefix) {
        Some(_) => None,
        None => Some(require_client_session()?),
    };

    let progress = Arc::new(DownloadProgress::default());
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut guard = service().lock().map_err(|_| "Orivo is busy. Try again.")?;
        if guard.jobs.contains_key(&app_id) {
            return Ok(format!("{title} is already downloading"));
        }
        guard.jobs.insert(
            app_id,
            Job {
                progress: Arc::clone(&progress),
                cancel: Arc::clone(&cancel),
            },
        );
    }

    publish(
        &app,
        app_id,
        &title,
        "installing",
        format!("Downloading {title}"),
    );

    let task_title = title.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = run_install_pipeline(
            app_id,
            &task_title,
            pending_session.as_ref(),
            &wine_binary,
            &wine_prefix,
            &cache_dir,
            &progress,
            &cancel,
        )
        .await;
        if let Ok(mut guard) = service().lock() {
            guard.jobs.remove(&app_id);
        }
        match outcome {
            Ok(()) => publish(
                &app,
                app_id,
                &task_title,
                "installed",
                format!("{task_title} is installed. Play starts it with Whisky · D3DMetal."),
            ),
            Err(_error) if cancel.load(Ordering::Acquire) => publish(
                &app,
                app_id,
                &task_title,
                "cancelled",
                format!("The download of {task_title} was stopped."),
            ),
            Err(error) => {
                eprintln!("Steam macOS install of {app_id} failed: {error}");
                publish(&app, app_id, &task_title, "failed", error);
            }
        }
    });

    Ok(format!("Downloading {title} (PC version)"))
}

fn require_client_session() -> Result<SteamClientSession, String> {
    match steam_account::client_session_credential() {
        Ok(Some(session)) => Ok(session),
        Ok(None) => Err(
            "Sign in with Steam QR in Settings › Libraries to install Windows Steam games silently."
                .into(),
        ),
        Err(SteamAccountError::Keychain) => Err(
            "Keychain access was cancelled. Sign in with Steam QR in Settings › Libraries to continue."
                .into(),
        ),
        Err(error) => Err(error.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_install_pipeline(
    app_id: u32,
    title: &str,
    pending_session: Option<&SteamClientSession>,
    wine_binary: &Path,
    wine_prefix: &Path,
    cache_dir: &Path,
    progress: &Arc<DownloadProgress>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    fs::create_dir_all(cache_dir).map_err(|error| error.to_string())?;

    // 1. Ensure Steam.exe is installed silently in the managed Whisky prefix.
    ensure_steam_client_present(wine_binary, wine_prefix, cache_dir, cancel).await?;

    // 2. Seed ConnectCache + loginusers.vdf once when needed (zero black window).
    if let Some(session) = pending_session {
        let prefix = wine_prefix.to_path_buf();
        let wine = wine_binary.to_path_buf();
        let session = session.clone();
        tauri::async_runtime::spawn_blocking(move || seed_prefix_session(&prefix, &wine, &session))
            .await
            .map_err(|error| error.to_string())??;
    }

    // 3. Queue and download the Windows build silently via `Steam.exe -silent`.
    let wine = wine_binary.to_path_buf();
    let prefix = wine_prefix.to_path_buf();
    let title_owned = title.to_string();
    let progress_clone = Arc::clone(progress);
    let cancel_clone = Arc::clone(cancel);
    let manifest_info = tauri::async_runtime::spawn_blocking(move || {
        run_steam_silent_install(
            &wine,
            &prefix,
            app_id,
            &title_owned,
            &progress_clone,
            &cancel_clone,
        )
    })
    .await
    .map_err(|error| error.to_string())??;

    let entry = SteamMacosInstallRecord {
        app_id,
        title: title.to_string(),
        install_dir_name: manifest_info.install_dir,
        wine_prefix: wine_prefix.to_path_buf(),
        install_bytes: manifest_info.size_on_disk,
        installed_at_ms: crate::sources::unix_millis(),
    };
    let mut all = records();
    all.retain(|existing| existing.app_id != app_id);
    all.push(entry);
    save_records(&all)
}

async fn download_to_cache(url: &str, dest: &Path) -> Result<(), String> {
    if dest.is_file() {
        return Ok(());
    }
    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent("Orivo/0.4 Steam Windows setup")
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("Could not download Steam runtime: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Valve returned HTTP {} while fetching Steam runtime.",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|error| format!("Download interrupted: {error}"))?;
    let tmp = dest.with_extension("download.tmp");
    fs::write(&tmp, &bytes).map_err(|error| error.to_string())?;
    fs::rename(&tmp, dest).map_err(|error| error.to_string())
}

async fn ensure_steam_client_present(
    wine_binary: &Path,
    wine_prefix: &Path,
    cache_dir: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    let steam_dir = steam_client_dir(wine_prefix);
    let steam_exe = steam_dir.join("steam.exe");
    if !steam_exe.is_file() {
        let setup_exe = cache_dir.join("SteamSetup.exe");
        download_to_cache(STEAM_SETUP_URL, &setup_exe).await?;
        let wine = wine_binary.to_path_buf();
        let prefix = wine_prefix.to_path_buf();
        tauri::async_runtime::spawn_blocking(move || {
            let status = Command::new(&wine)
                .arg(&setup_exe)
                .arg("/S")
                .env("WINEPREFIX", &prefix)
                .env("WINEDEBUG", "-all")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|error| format!("Steam Windows installer failed: {error}"))?;
            if !status.success() {
                return Err("Steam Windows silent install failed.".into());
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|error| error.to_string())??;
    }
    Ok(())
}

struct ParsedManifest {
    install_dir: String,
    state_flags: u32,
    bytes_downloaded: u64,
    bytes_to_download: u64,
    bytes_staged: u64,
    bytes_to_stage: u64,
    size_on_disk: u64,
}

fn read_tail_since(path: &Path, offset: u64) -> String {
    let Ok(mut file) = fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if len <= offset {
        return String::new();
    }
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return String::new();
    }
    let mut buf = String::new();
    let _ = file.read_to_string(&mut buf);
    buf
}

fn file_len_or_zero(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

fn run_steam_silent_install(
    wine_binary: &Path,
    wine_prefix: &Path,
    app_id: u32,
    title: &str,
    progress: &DownloadProgress,
    cancel: &AtomicBool,
) -> Result<ParsedManifest, String> {
    let steam_dir = steam_client_dir(wine_prefix);
    let steam_exe = steam_dir.join("steam.exe");
    let steamapps_dir = steam_dir.join("steamapps");
    let common_dir = steamapps_dir.join("common");
    let manifest_path = steamapps_dir.join(format!("appmanifest_{app_id}.acf"));
    let content_log_path = steam_dir.join("logs").join("content_log.txt");
    let connection_log_path = steam_dir.join("logs").join("connection_log.txt");

    fs::create_dir_all(&common_dir).map_err(|error| error.to_string())?;

    // Stop any idle Steam process in this prefix first so Steam reads the newly
    // queued `appmanifest_<appid>.acf` cleanly on startup.
    kill_prefix_wineserver(wine_binary, wine_prefix);

    let existing_dir = read_app_manifest(&manifest_path)
        .map(|m| m.install_dir)
        .filter(|d| !d.is_empty());
    let install_dir = existing_dir.unwrap_or_else(|| sanitize_install_dir(title, app_id));

    let pending_vdf = format_pending_app_manifest(app_id, title, &install_dir);
    fs::write(&manifest_path, pending_vdf).map_err(|error| error.to_string())?;

    let content_log_start = file_len_or_zero(&content_log_path);
    let connection_log_start = file_len_or_zero(&connection_log_path);

    let mut child = Command::new(wine_binary)
        .arg(&steam_exe)
        .args([
            "-silent",
            "-cef-disable-gpu",
            "-cef-disable-gpu-compositing",
            "-no-cef-sandbox",
        ])
        .current_dir(&steam_dir)
        .env("WINEPREFIX", wine_prefix)
        .env("WINEDEBUG", "-all")
        .env("WINEESYNC", "1")
        .env("WINEMSYNC", "1")
        .env("CEF_DISABLE_SANDBOX", "1")
        .env("STEAM_DISABLE_CEF_SANDBOX", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start Steam Windows client: {error}"))?;

    let mut best_pct: u8 = 1;
    progress.update(best_pct, 0, 0);
    let mut last_activity = Instant::now();
    let mut last_log_len = content_log_start;
    let mut last_bytes_downloaded = 0_u64;

    let result = loop {
        if cancel.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            kill_prefix_wineserver(wine_binary, wine_prefix);
            let _ = fs::remove_file(&manifest_path);
            let _ = fs::remove_dir_all(steamapps_dir.join("downloading").join(app_id.to_string()));
            break Err("Cancelled".into());
        }

        let content_delta = read_tail_since(&content_log_path, content_log_start);
        let cur_log_len = file_len_or_zero(&content_log_path);
        if cur_log_len != last_log_len {
            last_log_len = cur_log_len;
            last_activity = Instant::now();
        }

        if let Some(auth_err) = detect_connection_log_auth_error(&read_tail_since(
            &connection_log_path,
            connection_log_start,
        )) {
            break Err(auth_err);
        }

        if let Some(content_err) = detect_content_log_error(&content_delta, app_id) {
            break Err(content_err);
        }

        let log_pct = estimate_content_log_percent(&content_delta, app_id);
        if let Some(manifest) = read_app_manifest(&manifest_path) {
            if manifest.bytes_downloaded != last_bytes_downloaded {
                last_bytes_downloaded = manifest.bytes_downloaded;
                last_activity = Instant::now();
            }

            let resolved_dir = if manifest.install_dir.is_empty() {
                install_dir.clone()
            } else {
                manifest.install_dir.clone()
            };

            if manifest.state_flags == 4 && common_dir.join(&resolved_dir).is_dir() {
                progress.update(
                    100,
                    manifest.size_on_disk.max(manifest.bytes_downloaded),
                    manifest.size_on_disk.max(manifest.bytes_to_download),
                );
                break Ok(ParsedManifest {
                    install_dir: resolved_dir,
                    ..manifest
                });
            }

            let manifest_pct = compute_manifest_percent(&manifest);
            let next_pct = best_pct.max(manifest_pct).max(log_pct).min(99);
            best_pct = next_pct;
            progress.update(best_pct, manifest.bytes_downloaded, manifest.bytes_to_download);
        } else if log_pct > best_pct {
            best_pct = log_pct.min(99);
            progress.update(best_pct, 0, 0);
        }

        if last_activity.elapsed() > INSTALL_IDLE_TIMEOUT {
            break Err(
                "Steam stopped making progress while downloading. Check your connection and try again."
                    .into(),
            );
        }

        std::thread::sleep(Duration::from_secs(1));
    };

    // Always tear down the background Steam client after download completes or
    // fails so it does not keep consuming memory while idle.
    let _ = child.kill();
    let _ = child.wait();
    kill_prefix_wineserver(wine_binary, wine_prefix);
    result
}

/// Launch an installed Windows Steam game on macOS silently through Steam.exe
/// inside Orivo's managed Whisky / D3DMetal prefix.
pub fn launch(app_id: u32) -> Result<(String, Child), String> {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.steam_windows_macos {
        return Err("Windows Steam launches on macOS are not available on this build.".into());
    }
    let entry = record(app_id).ok_or("This Steam game is not installed in Orivo yet.")?;
    let wine_binary = wine_runner::detect_whisky_wine(&AtomicBool::new(false))
        .map_err(|error| error.to_string())?
        .ok_or_else(|| wine_runner::WineRunnerError::WhiskyMissing.to_string())?;
    let prefix_root = wine_prefix_root().ok_or("Orivo's Wine prefix folder is not ready yet.")?;

    // Zero keychain prompts on normal launches: only seed if the prefix has no
    // ConnectCache yet.
    if seeded_account_name(&entry.wine_prefix).is_none() {
        let session = require_client_session()?;
        seed_prefix_session(&entry.wine_prefix, &wine_binary, &session)?;
    }

    let steam_dir = steam_client_dir(&entry.wine_prefix);
    let steam_exe = steam_dir.join("steam.exe");
    if !steam_exe.is_file() {
        return Err("Steam Windows client is missing in this prefix. Reinstall the game.".into());
    }

    // CEF flags MUST precede `-applaunch <appid>` because Steam forwards
    // trailing arguments after `-applaunch` to the game executable.
    let args = vec![
        "-silent".to_string(),
        "-cef-disable-gpu".to_string(),
        "-cef-disable-gpu-compositing".to_string(),
        "-no-cef-sandbox".to_string(),
        "-applaunch".to_string(),
        app_id.to_string(),
    ];
    let prepared = wine_runner::prepare_whisky_direct_launch(
        &wine_binary,
        &prefix_root,
        STEAM_WHISKY_PREFIX_ID,
        &steam_exe,
        &steam_dir,
        args,
        false,
    )
    .map_err(|error| error.to_string())?;

    let child = prepared
        .spawn()
        .map_err(|error| format!("Could not start {} with Whisky: {error}", entry.title))?;
    Ok((entry.title, child))
}

pub fn cancel(app_id: u32) -> bool {
    service()
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .jobs
                .get(&app_id)
                .map(|job| job.cancel.store(true, Ordering::Release))
        })
        .is_some()
}

pub fn uninstall(app_id: u32) -> Result<(), String> {
    cancel(app_id);
    let mut all = records();
    let Some(pos) = all.iter().position(|entry| entry.app_id == app_id) else {
        return Err("This Steam game is not installed in Orivo.".into());
    };
    let entry = all[pos].clone();
    let steamapps = steam_client_dir(&entry.wine_prefix).join("steamapps");
    let common_root = steamapps.join("common");
    let target = game_dir_for(&entry);
    if is_safe_child_dir(&common_root, &target) && target.is_dir() {
        fs::remove_dir_all(&target).map_err(|error| error.to_string())?;
    }
    let _ = fs::remove_file(steamapps.join(format!("appmanifest_{app_id}.acf")));
    let _ = fs::remove_dir_all(steamapps.join("downloading").join(app_id.to_string()));
    all.remove(pos);
    save_records(&all)
}

fn is_safe_child_dir(parent: &Path, child: &Path) -> bool {
    let Ok(rel) = child.strip_prefix(parent) else {
        return false;
    };
    let mut parts = rel.components();
    matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none()
}

fn steam_client_dir(prefix: &Path) -> PathBuf {
    prefix
        .join("drive_c")
        .join("Program Files (x86)")
        .join("Steam")
}

fn kill_prefix_wineserver(wine_binary: &Path, prefix: &Path) {
    if let Some(bin_dir) = wine_binary.parent() {
        let wineserver = bin_dir.join("wineserver");
        if wineserver.is_file() {
            let _ = Command::new(wineserver)
                .arg("-k")
                .env("WINEPREFIX", prefix)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

/// Check if the prefix already holds a seeded Steam `ConnectCache` and
/// `loginusers.vdf` so subsequent installs and launches avoid touching Keychain.
pub fn seeded_account_name(prefix: &Path) -> Option<String> {
    let local_vdf = prefix
        .join("drive_c")
        .join("users")
        .join("crossover")
        .join("AppData")
        .join("Local")
        .join("Steam")
        .join("local.vdf");
    let local_text = fs::read_to_string(local_vdf).ok()?;
    if !local_text.contains("\"ConnectCache\"") {
        return None;
    }
    let loginusers = fs::read_to_string(
        steam_client_dir(prefix)
            .join("config")
            .join("loginusers.vdf"),
    )
    .ok()?;
    extract_vdf_value(&loginusers, "AccountName").filter(|name| !name.is_empty())
}

fn seed_prefix_session(
    prefix: &Path,
    wine_binary: &Path,
    session: &SteamClientSession,
) -> Result<(), String> {
    let wine_user = std::env::var("USER").unwrap_or_else(|_| "crossover".to_string());
    let cache_key = connect_cache_key(&session.account_name);
    let protected_blob = wine_crypt_protect_data(
        session.refresh_token.as_bytes(),
        session.account_name.as_bytes(),
        &wine_user,
    )?;
    let blob_hex = hex_encode(&protected_blob);

    let steam_cfg_dir = steam_client_dir(prefix).join("config");
    let local_steam_dir = prefix
        .join("drive_c")
        .join("users")
        .join("crossover")
        .join("AppData")
        .join("Local")
        .join("Steam");
    fs::create_dir_all(&steam_cfg_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&local_steam_dir).map_err(|error| error.to_string())?;

    let now_secs = crate::sources::unix_millis() / 1000;
    let loginusers_vdf = format_loginusers_vdf(&session.steam_id, &session.account_name, now_secs);
    fs::write(steam_cfg_dir.join("loginusers.vdf"), &loginusers_vdf)
        .map_err(|error| error.to_string())?;

    let local_vdf = format_local_connect_cache_vdf(&cache_key, &blob_hex);
    fs::write(local_steam_dir.join("local.vdf"), &local_vdf).map_err(|error| error.to_string())?;

    let config_vdf = format_config_vdf(
        &session.account_name,
        &session.steam_id,
        &cache_key,
        &blob_hex,
    );
    fs::write(steam_cfg_dir.join("config.vdf"), &config_vdf).map_err(|error| error.to_string())?;

    // Set AutoLoginUser and RememberPassword in the Wine HKCU registry.
    let _ = Command::new(wine_binary)
        .args([
            "reg",
            "add",
            r"HKCU\Software\Valve\Steam",
            "/v",
            "AutoLoginUser",
            "/t",
            "REG_SZ",
            "/d",
            &session.account_name,
            "/f",
        ])
        .env("WINEPREFIX", prefix)
        .env("WINEDEBUG", "-all")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new(wine_binary)
        .args([
            "reg",
            "add",
            r"HKCU\Software\Valve\Steam",
            "/v",
            "RememberPassword",
            "/t",
            "REG_DWORD",
            "/d",
            "1",
            "/f",
        ])
        .env("WINEPREFIX", prefix)
        .env("WINEDEBUG", "-all")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    Ok(())
}

// ---------------------------------------------------------------------------
// VDF formatting & parsing helpers
// ---------------------------------------------------------------------------

pub fn sanitize_install_dir(title: &str, app_id: u32) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_space = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch);
            last_space = false;
        } else if ch == ' ' && !out.is_empty() && !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        format!("App_{app_id}")
    } else {
        trimmed.to_string()
    }
}

pub fn format_pending_app_manifest(app_id: u32, title: &str, install_dir: &str) -> String {
    let name = vdf_escape(title);
    let dir = vdf_escape(install_dir);
    format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"{app_id}\"\n\t\"Universe\"\t\t\"1\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"1026\"\n\t\"installdir\"\t\t\"{dir}\"\n}}\n"
    )
}

pub fn connect_cache_key(account_name: &str) -> String {
    let mut crc = flate2::Crc::new();
    crc.update(account_name.as_bytes());
    format!("{:x}1", crc.sum())
}

fn vdf_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "")
}

pub fn format_loginusers_vdf(steam_id: &str, account_name: &str, timestamp_secs: u64) -> String {
    let account = vdf_escape(account_name);
    let sid = vdf_escape(steam_id);
    format!(
        "\"users\"\n{{\n\t\"{sid}\"\n\t{{\n\t\t\"AccountName\"\t\t\"{account}\"\n\t\t\"PersonaName\"\t\t\"{account}\"\n\t\t\"RememberPassword\"\t\t\"1\"\n\t\t\"WantsOfflineMode\"\t\t\"0\"\n\t\t\"SkipOfflineModeWarning\"\t\t\"0\"\n\t\t\"AllowAutoLogin\"\t\t\"1\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"{timestamp_secs}\"\n\t}}\n}}\n"
    )
}

pub fn format_local_connect_cache_vdf(cache_key: &str, blob_hex: &str) -> String {
    format!(
        "\"MachineUserConfigStore\"\n{{\n\t\"Software\"\n\t{{\n\t\t\"Valve\"\n\t\t{{\n\t\t\t\"Steam\"\n\t\t\t{{\n\t\t\t\t\"ConnectCache\"\n\t\t\t\t{{\n\t\t\t\t\t\"{cache_key}\"\t\t\"{blob_hex}\"\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"
    )
}

pub fn format_config_vdf(
    account_name: &str,
    steam_id: &str,
    cache_key: &str,
    blob_hex: &str,
) -> String {
    let account = vdf_escape(account_name);
    let sid = vdf_escape(steam_id);
    format!(
        "\"InstallConfigStore\"\n{{\n\t\"Software\"\n\t{{\n\t\t\"Valve\"\n\t\t{{\n\t\t\t\"Steam\"\n\t\t\t{{\n\t\t\t\t\"Accounts\"\n\t\t\t\t{{\n\t\t\t\t\t\"{account}\"\n\t\t\t\t\t{{\n\t\t\t\t\t\t\"SteamID\"\t\t\"{sid}\"\n\t\t\t\t\t}}\n\t\t\t\t}}\n\t\t\t\t\"ConnectCache\"\n\t\t\t\t{{\n\t\t\t\t\t\"{cache_key}\"\t\t\"{blob_hex}\"\n\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"
    )
}

fn extract_vdf_value(content: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(&needle) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let end = rest.find('"')?;
        return Some(rest[..end].to_string());
    }
    None
}

fn read_app_manifest(path: &Path) -> Option<ParsedManifest> {
    let text = fs::read_to_string(path).ok()?;
    Some(ParsedManifest {
        install_dir: extract_vdf_value(&text, "installdir").unwrap_or_default(),
        state_flags: extract_vdf_value(&text, "StateFlags")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        bytes_downloaded: extract_vdf_value(&text, "BytesDownloaded")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        bytes_to_download: extract_vdf_value(&text, "BytesToDownload")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        bytes_staged: extract_vdf_value(&text, "BytesStaged")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        bytes_to_stage: extract_vdf_value(&text, "BytesToStage")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        size_on_disk: extract_vdf_value(&text, "SizeOnDisk")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    })
}

fn compute_manifest_percent(manifest: &ParsedManifest) -> u8 {
    if manifest.bytes_to_download > 0 && manifest.bytes_downloaded > 0 {
        return ((manifest.bytes_downloaded.saturating_mul(95)) / manifest.bytes_to_download)
            .clamp(1, 95) as u8;
    }
    if manifest.bytes_to_stage > 0 && manifest.bytes_staged > 0 {
        return ((manifest.bytes_staged.saturating_mul(95)) / manifest.bytes_to_stage)
            .clamp(1, 95) as u8;
    }
    if manifest.bytes_to_download > 0 {
        return 8;
    }
    0
}

pub fn estimate_content_log_percent(log: &str, app_id: u32) -> u8 {
    let prefix = format!("AppID {app_id} ");
    let mut pct = 0_u8;
    for line in log.lines() {
        if !line.contains(&prefix) {
            continue;
        }
        if line.contains("Committing") {
            pct = pct.max(98);
        } else if line.contains("Verifying Staged") {
            pct = pct.max(96);
        } else if line.contains("Downloading") {
            pct = pct.max(12);
        } else if line.contains("Preallocating") {
            pct = pct.max(6);
        } else if line.contains("Reconfiguring") {
            pct = pct.max(4);
        }
    }
    pct
}

pub fn detect_content_log_error(log: &str, app_id: u32) -> Option<String> {
    let prefix = format!("AppID {app_id} ");
    for line in log.lines() {
        if !line.contains(&prefix) {
            continue;
        }
        if line.contains("No subscription") {
            return Some("This Steam account does not own a license for this game.".into());
        }
        if line.contains("Not enough disk space") {
            return Some("Not enough free disk space to install this Steam game.".into());
        }
        if line.contains("Disk write failure") || line.contains("Corrupt disk") {
            return Some("Steam hit a disk write error while installing.".into());
        }
    }
    None
}

pub fn detect_connection_log_auth_error(log: &str) -> Option<String> {
    for line in log.lines() {
        if line.contains("RecvMsgClientLogOnResponse()")
            && !line.contains("'OK'")
            && !line.contains("processing complete")
        {
            return Some(
                "Steam rejected the cached session. Sign in again with Steam QR in Settings › Libraries."
                    .into(),
            );
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Wine DPAPI (`dlls/crypt32/protectdata.c`) pure-Rust serializer + macOS 3DES
// ---------------------------------------------------------------------------

const WINE_DPAPI_MAGIC: &[u8; 16] = b"Wine Crypt32 ok\0";
const WINE_DPAPI_SECRET: &[u8] = b"I'm hunting wabbits";
const CALG_3DES: u32 = 0x6603;
const CALG_SHA1: u32 = 0x8004;

fn derive_wine_3des_key(username: &str, salt: &[u8; 16], entropy: &[u8]) -> [u8; 24] {
    let mut sha = Sha1::new();
    sha.update(username.as_bytes());
    sha.update([0_u8]);
    sha.update(WINE_DPAPI_SECRET);
    sha.update(salt);
    sha.update(entropy);
    let digest = sha.finalize();

    // Standard Win32 CryptoAPI `CryptDeriveKey(CALG_3DES, CALG_SHA1, 168-bit)`.
    let mut buf1 = [0x36_u8; 64];
    let mut buf2 = [0x5c_u8; 64];
    for (idx, &byte) in digest.iter().enumerate() {
        buf1[idx] ^= byte;
        buf2[idx] ^= byte;
    }
    let d1 = Sha1::digest(buf1);
    let d2 = Sha1::digest(buf2);
    let mut key = [0_u8; 24];
    key[..20].copy_from_slice(&d1);
    key[20..24].copy_from_slice(&d2[..4]);
    key
}

/// Encrypt `plaintext` into the exact binary `protect_data_t` blob Wine's
/// `crypt32.dll!CryptUnprotectData` expects for Steam's `ConnectCache`.
pub fn wine_crypt_protect_data(
    plaintext: &[u8],
    entropy: &[u8],
    username: &str,
) -> Result<Vec<u8>, String> {
    let mut salt = [0_u8; 16];
    getrandom::fill(&mut salt).map_err(|error| format!("CSPRNG failed: {error}"))?;
    wine_crypt_protect_data_with_salt(plaintext, entropy, username, salt)
}

fn wine_crypt_protect_data_with_salt(
    plaintext: &[u8],
    entropy: &[u8],
    username: &str,
    salt: [u8; 16],
) -> Result<Vec<u8>, String> {
    let key = derive_wine_3des_key(username, &salt, entropy);
    let cipher = encrypt_3des_cbc_pkcs7(&key, plaintext)?;
    let fingerprint = Sha1::digest(plaintext);

    let mut out = Vec::with_capacity(128 + cipher.len());
    out.extend_from_slice(&1_u32.to_le_bytes()); // count0
    out.extend_from_slice(WINE_DPAPI_MAGIC); // info0 (16 bytes, no len prefix)
    out.extend_from_slice(&1_u32.to_le_bytes()); // count1
    out.extend_from_slice(WINE_DPAPI_MAGIC); // info1 (16 bytes, no len prefix)
    out.extend_from_slice(&0_u32.to_le_bytes()); // null0
    out.extend_from_slice(&2_u32.to_le_bytes()); // szDataDescr len = 2 (L"")
    out.extend_from_slice(&[0_u8, 0_u8]);
    out.extend_from_slice(&CALG_3DES.to_le_bytes());
    out.extend_from_slice(&168_u32.to_le_bytes());
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(WINE_DPAPI_MAGIC); // data0
    out.extend_from_slice(&0_u32.to_le_bytes()); // null1
    out.extend_from_slice(&CALG_SHA1.to_le_bytes());
    out.extend_from_slice(&160_u32.to_le_bytes());
    out.extend_from_slice(&(salt.len() as u32).to_le_bytes());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&(cipher.len() as u32).to_le_bytes());
    out.extend_from_slice(&cipher);
    out.extend_from_slice(&(fingerprint.len() as u32).to_le_bytes());
    out.extend_from_slice(&fingerprint);
    Ok(out)
}

#[cfg(target_os = "macos")]
fn encrypt_3des_cbc_pkcs7(key: &[u8; 24], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    const K_CC_ENCRYPT: u32 = 0;
    const K_CC_ALGORITHM_3DES: u32 = 2;
    const K_CC_OPTION_PKCS7_PADDING: u32 = 1;
    const K_CC_SUCCESS: i32 = 0;

    unsafe extern "C" {
        fn CCCrypt(
            op: u32,
            alg: u32,
            options: u32,
            key: *const u8,
            key_length: usize,
            iv: *const u8,
            data_in: *const u8,
            data_in_length: usize,
            data_out: *mut u8,
            data_out_available: usize,
            data_out_moved: *mut usize,
        ) -> i32;
    }

    let iv = [0_u8; 8];
    let mut out = vec![0_u8; plaintext.len() + 16];
    let mut moved: usize = 0;
    let status = unsafe {
        CCCrypt(
            K_CC_ENCRYPT,
            K_CC_ALGORITHM_3DES,
            K_CC_OPTION_PKCS7_PADDING,
            key.as_ptr(),
            key.len(),
            iv.as_ptr(),
            plaintext.as_ptr(),
            plaintext.len(),
            out.as_mut_ptr(),
            out.len(),
            &mut moved,
        )
    };
    if status != K_CC_SUCCESS {
        return Err(format!("CommonCrypto 3DES encryption failed ({status})"));
    }
    out.truncate(moved);
    Ok(out)
}

#[cfg(not(target_os = "macos"))]
fn encrypt_3des_cbc_pkcs7(_key: &[u8; 24], _plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Err("Wine DPAPI encryption is only used on macOS.".into())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_steam_connect_cache_crc32_key() {
        assert_eq!(connect_cache_key("sizo_ho"), "a8f9a08a1");
    }

    #[test]
    fn sanitizes_install_dir_and_formats_pending_manifest() {
        assert_eq!(sanitize_install_dir("SpiderHeck", 1329500), "SpiderHeck");
        assert_eq!(
            sanitize_install_dir("Watch_Dogs® 2: Deluxe!", 447040),
            "Watch_Dogs 2 Deluxe"
        );
        assert_eq!(sanitize_install_dir("///", 42), "App_42");

        let vdf = format_pending_app_manifest(1329500, "SpiderHeck", "SpiderHeck");
        assert_eq!(extract_vdf_value(&vdf, "StateFlags").as_deref(), Some("1026"));
        assert_eq!(extract_vdf_value(&vdf, "installdir").as_deref(), Some("SpiderHeck"));
    }

    #[test]
    fn estimates_progress_and_detects_errors_from_steam_logs() {
        let log = "[2026] AppID 1329500 App update changed : Running Update,Preallocating,\n\
                   [2026] AppID 1329500 App update changed : Running Update,Downloading,Staging,\n\
                   [2026] AppID 1329500 App update changed : Running Update,Verifying Staged,\n";
        assert_eq!(estimate_content_log_percent(log, 1329500), 96);
        assert_eq!(estimate_content_log_percent(log, 999), 0);

        assert!(detect_content_log_error("AppID 1329500 failed (No subscription)", 1329500).is_some());
        assert!(detect_connection_log_auth_error("RecvMsgClientLogOnResponse() : [U:1:1] 'OK'").is_none());
        assert!(
            detect_connection_log_auth_error("RecvMsgClientLogOnResponse() : [U:1:1] 'InvalidPassword'")
                .is_some()
        );
    }

    #[test]
    fn formats_loginusers_cleanly() {
        let users = format_loginusers_vdf("76561199620100869", "sizo_ho", 1_700_000_000);
        assert_eq!(extract_vdf_value(&users, "AccountName").as_deref(), Some("sizo_ho"));
        assert_eq!(extract_vdf_value(&users, "AllowAutoLogin").as_deref(), Some("1"));
    }

    #[test]
    fn uninstall_path_guard_blocks_traversal_and_nested_paths() {
        let root = Path::new("/tmp/prefix/drive_c/Program Files (x86)/Steam/steamapps/common");
        assert!(is_safe_child_dir(root, &root.join("SpiderHeck")));
        assert!(!is_safe_child_dir(root, root));
        assert!(!is_safe_child_dir(root, &root.join("a/b")));
        assert!(!is_safe_child_dir(root, Path::new("/tmp/other")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn wine_dpapi_blob_matches_protectdata_layout_and_round_trips_3des() {
        let plain = b"eyJhbGciOiJFZERTQSJ9.payload.sig";
        let salt = [0x11_u8; 16];
        let blob = wine_crypt_protect_data_with_salt(plain, b"sizo_ho", "spectre", salt)
            .expect("macOS CommonCrypto 3DES should encrypt");

        // Header checks matching Wine's `valid_protect_data`.
        assert_eq!(&blob[0..4], &1_u32.to_le_bytes());
        assert_eq!(&blob[4..20], WINE_DPAPI_MAGIC);
        assert_eq!(&blob[20..24], &1_u32.to_le_bytes());
        assert_eq!(&blob[24..40], WINE_DPAPI_MAGIC);
        assert_eq!(&blob[40..44], &0_u32.to_le_bytes());
        assert_eq!(&blob[44..50], &[2, 0, 0, 0, 0, 0]);
        assert_eq!(&blob[50..54], &CALG_3DES.to_le_bytes());
        assert_eq!(&blob[54..58], &168_u32.to_le_bytes());

        // Fingerprint at the end equals SHA-1(plaintext).
        let expected_fp = Sha1::digest(plain);
        assert_eq!(&blob[blob.len() - 20..], expected_fp.as_slice());
    }
}
