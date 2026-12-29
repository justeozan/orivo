//! The window side of `emulators.rs`: what Settings › Plugins (Switch, Dolphin,
//! Custom emulator) and a game's page call, and the installs.
//!
//! Paths stay here. Programs and game files are chosen in native pickers and
//! kept in `emulators.json` beside the catalog; the page is told names and
//! states. An install downloads one release file from the emulator's own
//! publisher (GitHub releases for Lichii and Fritchii, dolphin-emu.org's update
//! feed for Dolphin) into Orivo's local data folder, and unpacks it with the
//! system's own tools (`tar.exe` on Windows reads both zip and 7z). Nothing is
//! run from the download: the program is only started when a game is played.
//!
//! The App Store edition never downloads a program, and a phone has no use for
//! a desktop emulator, so both report `supported: false` and the panels are not
//! offered there.

use crate::{
    AppState,
    catalog::Game,
    emulators::{
        self, CustomEmulator, EmulatorChoice, GameChoice, Managed, Resolution, Settings,
        SwitchEmulator,
    },
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};

const INSTALL_EVENT: &str = "emulator-install";
const INSTALL_FOLDER: &str = "emulators";
const USER_AGENT: &str = "Orivo emulators";

/// One install at a time: two would share the network and the folder.
static INSTALLING: Mutex<Option<Managed>> = Mutex::new(None);
/// Every read-modify-write of `emulators.json` holds this, so a pick and an
/// install finishing at the same moment cannot undo each other.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

pub const SUPPORTED: bool = cfg!(all(desktop, not(feature = "app-store")));

fn require_supported() -> Result<(), String> {
    if SUPPORTED {
        Ok(())
    } else {
        Err("Emulators are not available in this edition of Orivo.".into())
    }
}

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|error| error.to_string())?
        .join(emulators::SETTINGS_FILE))
}

pub fn load_settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .map(|path| Settings::load(&path))
        .unwrap_or_default()
}

fn update_settings<T>(
    app: &AppHandle,
    change: impl FnOnce(&mut Settings) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = SETTINGS_LOCK.lock().map_err(|_| "Settings are busy.".to_string())?;
    let path = settings_path(app)?;
    let mut settings = Settings::load(&path);
    let value = change(&mut settings)?;
    settings
        .save(&path)
        .map_err(|error| format!("The emulator settings could not be saved: {error}"))?;
    Ok(value)
}

fn install_root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?
        .join(INSTALL_FOLDER))
}

/// What Play does with a card. Read once per launch.
pub fn resolve_for_launch(app: &AppHandle, game: &Game) -> Resolution {
    if !SUPPORTED {
        return Resolution::NotEmulated;
    }
    emulators::resolve(&load_settings(app), game)
}

// ---------------------------------------------------------------------------
// Settings › Plugins
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedView {
    id: &'static str,
    label: &'static str,
    /// Its program is on disk.
    ready: bool,
    /// The release Orivo installed, or null for one the player pointed at.
    version: Option<String>,
    /// The folder it is in, by name.
    folder: Option<String>,
    /// Orivo can download it for this machine.
    installable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomView {
    id: String,
    name: String,
    arguments: String,
    /// The program's file name.
    program: String,
    ready: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmulatorsView {
    supported: bool,
    switch_emulator: SwitchEmulator,
    managed: Vec<ManagedView>,
    custom: Vec<CustomView>,
    /// The emulator being installed, while one is.
    installing: Option<Managed>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn installable(managed: Managed) -> bool {
    match managed {
        Managed::Lichii => cfg!(any(windows, all(target_os = "macos", target_arch = "aarch64"), target_os = "linux")),
        Managed::Fritchii => cfg!(any(windows, all(target_os = "linux", target_arch = "x86_64"))),
        Managed::Dolphin => cfg!(any(windows, target_os = "macos", target_os = "linux")),
    }
}

fn view(settings: &Settings) -> EmulatorsView {
    EmulatorsView {
        supported: SUPPORTED,
        switch_emulator: settings.switch_emulator,
        managed: Managed::ALL
            .into_iter()
            .map(|managed| {
                let program = settings.program(managed);
                ManagedView {
                    id: managed.id(),
                    label: managed.label(),
                    ready: program.is_some(),
                    version: program.and(settings.versions.get(&managed).cloned()),
                    folder: program
                        .and_then(Path::parent)
                        .map(file_name)
                        .filter(|name| !name.is_empty()),
                    installable: SUPPORTED && installable(managed),
                }
            })
            .collect(),
        custom: settings
            .custom
            .iter()
            .map(|custom| CustomView {
                id: custom.id.clone(),
                name: custom.name.clone(),
                arguments: custom.arguments.clone(),
                program: file_name(&custom.program),
                ready: custom.program.exists(),
            })
            .collect(),
        installing: INSTALLING.lock().ok().and_then(|installing| *installing),
    }
}

#[tauri::command]
pub fn emulators_status(app: AppHandle) -> EmulatorsView {
    view(&load_settings(&app))
}

#[tauri::command]
pub fn emulators_set_switch(app: AppHandle, emulator: SwitchEmulator) -> Result<EmulatorsView, String> {
    require_supported()?;
    update_settings(&app, |settings| {
        settings.switch_emulator = emulator;
        Ok(view(settings))
    })
}

fn parse_managed(id: &str) -> Result<Managed, String> {
    Managed::from_id(id).ok_or_else(|| "Unknown emulator.".to_string())
}

/// Point Orivo at an emulator already on this computer.
#[tauri::command]
pub async fn emulators_locate(app: AppHandle, id: String) -> Result<Option<EmulatorsView>, String> {
    require_supported()?;
    let managed = parse_managed(&id)?;
    let Some(program) = pick_program(format!("Find {}", managed.label())).await else {
        return Ok(None);
    };
    update_settings(&app, |settings| {
        settings.programs.insert(managed, program);
        settings.versions.remove(&managed);
        Ok(Some(view(settings)))
    })
}

/// Forget an emulator. The copy Orivo installed goes with it; one the player
/// pointed at is left where it is.
#[tauri::command]
pub fn emulators_forget(app: AppHandle, id: String) -> Result<EmulatorsView, String> {
    require_supported()?;
    let managed = parse_managed(&id)?;
    let root = install_root(&app)?;
    update_settings(&app, |settings| {
        if let Some(program) = settings.programs.remove(&managed)
            && program.starts_with(root.join(managed.id()))
        {
            let _ = std::fs::remove_dir_all(root.join(managed.id()));
        }
        settings.versions.remove(&managed);
        Ok(view(settings))
    })
}

/// Native pickers exist on desktop only (`rfd` has no phone backend). A phone
/// never reaches them: `SUPPORTED` is false there, so each command has already
/// returned its refusal.
#[cfg(desktop)]
async fn pick_program(title: String) -> Option<PathBuf> {
    tauri::async_runtime::spawn_blocking(move || {
        let dialog = rfd::FileDialog::new().set_title(title);
        #[cfg(windows)]
        let dialog = dialog.add_filter("Program", &["exe", "bat", "cmd"]);
        dialog.pick_file()
    })
    .await
    .ok()
    .flatten()
    .filter(|path| path.exists())
}

#[cfg(mobile)]
async fn pick_program(_title: String) -> Option<PathBuf> {
    None
}

#[cfg(desktop)]
async fn pick_game_file(start: Option<PathBuf>) -> Option<PathBuf> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = rfd::FileDialog::new().set_title("Choose the game file");
        if let Some(start) = start {
            dialog = dialog.set_directory(start);
        }
        dialog.pick_file()
    })
    .await
    .ok()
    .flatten()
}

#[cfg(mobile)]
async fn pick_game_file(_start: Option<PathBuf>) -> Option<PathBuf> {
    None
}

/// Ask before something the player should know about. The words come from the
/// page, already in the player's language.
#[cfg(desktop)]
async fn confirm(title: String, body: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title(title)
            .set_description(body)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes
    })
    .await
    .unwrap_or(false)
}

#[cfg(mobile)]
async fn confirm(_title: String, _body: String) -> bool {
    false
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum InstallMessage {
    Started { id: Managed },
    Progress { id: Managed, received: u64, total: Option<u64> },
    Unpacking { id: Managed },
    Finished { id: Managed, ok: bool, message: Option<String>, version: Option<String> },
}

/// Download and unpack an emulator. Resolves once the install has started
/// (false when the player said no); its progress arrives as `emulator-install`.
#[tauri::command]
pub async fn emulators_install(
    app: AppHandle,
    id: String,
    confirm_title: Option<String>,
    confirm_body: Option<String>,
) -> Result<bool, String> {
    require_supported()?;
    let managed = parse_managed(&id)?;
    if !installable(managed) {
        return Err(format!("{} has no release for this computer.", managed.label()));
    }
    if let (Some(title), Some(body)) = (confirm_title, confirm_body)
        && !confirm(title, body).await
    {
        return Ok(false);
    }
    {
        let mut installing = INSTALLING.lock().map_err(|_| "Busy.".to_string())?;
        if installing.is_some() {
            return Err("Another emulator is being installed.".into());
        }
        *installing = Some(managed);
    }
    let _ = app.emit(INSTALL_EVENT, InstallMessage::Started { id: managed });
    tauri::async_runtime::spawn(async move {
        let result = install(&app, managed).await;
        if let Ok(mut installing) = INSTALLING.lock() {
            *installing = None;
        }
        let message = match result {
            Ok(version) => InstallMessage::Finished { id: managed, ok: true, message: None, version: Some(version) },
            Err(error) => InstallMessage::Finished { id: managed, ok: false, message: Some(error), version: None },
        };
        let _ = app.emit(INSTALL_EVENT, message);
    });
    Ok(true)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|error| error.to_string())
}

fn this_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn this_arch() -> &'static str {
    if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct DolphinFeed {
    shortrev: String,
    artifacts: Vec<DolphinArtifact>,
}

#[derive(Deserialize)]
struct DolphinArtifact {
    system: String,
    url: String,
}

/// The release file for this machine: its URL, its file name and version.
async fn release_file(client: &reqwest::Client, managed: Managed) -> Result<(String, String, String), String> {
    let unavailable = || format!("{} has no release for this computer.", managed.label());
    match managed {
        Managed::Lichii | Managed::Fritchii => {
            let repository = if managed == Managed::Lichii { "zortos293/Lichii" } else { "Frizti/Fritchii" };
            let release: GithubRelease = client
                .get(format!("https://api.github.com/repos/{repository}/releases/latest"))
                .header("Accept", "application/vnd.github+json")
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("GitHub could not be reached: {error}"))?
                .json()
                .await
                .map_err(|error| format!("GitHub's answer could not be read: {error}"))?;
            let names: Vec<&str> = release.assets.iter().map(|asset| asset.name.as_str()).collect();
            let name = emulators::github_asset(managed, &names, this_os(), this_arch()).ok_or_else(unavailable)?;
            let asset = release.assets.iter().find(|asset| asset.name == name).ok_or_else(unavailable)?;
            Ok((asset.browser_download_url.clone(), asset.name.clone(), release.tag_name))
        }
        Managed::Dolphin => {
            let feed: DolphinFeed = client
                .get("https://dolphin-emu.org/update/latest/beta")
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| format!("dolphin-emu.org could not be reached: {error}"))?
                .json()
                .await
                .map_err(|error| format!("dolphin-emu.org's answer could not be read: {error}"))?;
            let systems: Vec<(&str, &str)> = feed
                .artifacts
                .iter()
                .map(|artifact| (artifact.system.as_str(), artifact.url.as_str()))
                .collect();
            let url = emulators::dolphin_artifact(&systems, this_os(), this_arch()).ok_or_else(unavailable)?;
            // Only Dolphin's own download host is followed from its feed.
            if !url.starts_with("https://dl.dolphin-emu.org/") {
                return Err(unavailable());
            }
            let name = url.rsplit('/').next().unwrap_or("dolphin").to_string();
            Ok((url.to_string(), name, feed.shortrev))
        }
    }
}

async fn install(app: &AppHandle, managed: Managed) -> Result<String, String> {
    let client = client()?;
    let (url, name, version) = release_file(&client, managed).await?;
    let root = install_root(app)?;
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    // The file name is GitHub's or Dolphin's: only its extension is kept.
    let extension = Path::new(&name)
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !["zip", "7z", "dmg", "appimage"].contains(&extension.as_str()) {
        return Err(format!("{} came as a file Orivo cannot unpack ({name}).", managed.label()));
    }
    let download = root.join(format!(".{}.{extension}", managed.id()));
    let staging = root.join(format!(".{}-new", managed.id()));
    let result = async {
        download_to(app, &client, &url, &download, managed).await?;
        let _ = app.emit(INSTALL_EVENT, InstallMessage::Unpacking { id: managed });
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging).map_err(|error| error.to_string())?;
        let (archive, folder) = (download.clone(), staging.clone());
        tauri::async_runtime::spawn_blocking(move || unpack(&archive, &folder, managed))
            .await
            .map_err(|error| error.to_string())??;
        if emulators::find_program(&staging, managed).is_none() {
            return Err(format!("{} was downloaded, but its program was not in it.", managed.label()));
        }
        let target = root.join(managed.id());
        if target.exists() {
            std::fs::remove_dir_all(&target)
                .map_err(|error| format!("The previous {} could not be replaced (is it running?): {error}", managed.label()))?;
        }
        std::fs::rename(&staging, &target).map_err(|error| error.to_string())?;
        let program = emulators::find_program(&target, managed)
            .ok_or_else(|| format!("{} could not be found after unpacking.", managed.label()))?;
        update_settings(app, |settings| {
            settings.programs.insert(managed, program);
            settings.versions.insert(managed, version.clone());
            Ok(())
        })?;
        Ok(version.clone())
    }
    .await;
    let _ = std::fs::remove_file(&download);
    let _ = std::fs::remove_dir_all(&staging);
    result
}

async fn download_to(
    app: &AppHandle,
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    managed: Managed,
) -> Result<(), String> {
    let response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("The download could not start: {error}"))?;
    let total = response.content_length();
    let mut file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    let mut received = 0u64;
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| format!("The download stopped: {error}"))?;
        file.write_all(&chunk).map_err(|error| error.to_string())?;
        received += chunk.len() as u64;
        if last.elapsed() >= Duration::from_millis(250) {
            last = Instant::now();
            let _ = app.emit(INSTALL_EVENT, InstallMessage::Progress { id: managed, received, total });
        }
    }
    file.flush().map_err(|error| error.to_string())?;
    let _ = app.emit(INSTALL_EVENT, InstallMessage::Progress { id: managed, received, total });
    Ok(())
}

fn run(command: &mut std::process::Command, what: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashing over Orivo.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("{what} could not run: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("{what} failed: {}", stderr.lines().last().unwrap_or("").trim()))
    }
}

fn unpack(archive: &Path, folder: &Path, managed: Managed) -> Result<(), String> {
    let extension = archive
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "appimage" => {
            let target = folder.join(format!("{}.AppImage", managed.id()));
            std::fs::copy(archive, &target).map_err(|error| error.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        "dmg" => unpack_dmg(archive, folder),
        _ => unpack_archive(archive, folder),
    }
}

#[cfg(windows)]
fn unpack_archive(archive: &Path, folder: &Path) -> Result<(), String> {
    // Windows' own bsdtar reads zip and 7z alike.
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    run(
        std::process::Command::new(system.join("System32").join("tar.exe"))
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(folder),
        "Unpacking",
    )
}

#[cfg(target_os = "macos")]
fn unpack_archive(archive: &Path, folder: &Path) -> Result<(), String> {
    run(
        std::process::Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(archive).arg(folder),
        "Unpacking",
    )
}

#[cfg(not(any(windows, target_os = "macos")))]
fn unpack_archive(archive: &Path, folder: &Path) -> Result<(), String> {
    run(
        std::process::Command::new("bsdtar").arg("-xf").arg(archive).arg("-C").arg(folder),
        "Unpacking",
    )
}

#[cfg(target_os = "macos")]
fn unpack_dmg(archive: &Path, folder: &Path) -> Result<(), String> {
    let mount = folder.with_extension("mount");
    let _ = std::fs::create_dir_all(&mount);
    run(
        std::process::Command::new("/usr/bin/hdiutil")
            .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
            .arg(&mount)
            .arg(archive),
        "Opening the disk image",
    )?;
    let copied = (|| {
        let app = std::fs::read_dir(&mount)
            .map_err(|error| error.to_string())?
            .flatten()
            .map(|entry| entry.path())
            .find(|path| path.extension().is_some_and(|extension| extension == "app"))
            .ok_or_else(|| "The disk image holds no app.".to_string())?;
        run(
            std::process::Command::new("/usr/bin/ditto").arg(&app).arg(folder.join(app.file_name().unwrap_or_default())),
            "Copying the app",
        )
    })();
    let _ = run(std::process::Command::new("/usr/bin/hdiutil").arg("detach").arg(&mount), "Closing the disk image");
    let _ = std::fs::remove_dir(&mount);
    copied
}

#[cfg(not(target_os = "macos"))]
fn unpack_dmg(_archive: &Path, _folder: &Path) -> Result<(), String> {
    Err("A disk image only opens on a Mac.".into())
}

// --- Custom emulators -------------------------------------------------------

/// Add an emulator: its program is picked first, and named after it.
#[tauri::command]
pub async fn emulators_add_custom(app: AppHandle) -> Result<Option<EmulatorsView>, String> {
    require_supported()?;
    let Some(program) = pick_program("Choose an emulator".into()).await else {
        return Ok(None);
    };
    let name = program
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Emulator".into());
    update_settings(&app, |settings| {
        let id = unique_id(&name, settings);
        settings.custom.push(CustomEmulator {
            id,
            name,
            program,
            arguments: emulators::default_custom_arguments(),
        });
        Ok(Some(view(settings)))
    })
}

fn unique_id(name: &str, settings: &Settings) -> String {
    let base: String = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .take(24)
        .collect();
    let base = if base.is_empty() { "emulator".to_string() } else { base };
    let mut id = base.clone();
    let mut next = 2;
    while settings.custom(&id).is_some() {
        id = format!("{base}{next}");
        next += 1;
    }
    id
}

#[tauri::command]
pub fn emulators_update_custom(
    app: AppHandle,
    id: String,
    name: String,
    arguments: String,
) -> Result<EmulatorsView, String> {
    require_supported()?;
    let name = name.trim().chars().take(60).collect::<String>();
    let arguments = arguments.trim().chars().take(400).collect::<String>();
    update_settings(&app, |settings| {
        let custom = settings
            .custom
            .iter_mut()
            .find(|custom| custom.id == id)
            .ok_or_else(|| "That emulator was removed.".to_string())?;
        if !name.is_empty() {
            custom.name = name;
        }
        custom.arguments = if arguments.is_empty() { emulators::default_custom_arguments() } else { arguments };
        Ok(view(settings))
    })
}

/// Choose another program for a custom emulator.
#[tauri::command]
pub async fn emulators_locate_custom(app: AppHandle, id: String) -> Result<Option<EmulatorsView>, String> {
    require_supported()?;
    let Some(program) = pick_program("Choose an emulator".into()).await else {
        return Ok(None);
    };
    update_settings(&app, |settings| {
        let custom = settings
            .custom
            .iter_mut()
            .find(|custom| custom.id == id)
            .ok_or_else(|| "That emulator was removed.".to_string())?;
        custom.program = program;
        Ok(Some(view(settings)))
    })
}

#[tauri::command]
pub fn emulators_remove_custom(app: AppHandle, id: String) -> Result<EmulatorsView, String> {
    require_supported()?;
    let choice = EmulatorChoice::Custom(id.clone()).id();
    update_settings(&app, |settings| {
        settings.custom.retain(|custom| custom.id != id);
        // The games that used it go back to automatic.
        for game in settings.games.values_mut() {
            if game.emulator.as_deref() == Some(choice.as_str()) {
                game.emulator = None;
            }
        }
        settings.games.retain(|_, game| *game != GameChoice::default());
        Ok(view(settings))
    })
}

// ---------------------------------------------------------------------------
// A game's page
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionView {
    id: String,
    label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameEmulatorView {
    /// `auto`, or the id of what the player chose.
    choice: String,
    /// The emulator Play starts now, by name.
    resolved: Option<String>,
    /// What stops Play, when something does.
    missing: Option<String>,
    /// The game file's name.
    rom: Option<String>,
    /// The file was picked by the player (it can be cleared).
    rom_picked: bool,
    options: Vec<OptionView>,
}

/// Refusal when the game left the catalogue (removed, resynced, stale id).
/// `src/sentry.ts` compares this text to keep that expected refusal out of
/// Sentry, so change both together; a test locks it.
pub(crate) const GAME_GONE_MESSAGE: &str = "This game is no longer in the library.";

fn game(state: &State<'_, AppState>, game_id: &str) -> Result<Game, String> {
    state
        .catalog
        .read()
        .map_err(|_| "The game catalog is temporarily unavailable".to_string())?
        .games
        .iter()
        .find(|game| game.id == game_id)
        .cloned()
        .ok_or_else(|| GAME_GONE_MESSAGE.to_string())
}

fn game_view(settings: &Settings, game: &Game) -> Option<GameEmulatorView> {
    if !SUPPORTED || !emulators::offers_choice(settings, game) {
        return None;
    }
    let chosen = settings.games.get(&game.id).cloned().unwrap_or_default();
    let (resolved, missing) = match emulators::resolve(settings, game) {
        Resolution::Plan(plan) => (Some(plan.label), None),
        Resolution::Missing(message) => (None, Some(message)),
        Resolution::NotEmulated => (None, None),
    };
    let rom = emulators::rom_for(settings, game);
    let program = game.executable_path.as_deref();
    let mut options = vec![OptionView { id: "auto".into(), label: String::new() }];
    let bundled = program
        .and_then(|program| emulators::bundled_near(rom.as_deref().unwrap_or(program)))
        .map(|(_, label)| label);
    if let Some(label) = bundled {
        options.push(OptionView { id: "bundled".into(), label: label.into() });
    }
    for managed in Managed::ALL {
        options.push(OptionView { id: managed.id().into(), label: managed.label().into() });
    }
    for custom in &settings.custom {
        options.push(OptionView { id: EmulatorChoice::Custom(custom.id.clone()).id(), label: custom.name.clone() });
    }
    options.push(OptionView { id: "none".into(), label: String::new() });
    Some(GameEmulatorView {
        choice: chosen.emulator.unwrap_or_else(|| "auto".into()),
        resolved,
        missing,
        rom: rom.as_deref().map(file_name),
        rom_picked: chosen.rom.is_some(),
        options,
    })
}

#[tauri::command]
pub fn game_emulator(
    app: AppHandle,
    game_id: String,
    state: State<'_, AppState>,
) -> Result<Option<GameEmulatorView>, String> {
    let game = game(&state, &game_id)?;
    Ok(game_view(&load_settings(&app), &game))
}

#[tauri::command]
pub fn set_game_emulator(
    app: AppHandle,
    game_id: String,
    emulator: String,
    state: State<'_, AppState>,
) -> Result<Option<GameEmulatorView>, String> {
    require_supported()?;
    let game = game(&state, &game_id)?;
    let choice = if emulator == "auto" {
        None
    } else {
        Some(EmulatorChoice::parse(&emulator).ok_or_else(|| "Unknown emulator.".to_string())?.id())
    };
    update_settings(&app, |settings| {
        let entry = settings.games.entry(game.id.clone()).or_default();
        entry.emulator = choice;
        if *entry == GameChoice::default() {
            settings.games.remove(&game.id);
        }
        Ok(game_view(settings, &game))
    })
}

/// Pick the game file for a card (`clear` puts it back to the guessed one).
#[tauri::command]
pub async fn choose_game_rom(
    app: AppHandle,
    game_id: String,
    clear: Option<bool>,
    state: State<'_, AppState>,
) -> Result<Option<GameEmulatorView>, String> {
    require_supported()?;
    let game = game(&state, &game_id)?;
    let rom = if clear.unwrap_or(false) {
        None
    } else {
        let start = game.executable_path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        match pick_game_file(start).await {
            Some(path) => Some(path),
            None => return Ok(game_view(&load_settings(&app), &game)),
        }
    };
    update_settings(&app, |settings| {
        let entry = settings.games.entry(game.id.clone()).or_default();
        entry.rom = rom;
        if *entry == GameChoice::default() {
            settings.games.remove(&game.id);
        }
        Ok(game_view(settings, &game))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_gone_message_matches_the_frontend_filter() {
        // src/sentry.ts compares this exact text.
        assert_eq!(GAME_GONE_MESSAGE, "This game is no longer in the library.");
    }

    #[test]
    fn a_custom_emulator_gets_an_id_no_other_has() {
        let mut settings = Settings::default();
        assert_eq!(unique_id("PCSX2 Qt!", &settings), "pcsx2qt");
        settings.custom.push(CustomEmulator {
            id: "pcsx2qt".into(),
            name: "x".into(),
            program: PathBuf::from("x"),
            arguments: String::new(),
        });
        assert_eq!(unique_id("PCSX2 Qt", &settings), "pcsx2qt2");
        assert_eq!(unique_id("ÉÉ", &settings), "emulator");
    }
}
