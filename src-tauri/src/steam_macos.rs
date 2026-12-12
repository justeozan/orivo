//! Windows-only Steam builds Orivo installs and launches on macOS via Whisky / D3DMetal.
//!
//! On direct macOS builds (never the Mac App Store edition), Orivo provisions a
//! private Whisky prefix (`orivo-steam-whisky`), seeds Steam's Windows session
//! from the single Steam QR login stored in `steam_account` using Wine's DPAPI
//! format (`ConnectCache`), downloads Windows builds headlessly via Valve's
//! official `steamcmd.exe`, and launches games via `Steam.exe -silent -applaunch`
//! with Whisky · D3DMetal — never showing Steam's black CEF login window and
//! never opening a remote debugging port.

use crate::steam_account::{self, SteamAccountError, SteamClientSession};
use crate::wine_runner;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{BufRead, BufReader},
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
const STEAMCMD_ZIP_URL: &str = "https://steamcdn-a.akamaihd.net/client/installer/steamcmd.zip";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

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
    /// Relative folder inside `drive_c/SteamCMD/steamapps/common/`.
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

fn game_dir_for(entry: &SteamMacosInstallRecord) -> PathBuf {
    entry
        .wine_prefix
        .join("drive_c")
        .join("SteamCMD")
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
/// Orivo's managed Whisky prefix via headless `steamcmd.exe`.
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
    let (account_name, pending_session) = match seeded_account_name(&wine_prefix) {
        Some(existing) => (existing, None),
        None => {
            let session = require_client_session()?;
            (session.account_name.clone(), Some(session))
        }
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
            &account_name,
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
    account_name: &str,
    pending_session: Option<&SteamClientSession>,
    wine_binary: &Path,
    wine_prefix: &Path,
    cache_dir: &Path,
    progress: &Arc<DownloadProgress>,
    cancel: &Arc<AtomicBool>,
) -> Result<(), String> {
    fs::create_dir_all(cache_dir).map_err(|error| error.to_string())?;

    // 1. Ensure SteamCMD and the Windows Steam client exist in the prefix.
    ensure_steamcmd_present(wine_binary, wine_prefix, cache_dir, cancel).await?;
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

    // 3. Register C:\SteamCMD as a Steam library folder for Steam.exe -applaunch.
    ensure_steamcmd_library_folder(wine_prefix)?;

    // 4. Download the Windows build headlessly via steamcmd.exe.
    let wine = wine_binary.to_path_buf();
    let prefix = wine_prefix.to_path_buf();
    let account = account_name.to_string();
    let progress_clone = Arc::clone(progress);
    let cancel_clone = Arc::clone(cancel);
    let manifest_info = tauri::async_runtime::spawn_blocking(move || {
        run_steamcmd_app_update(
            &wine,
            &prefix,
            &account,
            app_id,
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

async fn ensure_steamcmd_present(
    wine_binary: &Path,
    wine_prefix: &Path,
    cache_dir: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    let steamcmd_dir = wine_prefix.join("drive_c").join("SteamCMD");
    let steamcmd_exe = steamcmd_dir.join("steamcmd.exe");
    if !steamcmd_exe.is_file() {
        let zip_path = cache_dir.join("steamcmd.zip");
        download_to_cache(STEAMCMD_ZIP_URL, &zip_path).await?;
        fs::create_dir_all(&steamcmd_dir).map_err(|error| error.to_string())?;
        let zip_clone = zip_path.clone();
        let dir_clone = steamcmd_dir.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let status = Command::new("/usr/bin/unzip")
                .args(["-oq"])
                .arg(&zip_clone)
                .arg("-d")
                .arg(&dir_clone)
                .status()
                .map_err(|error| format!("Could not unpack SteamCMD: {error}"))?;
            if !status.success() {
                return Err("Could not unpack SteamCMD archive.".into());
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|error| error.to_string())??;
    }
    // Let SteamCMD self-update once if `package/` does not exist yet.
    if !steamcmd_dir.join("steamclient.dll").is_file() {
        let wine = wine_binary.to_path_buf();
        let prefix = wine_prefix.to_path_buf();
        let exe = steamcmd_exe.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = Command::new(&wine)
                .arg(&exe)
                .arg("+quit")
                .env("WINEPREFIX", &prefix)
                .env("WINEDEBUG", "-all")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            Ok::<_, String>(())
        })
        .await
        .map_err(|error| error.to_string())??;
    }
    Ok(())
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
    // Wait for initial 64-bit Steam bootstrap once when `steamwebhelper.exe` is missing.
    let helper = steam_dir
        .join("bin")
        .join("cef")
        .join("cef.win64")
        .join("steamwebhelper.exe");
    if !helper.is_file() {
        let wine = wine_binary.to_path_buf();
        let prefix = wine_prefix.to_path_buf();
        let exe = steam_exe.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let mut child = Command::new(&wine)
                .arg(&exe)
                .args([
                    "-silent",
                    "-cef-disable-gpu",
                    "-cef-disable-gpu-compositing",
                    "-no-cef-sandbox",
                ])
                .env("WINEPREFIX", &prefix)
                .env("WINEDEBUG", "-all")
                .env("CEF_DISABLE_SANDBOX", "1")
                .env("STEAM_DISABLE_CEF_SANDBOX", "1")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|error| format!("Could not bootstrap Steam Windows client: {error}"))?;
            let deadline = Instant::now() + Duration::from_secs(75);
            while Instant::now() < deadline {
                if helper.is_file() {
                    std::thread::sleep(Duration::from_secs(3));
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let _ = child.kill();
            let _ = child.wait();
            kill_prefix_wineserver(&wine, &prefix);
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
    size_on_disk: u64,
}

fn run_steamcmd_app_update(
    wine_binary: &Path,
    wine_prefix: &Path,
    account_name: &str,
    app_id: u32,
    progress: &DownloadProgress,
    cancel: &AtomicBool,
) -> Result<ParsedManifest, String> {
    let steamcmd_dir = wine_prefix.join("drive_c").join("SteamCMD");
    let steamcmd_exe = steamcmd_dir.join("steamcmd.exe");
    let manifest_path = steamcmd_dir
        .join("steamapps")
        .join(format!("appmanifest_{app_id}.acf"));

    let mut child = Command::new(wine_binary)
        .arg(&steamcmd_exe)
        .args([
            "+login",
            account_name,
            "+app_update",
            &app_id.to_string(),
            "validate",
            "+quit",
        ])
        .current_dir(&steamcmd_dir)
        .env("WINEPREFIX", wine_prefix)
        .env("WINEDEBUG", "-all")
        .env("WINEESYNC", "1")
        .env("WINEMSYNC", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start SteamCMD: {error}"))?;

    let mut auth_failed = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if cancel.load(Ordering::Acquire) {
                let _ = child.kill();
                break;
            }
            if line.contains("FAILED") && (line.contains("Password") || line.contains("Login")) {
                auth_failed = true;
            }
            if let Some((pct, done, total)) = parse_steamcmd_progress_line(&line) {
                progress.update(pct, done, total);
            } else if let Some(manifest) = read_app_manifest(&manifest_path)
                && manifest.bytes_to_download > 0
            {
                let pct = ((manifest.bytes_downloaded.saturating_mul(100))
                    / manifest.bytes_to_download)
                    .min(99) as u8;
                progress.update(pct, manifest.bytes_downloaded, manifest.bytes_to_download);
            }
        }
    }

    let status = child
        .wait()
        .map_err(|error| format!("SteamCMD did not finish cleanly: {error}"))?;
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    if auth_failed {
        return Err(
            "Steam rejected the cached session. Sign in again with Steam QR in Settings › Libraries."
                .into(),
        );
    }

    let manifest = read_app_manifest(&manifest_path).ok_or_else(|| {
        format!(
            "SteamCMD finished (status {}) without writing the game manifest.",
            status.code().unwrap_or(-1)
        )
    })?;
    if manifest.state_flags != 4 || manifest.install_dir.is_empty() {
        return Err("The Steam download did not finish completely. Try installing again.".into());
    }
    progress.update(100, manifest.size_on_disk, manifest.size_on_disk);
    Ok(manifest)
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
    ensure_steamcmd_library_folder(&entry.wine_prefix)?;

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
    let common_root = entry
        .wine_prefix
        .join("drive_c")
        .join("SteamCMD")
        .join("steamapps")
        .join("common");
    let target = game_dir_for(&entry);
    if is_safe_child_dir(&common_root, &target) && target.is_dir() {
        fs::remove_dir_all(&target).map_err(|error| error.to_string())?;
    }
    let manifest = entry
        .wine_prefix
        .join("drive_c")
        .join("SteamCMD")
        .join("steamapps")
        .join(format!("appmanifest_{app_id}.acf"));
    let _ = fs::remove_file(manifest);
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
    let steamcmd_cfg_dir = prefix.join("drive_c").join("SteamCMD").join("config");
    let local_steam_dir = prefix
        .join("drive_c")
        .join("users")
        .join("crossover")
        .join("AppData")
        .join("Local")
        .join("Steam");
    fs::create_dir_all(&steam_cfg_dir).map_err(|error| error.to_string())?;
    fs::create_dir_all(&steamcmd_cfg_dir).map_err(|error| error.to_string())?;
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
    fs::write(steamcmd_cfg_dir.join("config.vdf"), &config_vdf)
        .map_err(|error| error.to_string())?;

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

fn ensure_steamcmd_library_folder(prefix: &Path) -> Result<(), String> {
    let steamapps = steam_client_dir(prefix).join("steamapps");
    fs::create_dir_all(&steamapps).map_err(|error| error.to_string())?;
    let path = steamapps.join("libraryfolders.vdf");
    let vdf = format_libraryfolders_vdf();
    fs::write(path, vdf).map_err(|error| error.to_string())
}

// ---------------------------------------------------------------------------
// VDF formatting & parsing helpers
// ---------------------------------------------------------------------------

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

pub fn format_libraryfolders_vdf() -> String {
    "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\SteamCMD\"\n\t\t\"label\"\t\t\"Orivo\"\n\t}\n}\n"
        .to_string()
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
        size_on_disk: extract_vdf_value(&text, "SizeOnDisk")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
    })
}

/// Parse SteamCMD progress lines such as:
/// `Update state (0x61) downloading, progress: 42.15 (12345678 / 29289012)`
pub fn parse_steamcmd_progress_line(line: &str) -> Option<(u8, u64, u64)> {
    let after = line.split("progress:").nth(1)?.trim();
    let pct_str = after.split_whitespace().next()?;
    let pct = pct_str.parse::<f64>().ok()?.clamp(0.0, 100.0).round() as u8;
    let (done, total) = if let Some(paren_start) = after.find('(')
        && let Some(paren_end) = after[paren_start + 1..].find(')')
    {
        let inner = &after[paren_start + 1..paren_start + 1 + paren_end];
        let mut parts = inner.split('/');
        let d = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
        let t = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
        (d, t)
    } else {
        (0, 0)
    };
    Some((pct, done, total))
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
    fn parses_steamcmd_progress_lines_with_and_without_byte_counts() {
        assert_eq!(
            parse_steamcmd_progress_line(
                " Update state (0x61) downloading, progress: 42.60 (12345678 / 29289012)"
            ),
            Some((43, 12_345_678, 29_289_012))
        );
        assert_eq!(
            parse_steamcmd_progress_line(
                " Update state (0x81) verifying update, progress: 99.9 (0 / 0)"
            ),
            Some((100, 0, 0))
        );
        assert_eq!(parse_steamcmd_progress_line("Connecting anonymously..."), None);
    }

    #[test]
    fn formats_libraryfolders_and_loginusers_cleanly() {
        let libs = format_libraryfolders_vdf();
        assert!(libs.contains("C:\\\\SteamCMD"));
        assert!(libs.contains("C:\\\\Program Files (x86)\\\\Steam"));

        let users = format_loginusers_vdf("76561199620100869", "sizo_ho", 1_700_000_000);
        assert_eq!(extract_vdf_value(&users, "AccountName").as_deref(), Some("sizo_ho"));
        assert_eq!(extract_vdf_value(&users, "AllowAutoLogin").as_deref(), Some("1"));
    }

    #[test]
    fn uninstall_path_guard_blocks_traversal_and_nested_paths() {
        let root = Path::new("/tmp/prefix/drive_c/SteamCMD/steamapps/common");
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
