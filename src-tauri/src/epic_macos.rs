//! Epic Windows builds Orivo installs and launches on macOS via Whisky / D3DMetal.
//!
//! Many Epic Games Store titles (such as Death Stranding) ship only a Windows
//! build. On direct macOS builds (never the Mac App Store edition), Orivo can
//! download the Windows build directly using `epic_download.rs`, store it under
//! its private Wine prefix (`drive_c/Games/<AppName>`) or a user-selected
//! folder, and launch the game straight into Whisky's Wine binary with
//! D3DMetal — without running the Epic Games Launcher inside Wine.
//!
//! One-time Epic launch exchange codes are fetched in Rust immediately before
//! launch (`source_epic::request_launch_auth`), passed only to the child
//! process argv, and never exposed to the WebView, written to disk, or logged.

use crate::epic_android::{self, EPIC_INSTALL_EVENT};
use crate::epic_download::{self, EpicDownloadError, Progress};
use crate::epic_install::{EpicInstallState, EpicInstallStatus, UninstallError};
use crate::source_epic::EpicLaunchAuth;
use crate::wine_runner;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Component, Path, PathBuf},
    process::Child,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Opaque id for Orivo's managed Whisky / D3DMetal prefix under
/// `<app_data>/wine-prefixes/`. Option (b): Orivo owns this prefix and borrows
/// only Whisky's Wine binary so it never writes into Whisky's plist files.
pub const EPIC_WHISKY_PREFIX_ID: &str = "orivo-epic-whisky";
const RECORDS_FILE: &str = "epic-macos-installs.json";
const MAIN_WINDOW_LABEL: &str = "main";
const MAX_FOLDER_CHARS: usize = 64;
const EPIC_PORTAL_ARGUMENT: &str = "-EpicPortal";

/// Closed runner status returned to the WebView for the "PC version" row of
/// the Install menu on macOS. Never carries binary paths or container details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EpicPcRunnerState {
    Ready,
    WhiskyMissing,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpicPcRunnerStatus {
    pub state: EpicPcRunnerState,
    pub ready: bool,
}

/// What Orivo remembers about one Windows Epic game it installed on macOS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacosInstallRecord {
    pub app_name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub catalog_item_id: String,
    pub title: String,
    pub build_version: String,
    /// Where the game's files live: either `<prefix>/drive_c/Games/<AppName>`
    /// or `<user_folder>/<AppName>`.
    pub install_dir: PathBuf,
    /// Orivo's private Whisky / D3DMetal Wine prefix used to run the game.
    pub wine_prefix: PathBuf,
    /// Executable relative to `install_dir`, with `/` separators.
    pub launch_exe: String,
    /// Manifest-defined launch arguments passed alongside Epic's standard flags.
    #[serde(default)]
    pub launch_command: String,
    pub install_bytes: u64,
    pub installed_at_ms: u64,
}

struct Job {
    progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Service {
    data_dir: Option<PathBuf>,
    wine_prefix_root: Option<PathBuf>,
    jobs: HashMap<String, Job>,
}

fn service() -> &'static Mutex<Service> {
    static SERVICE: OnceLock<Mutex<Service>> = OnceLock::new();
    SERVICE.get_or_init(|| Mutex::new(Service::default()))
}

/// Configure where records and Orivo's private Wine prefixes live.
pub fn configure(data_dir: PathBuf, wine_prefix_root: PathBuf) {
    if let Ok(mut service) = service().lock() {
        service.data_dir = Some(data_dir);
        service.wine_prefix_root = Some(wine_prefix_root);
    }
}

fn records_path() -> Option<PathBuf> {
    service()
        .lock()
        .ok()
        .and_then(|service| service.data_dir.as_ref().map(|dir| dir.join(RECORDS_FILE)))
}

fn wine_prefix_root() -> Option<PathBuf> {
    service()
        .lock()
        .ok()
        .and_then(|service| service.wine_prefix_root.clone())
}

pub fn records() -> Vec<MacosInstallRecord> {
    records_path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Vec<MacosInstallRecord>>(&bytes).ok())
        .unwrap_or_default()
}

fn save_records(records: &[MacosInstallRecord]) -> Result<(), String> {
    let path = records_path().ok_or("Orivo's data folder is not ready yet.")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let bytes = serde_json::to_vec_pretty(records).map_err(|error| error.to_string())?;
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    fs::rename(temporary, path).map_err(|error| error.to_string())
}

pub fn record(app_name: &str) -> Option<MacosInstallRecord> {
    records()
        .into_iter()
        .find(|record| record.app_name == app_name)
}

/// Whether Whisky's Wine runtime is detected on this Mac and available for
/// direct Epic Windows installs.
pub fn runner_status() -> EpicPcRunnerStatus {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.epic_self_download {
        return EpicPcRunnerStatus {
            state: EpicPcRunnerState::Unavailable,
            ready: false,
        };
    }
    match wine_runner::detect_whisky_wine(&AtomicBool::new(false)) {
        Ok(Some(_)) => EpicPcRunnerStatus {
            state: EpicPcRunnerState::Ready,
            ready: true,
        },
        Ok(None) | Err(_) => EpicPcRunnerStatus {
            state: EpicPcRunnerState::WhiskyMissing,
            ready: false,
        },
    }
}

/// A safe single directory component derived from Epic's `AppName` (with title
/// fallback) for `drive_c/Games/<AppName>` or `<user_dir>/<AppName>`.
pub fn app_folder_name(app_name: &str, title: &str) -> String {
    let cleaned: String = app_name
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
        })
        .take(MAX_FOLDER_CHARS)
        .collect();
    if !cleaned.is_empty() {
        return cleaned;
    }
    epic_android::folder_name(title, app_name)
}

/// Compute the install target for a game: `<prefix>/drive_c/Games/<AppName>`
/// by default, or `<custom_base>/<AppName>` when the user picked a folder.
pub fn resolve_install_directory(
    wine_prefix: &Path,
    custom_base: Option<&Path>,
    app_name: &str,
    title: &str,
) -> Result<PathBuf, String> {
    let folder = app_folder_name(app_name, title);
    match custom_base {
        Some(base) => {
            if !base.is_absolute()
                || base
                    .components()
                    .any(|component| matches!(component, Component::ParentDir))
            {
                return Err("Choose a valid absolute folder on this Mac.".into());
            }
            let metadata =
                fs::symlink_metadata(base).map_err(|_| "The chosen folder is not accessible.")?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err("The chosen install location must be a real folder.".into());
            }
            let canonical =
                fs::canonicalize(base).map_err(|_| "The chosen folder is not accessible.")?;
            Ok(canonical.join(folder))
        }
        None => Ok(wine_prefix.join("drive_c").join("Games").join(folder)),
    }
}

/// Every Epic Windows build Orivo has installed or is downloading on this Mac.
pub fn statuses() -> BTreeMap<String, EpicInstallStatus> {
    let mut statuses = BTreeMap::new();
    for record in records() {
        if !record.install_dir.is_dir() {
            continue;
        }
        let path = record.install_dir.to_string_lossy().into_owned();
        statuses.insert(
            record.app_name.clone(),
            EpicInstallStatus {
                app_name: record.app_name.clone(),
                state: EpicInstallState::Installed,
                percent: 100,
                installed_bytes: record.install_bytes,
                total_bytes: record.install_bytes,
                install_path: Some(path),
            },
        );
    }
    if let Ok(service) = service().lock() {
        for (app_name, job) in &service.jobs {
            let progress = &job.progress;
            statuses.insert(
                app_name.clone(),
                EpicInstallStatus {
                    app_name: app_name.clone(),
                    state: EpicInstallState::Installing,
                    percent: progress.percent(),
                    installed_bytes: progress.written_bytes.load(Ordering::Relaxed),
                    total_bytes: progress.install_total_bytes.load(Ordering::Relaxed),
                    install_path: None,
                },
            );
        }
    }
    statuses
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallEvent {
    app_name: String,
    title: String,
    state: &'static str,
    message: String,
}

fn publish(
    app: &tauri::AppHandle,
    app_name: &str,
    title: &str,
    state: &'static str,
    message: String,
) {
    use tauri::Emitter;
    let _ = app.emit_to(
        MAIN_WINDOW_LABEL,
        EPIC_INSTALL_EVENT,
        InstallEvent {
            app_name: app_name.to_string(),
            title: title.to_string(),
            state,
            message,
        },
    );
}

/// Start downloading the Windows build of an owned Epic game in the background
/// on macOS. Requires Whisky's Wine runtime to be present unless bypassed by
/// tests, and is disabled in the Mac App Store edition.
pub fn start_install(
    app: tauri::AppHandle,
    title: String,
    app_ref: &str,
    custom_base: Option<PathBuf>,
) -> Result<String, String> {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.epic_self_download {
        return Err("Direct Epic Windows installs are not available on this build.".into());
    }
    let whisky = wine_runner::detect_whisky_wine(&AtomicBool::new(false))
        .map_err(|error| error.to_string())?;
    if whisky.is_none() {
        return Err(wine_runner::WineRunnerError::WhiskyMissing.to_string());
    }
    let (namespace, catalog_item, app_name) =
        epic_android::parse_app_ref(app_ref).ok_or("This Epic game has no download reference.")?;
    if record(&app_name).is_some_and(|existing| existing.install_dir.is_dir()) {
        return Ok(format!("{title} is already installed"));
    }
    let prefix_root = wine_prefix_root().ok_or("Orivo's Wine prefix folder is not ready yet.")?;
    let wine_prefix =
        wine_runner::ensure_managed_profile_prefix(&prefix_root, EPIC_WHISKY_PREFIX_ID)
            .map_err(|error| error.to_string())?;
    let install_dir =
        resolve_install_directory(&wine_prefix, custom_base.as_deref(), &app_name, &title)?;

    let progress = Arc::new(Progress::default());
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut service = service().lock().map_err(|_| "Orivo is busy. Try again.")?;
        if service.jobs.contains_key(&app_name) {
            return Ok(format!("{title} is already downloading"));
        }
        service.jobs.insert(
            app_name.clone(),
            Job {
                progress: Arc::clone(&progress),
                cancel: Arc::clone(&cancel),
            },
        );
    }

    publish(
        &app,
        &app_name,
        &title,
        "installing",
        format!("Downloading {title}"),
    );
    let task_title = title.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = download(
            &namespace,
            &catalog_item,
            &app_name,
            &task_title,
            &install_dir,
            &wine_prefix,
            &progress,
            &cancel,
        )
        .await;
        if let Ok(mut service) = service().lock() {
            service.jobs.remove(&app_name);
        }
        match outcome {
            Ok(()) => publish(
                &app,
                &app_name,
                &task_title,
                "installed",
                format!("{task_title} is installed. Play starts it with Whisky · D3DMetal."),
            ),
            Err(EpicDownloadError::Cancelled) => publish(
                &app,
                &app_name,
                &task_title,
                "cancelled",
                format!(
                    "The download of {task_title} was stopped. Install again to pick it up where it left off."
                ),
            ),
            Err(error) => {
                eprintln!("Epic macOS download of {app_name} failed: {error}");
                publish(&app, &app_name, &task_title, "failed", error.to_string());
            }
        }
    });
    Ok(format!("Downloading {title} (PC version)"))
}

#[allow(clippy::too_many_arguments)]
async fn download(
    namespace: &str,
    catalog_item: &str,
    app_name: &str,
    title: &str,
    install_dir: &Path,
    wine_prefix: &Path,
    progress: &Progress,
    cancel: &AtomicBool,
) -> Result<(), EpicDownloadError> {
    let location = crate::source_epic::build_location(namespace, catalog_item, app_name)
        .await
        .map_err(|error| EpicDownloadError::Network(error.to_string()))?;
    let client = epic_download::download_client()?;
    let manifest = epic_download::fetch_manifest(&client, &location).await?;
    let fetcher = epic_download::HttpChunkFetcher::new(client, location.chunk_bases.clone());
    epic_download::install_build(&manifest, &fetcher, install_dir, progress, cancel).await?;

    let launch_exe = if manifest.launch_exe.trim().is_empty() {
        epic_android::largest_executable(install_dir).ok_or_else(|| {
            EpicDownloadError::Unsupported(format!(
                "{title} downloaded, but Epic names no program to start and Orivo found none."
            ))
        })?
    } else {
        manifest.launch_exe.replace('\\', "/")
    };

    let record = MacosInstallRecord {
        app_name: app_name.to_string(),
        namespace: namespace.to_string(),
        catalog_item_id: catalog_item.to_string(),
        title: title.to_string(),
        build_version: manifest.build_version.clone(),
        install_dir: install_dir.to_path_buf(),
        wine_prefix: wine_prefix.to_path_buf(),
        launch_exe,
        launch_command: manifest.launch_command.clone(),
        install_bytes: manifest.install_size(),
        installed_at_ms: crate::sources::unix_millis(),
    };
    let mut records = records();
    records.retain(|existing| existing.app_name != app_name);
    records.push(record);
    save_records(&records).map_err(EpicDownloadError::Io)
}

pub fn cancel(app_name: &str) -> bool {
    service()
        .lock()
        .ok()
        .and_then(|service| {
            service
                .jobs
                .get(app_name)
                .map(|job| job.cancel.store(true, Ordering::Relaxed))
        })
        .is_some()
}

/// Remove a Windows Epic game Orivo installed on macOS. Every deletion still
/// passes through `epic_install::is_removable` before a single byte is touched.
pub fn uninstall(app_name: &str) -> Result<(), UninstallError> {
    cancel(app_name);
    let mut records = records();
    let Some(position) = records
        .iter()
        .position(|record| record.app_name == app_name)
    else {
        return Err(UninstallError::NotInstalled);
    };
    let record = records[position].clone();
    if !crate::epic_install::is_removable(&record.install_dir) {
        return Err(UninstallError::UnsafeLocation);
    }
    fs::remove_dir_all(&record.install_dir)
        .map_err(|error| UninstallError::Failed(error.to_string()))?;
    records.remove(position);
    save_records(&records).map_err(UninstallError::Failed)
}

/// Resolve `launch_exe` inside `install_dir` without allowing path traversal
/// or a symlink escaping the game folder.
pub fn resolve_launch_executable(install_dir: &Path, launch_exe: &str) -> Result<PathBuf, String> {
    let normalised = launch_exe.replace('\\', "/");
    let relative = Path::new(&normalised);
    if normalised.trim().is_empty()
        || relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err("This game's manifest names an invalid launch executable.".into());
    }
    let canonical_root =
        fs::canonicalize(install_dir).map_err(|_| "The installed game folder is missing.")?;
    let candidate = canonical_root.join(relative);
    let link_metadata = fs::symlink_metadata(&candidate).map_err(|_| {
        format!(
            "{} is missing from this Mac. Uninstall the game and install it again.",
            launch_exe
        )
    })?;
    if link_metadata.file_type().is_symlink() || !link_metadata.is_file() {
        return Err("This game's launch executable is not a regular file.".into());
    }
    let canonical = fs::canonicalize(&candidate)
        .map_err(|_| "This game's launch executable could not be resolved.")?;
    if !canonical.starts_with(&canonical_root) {
        return Err("This game's launch executable points outside its install folder.".into());
    }
    Ok(canonical)
}

/// Tokenise a manifest's `launch_command` without invoking a shell.
fn split_launch_command(command: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';
    for character in command.chars() {
        if character.is_control() {
            continue;
        }
        if in_quotes {
            if character == quote_char {
                in_quotes = false;
            } else {
                current.push(character);
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                in_quotes = true;
                quote_char = character;
            }
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn has_flag(args: &[String], prefix: &str) -> bool {
    args.iter().any(|arg| {
        arg.get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    })
}

/// Build the argv passed to the Windows game executable. Combines the
/// manifest's `launch_command` with the Epic launcher flags and, when
/// available, the one-time OAuth exchange code fetched in Rust.
pub fn build_launch_arguments(
    record: &MacosInstallRecord,
    auth: Option<&EpicLaunchAuth>,
) -> Vec<String> {
    let mut args = split_launch_command(&record.launch_command);
    if let Some(auth) = auth {
        if !has_flag(&args, "-AUTH_LOGIN=") {
            args.push("-AUTH_LOGIN=unused".into());
        }
        if !has_flag(&args, "-AUTH_PASSWORD=") {
            args.push(format!("-AUTH_PASSWORD={}", auth.exchange_code()));
        }
        if !has_flag(&args, "-AUTH_TYPE=") {
            args.push("-AUTH_TYPE=exchangecode".into());
        }
    }
    if !has_flag(&args, "-epicapp=") {
        args.push(format!("-epicapp={}", record.app_name));
    }
    if !has_flag(&args, "-epicenv=") {
        args.push("-epicenv=Prod".into());
    }
    if !args
        .iter()
        .any(|arg| arg.eq_ignore_ascii_case(EPIC_PORTAL_ARGUMENT))
    {
        args.push(EPIC_PORTAL_ARGUMENT.into());
    }
    if let Some(auth) = auth {
        if !auth.display_name.trim().is_empty() && !has_flag(&args, "-epicusername=") {
            args.push(format!("-epicusername={}", auth.display_name.trim()));
        }
        if !auth.account_id.trim().is_empty() && !has_flag(&args, "-epicuserid=") {
            args.push(format!("-epicuserid={}", auth.account_id.trim()));
        }
    }
    if !has_flag(&args, "-epiclocale=") {
        args.push("-epiclocale=en".into());
    }
    args
}

/// Launch an Orivo-installed Windows Epic game directly through Whisky's Wine
/// runtime with D3DMetal (never running the Epic Games Launcher inside Wine).
pub fn launch(
    app_name: &str,
    auth: Option<&EpicLaunchAuth>,
    metal_hud: bool,
) -> Result<(String, Child), String> {
    if !cfg!(target_os = "macos") || !crate::platform::CURRENT.epic_self_download {
        return Err("Direct Epic Windows launches are not available on this build.".into());
    }
    let record = record(app_name).ok_or("This game is not installed on this Mac yet.")?;
    let wine_binary = wine_runner::detect_whisky_wine(&AtomicBool::new(false))
        .map_err(|error| error.to_string())?
        .ok_or_else(|| wine_runner::WineRunnerError::WhiskyMissing.to_string())?;
    let prefix_root = wine_prefix_root().ok_or("Orivo's Wine prefix folder is not ready yet.")?;
    let executable = resolve_launch_executable(&record.install_dir, &record.launch_exe)?;
    let working_directory = executable
        .parent()
        .unwrap_or(&record.install_dir)
        .to_path_buf();
    let args = build_launch_arguments(&record, auth);
    let prepared = wine_runner::prepare_whisky_direct_launch(
        &wine_binary,
        &prefix_root,
        EPIC_WHISKY_PREFIX_ID,
        &executable,
        &working_directory,
        args,
        metal_hud,
    )
    .map_err(|error| error.to_string())?;
    let child = prepared.spawn().map_err(|error| error.to_string())?;
    Ok((record.title, child))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "orivo-epic-macos-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn resolves_default_drive_c_games_path_and_custom_user_folder() {
        let root = temp_dir("paths");
        let prefix = root.join("wine-prefixes/orivo-epic-whisky");
        fs::create_dir_all(&prefix).unwrap();

        let default_dir =
            resolve_install_directory(&prefix, None, "DeathStranding", "Death Stranding").unwrap();
        assert_eq!(default_dir, prefix.join("drive_c/Games/DeathStranding"));

        let custom = root.join("ExternalGames");
        fs::create_dir_all(&custom).unwrap();
        let custom_dir = resolve_install_directory(
            &prefix,
            Some(&custom),
            "DeathStranding",
            "Death Stranding",
        )
        .unwrap();
        assert_eq!(custom_dir, custom.join("DeathStranding"));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn builds_manifest_and_epic_auth_arguments_without_duplicates() {
        let record = MacosInstallRecord {
            app_name: "b156c3365a5b4cb9a01a5e1108b4e3f4".into(),
            namespace: "ns".into(),
            catalog_item_id: "item".into(),
            title: "Death Stranding".into(),
            build_version: "1.0".into(),
            install_dir: PathBuf::from("/tmp/ds"),
            wine_prefix: PathBuf::from("/tmp/prefix"),
            launch_exe: "ds.exe".into(),
            launch_command: "-windowed \"-save=My Save\"".into(),
            install_bytes: 100,
            installed_at_ms: 1,
        };
        let auth = EpicLaunchAuth::for_test("exchange12345", "acct-42", "SamPorter");
        let args = build_launch_arguments(&record, Some(&auth));
        assert_eq!(args[0], "-windowed");
        assert_eq!(args[1], "-save=My Save");
        assert!(args.contains(&"-AUTH_LOGIN=unused".to_string()));
        assert!(args.contains(&"-AUTH_PASSWORD=exchange12345".to_string()));
        assert!(args.contains(&"-AUTH_TYPE=exchangecode".to_string()));
        assert!(args.contains(&"-epicapp=b156c3365a5b4cb9a01a5e1108b4e3f4".to_string()));
        assert!(args.contains(&"-epicenv=Prod".to_string()));
        assert!(args.contains(&"-EpicPortal".to_string()));
        assert!(args.contains(&"-epicusername=SamPorter".to_string()));
        assert!(args.contains(&"-epicuserid=acct-42".to_string()));
        assert!(args.contains(&"-epiclocale=en".to_string()));

        // Offline fallback omits -AUTH_* while keeping -epicapp, -epicenv and -EpicPortal.
        let offline = build_launch_arguments(&record, None);
        assert!(!offline.iter().any(|arg| arg.starts_with("-AUTH_")));
        assert!(offline.contains(&"-EpicPortal".to_string()));
        assert!(offline.contains(&"-epicapp=b156c3365a5b4cb9a01a5e1108b4e3f4".to_string()));
    }

    #[test]
    fn refuses_launch_exe_escaping_install_directory() {
        let root = temp_dir("exe-escape");
        let install_dir = root.join("drive_c/Games/DeathStranding");
        fs::create_dir_all(&install_dir).unwrap();
        let real_exe = install_dir.join("ds.exe");
        fs::write(&real_exe, b"MZ").unwrap();

        assert_eq!(
            resolve_launch_executable(&install_dir, "ds.exe").unwrap(),
            fs::canonicalize(&real_exe).unwrap()
        );
        assert!(resolve_launch_executable(&install_dir, "../outside.exe").is_err());
        assert!(resolve_launch_executable(&install_dir, "/bin/sh").is_err());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn statuses_and_uninstall_enforce_is_removable_guard() {
        let root = temp_dir("records");
        let data = root.join("data");
        let prefixes = root.join("prefixes");
        let game_dir = prefixes.join("orivo-epic-whisky/drive_c/Games/DeathStranding");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("ds.exe"), b"MZ").unwrap();
        configure(data, prefixes.clone());

        let valid = MacosInstallRecord {
            app_name: "DeathStranding".into(),
            namespace: "ns".into(),
            catalog_item_id: "item".into(),
            title: "Death Stranding".into(),
            build_version: "1.0".into(),
            install_dir: game_dir.clone(),
            wine_prefix: prefixes.join("orivo-epic-whisky"),
            launch_exe: "ds.exe".into(),
            launch_command: String::new(),
            install_bytes: 512,
            installed_at_ms: 1,
        };
        let mut unsafe_record = valid.clone();
        unsafe_record.app_name = "Unsafe".into();
        unsafe_record.install_dir = PathBuf::from("/Users/Shared");

        save_records(&[valid, unsafe_record]).unwrap();

        let map = statuses();
        assert_eq!(map["DeathStranding"].state, EpicInstallState::Installed);
        assert_eq!(map["DeathStranding"].total_bytes, 512);

        #[cfg(all(target_os = "macos", not(feature = "app-store")))]
        {
            let combined = crate::epic_install::statuses();
            assert_eq!(combined["DeathStranding"].state, EpicInstallState::Installed);
            assert_eq!(
                crate::epic_install::uninstall("Unsafe"),
                Err(UninstallError::UnsafeLocation)
            );
        }

        // `is_removable` refuses `/Users/Shared` without deleting anything.
        assert_eq!(uninstall("Unsafe"), Err(UninstallError::UnsafeLocation));
        assert!(record("Unsafe").is_some());

        // Real deep game folder passes `is_removable` and is removed cleanly.
        #[cfg(all(target_os = "macos", not(feature = "app-store")))]
        crate::epic_install::uninstall("DeathStranding").unwrap();
        #[cfg(not(all(target_os = "macos", not(feature = "app-store"))))]
        uninstall("DeathStranding").unwrap();
        assert!(!game_dir.exists());
        assert!(record("DeathStranding").is_none());

        fs::remove_dir_all(root).unwrap();
    }
}
