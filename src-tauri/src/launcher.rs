use crate::catalog::{Game, LaunchTarget};
use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
};

#[derive(Debug)]
pub enum LaunchError {
    MissingExecutable,
    PermissionDenied(std::path::PathBuf),
    SteamNotInstalled,
    #[cfg(not(target_os = "macos"))]
    // Windows and Linux now dispatch Steam URLs themselves; only platforms
    // with no opener at all still produce this, so on those two it is never
    // constructed — kept for the Display arm and the fallback stubs.
    #[allow(dead_code)]
    SteamUnsupported,
    SteamDispatchFailed(ExitStatus),
    /// The store this game was synced from has no client on this machine, or
    /// no client at all on this platform. The message names the store so the
    /// user is not left guessing which connection is at fault.
    ProviderClientMissing {
        label: &'static str,
    },
    /// The store sells entitlements Orivo cannot start: an Xbox console title,
    /// or an Instant Gaming key that lives on whichever store redeemed it.
    ProviderNotLaunchable {
        label: &'static str,
    },
    ProviderDispatchFailed {
        label: &'static str,
        status: ExitStatus,
    },
    /// The store has a client here, but publishes no way for another app to ask
    /// it to start a download.
    ProviderInstallUnsupported {
        label: &'static str,
    },
    /// No runner host resolved this target. Every runner — the two native
    /// adapters and any installed plugin — is resolved before the launch service
    /// is reached, so this is the backstop for a card whose runner is no longer
    /// installed, or a request that arrived without a configured profile.
    RunnerUnavailable {
        runner_id: String,
    },
    /// A shortcut that does not open a game launcher, or one only another
    /// operating system can open (a Windows `.lnk` on a Mac).
    ShortcutUnsupported(PathBuf),
    /// The operating system's opener refused the shortcut's address. Windows
    /// hands addresses to explorer, whose status means nothing, so never there.
    #[cfg_attr(windows, allow(dead_code))]
    ShortcutDispatchFailed(ExitStatus),
    /// The game asks for administrator rights and the player said no to
    /// Windows' prompt.
    #[cfg_attr(not(windows), allow(dead_code))]
    ElevationDeclined(PathBuf),
    /// Windows refused the file as a program (wrong architecture, empty or
    /// truncated download, a script). Nothing a retry fixes: the player has to
    /// point Orivo at another file.
    NotRunnable,
    Process(io::Error),
}

/// What Play says when a game is no longer where Orivo left it, and could
/// not be found where it went.
pub const MOVED_GAME_MESSAGE: &str = "This game is no longer where Orivo left it. Press Locate to show Orivo where it is now.";

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The path stays on this side: the WebView is told what to do.
            Self::MissingExecutable => write!(f, "{}", MOVED_GAME_MESSAGE),
            Self::PermissionDenied(path) => {
                write!(f, "executable is not readable: {}", path.display())
            }
            Self::SteamNotInstalled => {
                write!(
                    f,
                    "This Steam game is no longer installed locally. Refresh Steam and try again."
                )
            }
            #[cfg(not(target_os = "macos"))]
            Self::SteamUnsupported => {
                write!(f, "Steam launching is not supported on this platform yet")
            }
            Self::SteamDispatchFailed(status) => {
                write!(f, "Steam could not accept the launch request ({status})")
            }
            Self::RunnerUnavailable { runner_id } => {
                write!(
                    f,
                    "The {} runner is not available yet. Configure or enable its plugin and try again.",
                    runner_id
                )
            }
            Self::ProviderClientMissing { label } => write!(
                f,
                "Install the {label} app on this machine to start this game. Orivo keeps it in your library either way."
            ),
            Self::ProviderNotLaunchable { label } => write!(
                f,
                "{label} games cannot be started from Orivo. This entry records what you own."
            ),
            Self::ProviderDispatchFailed { label, status } => {
                write!(f, "{label} could not accept the launch request ({status})")
            }
            Self::ProviderInstallUnsupported { label } => write!(
                f,
                "{label} does not let another app start a download. Install this game in {label} itself."
            ),
            Self::ShortcutUnsupported(path) => write!(
                f,
                "This shortcut cannot be opened on this device: {}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::ShortcutDispatchFailed(status) => {
                write!(
                    f,
                    "The game's launcher could not accept the request ({status})"
                )
            }
            Self::ElevationDeclined(path) => write!(
                f,
                "{} needs administrator rights, and Windows' request was declined.",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::NotRunnable => write!(f, "{NOT_RUNNABLE_MESSAGE}"),
            Self::Process(error) => write!(f, "process could not be started: {error}"),
        }
    }
}

impl std::error::Error for LaunchError {}

#[cfg(test)]
pub fn launch(game: &Game) -> Result<(), LaunchError> {
    launch_owned(game).map(drop)
}

/// A game process Orivo started itself, and can therefore time.
pub enum GameProcess {
    Child(std::process::Child),
    /// Started through Windows' elevation prompt: Orivo holds only a handle to
    /// it, since a process running as administrator is not its child.
    #[cfg(windows)]
    Elevated(elevated::ElevatedProcess),
}

impl GameProcess {
    /// OS process id, when the handle exposes one.
    pub fn id(&self) -> Option<u32> {
        match self {
            Self::Child(child) => Some(child.id()),
            #[cfg(windows)]
            Self::Elevated(process) => process.id(),
        }
    }

    /// Non-blocking exit check: `Ok(true)` once the process has exited,
    /// `Ok(false)` while it is still running.
    pub fn try_wait(&mut self) -> io::Result<bool> {
        match self {
            Self::Child(child) => Ok(child.try_wait()?.is_some()),
            #[cfg(windows)]
            Self::Elevated(process) => process.try_wait(),
        }
    }

    /// Block until the game has exited.
    pub fn wait(&mut self) -> io::Result<()> {
        match self {
            Self::Child(child) => child.wait().map(drop),
            #[cfg(windows)]
            Self::Elevated(process) => process.wait(),
        }
    }
}

/// Start a game and hand back the process when the game is one Orivo started
/// itself. A store client's hand-off has no process of Orivo's to return: the
/// client owns the game, so how long it ran is not Orivo's to know.
pub fn launch_owned(game: &Game) -> Result<Option<GameProcess>, LaunchError> {
    match &game.launch_target {
        LaunchTarget::Direct => match game.executable_path.as_deref() {
            // A shortcut the player kept is opened, as a double-click would:
            // the launcher or the shell it hands off to owns the game.
            Some(path) if is_shortcut_file(path) => open_shortcut(path).map(|()| None),
            _ => launch_direct(game),
        },
        LaunchTarget::Steam { app_id } => {
            if !game
                .installation_path
                .as_ref()
                .is_some_and(|path| path.is_dir())
            {
                return Err(LaunchError::SteamNotInstalled);
            }
            launch_steam(*app_id).map(|()| None)
        }
        LaunchTarget::Runner { runner_id, .. } => {
            // A runner id, a game reference and a profile id never become a
            // process here. The runner host resolves a validated profile and a
            // typed launch intent first, and it is the only thing that may hand
            // this service a program to start — which is why a target that
            // reaches this arm is refused rather than interpreted.
            Err(LaunchError::RunnerUnavailable {
                runner_id: runner_id.clone(),
            })
        }
        LaunchTarget::Provider { provider, app_ref } => {
            launch_provider(provider, app_ref).map(|()| None)
        }
    }
}

/// Every connected store Orivo can hand a launch to, and how. The mapping is
/// closed and lives here: a provider token that is not in this table simply has
/// no way to reach a process, whatever a sync wrote into the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderClient {
    pub label: &'static str,
    /// The client's URI scheme template. `{ref}` is replaced by the launch
    /// reference after percent-encoding.
    uri_template: &'static str,
    /// The same client's "start a download" template, for the stores that
    /// publish one. `None` means Orivo has no way to ask that client to
    /// install, so it never offers the button.
    install_uri_template: Option<&'static str>,
    /// Absolute locations that prove the client is installed. Detection is a
    /// plain existence check: Orivo never asks a store where it lives.
    macos_bundles: &'static [&'static str],
    windows_relative_paths: &'static [&'static str],
    /// Set for the Microsoft Store, whose "client" is Windows itself.
    windows_builtin: bool,
}

pub fn provider_client(provider: &str) -> Option<ProviderClient> {
    match provider {
        "epic" => Some(ProviderClient {
            label: "Epic Games",
            uri_template: "com.epicgames.launcher://apps/{ref}?action=launch&silent=true",
            // The launcher owns the download itself: disk choice, confirmation
            // and progress all stay in Epic's hands, exactly as Steam's
            // `steam://install` works.
            install_uri_template: Some("com.epicgames.launcher://apps/{ref}?action=install"),
            macos_bundles: &["/Applications/Epic Games Launcher.app"],
            windows_relative_paths: &["Epic Games/Launcher/Portal/Binaries/Win32"],
            windows_builtin: false,
        }),
        "gog" => Some(ProviderClient {
            label: "GOG",
            // Galaxy has no documented direct-launch URI, so this opens the
            // game in Galaxy, which is where Play and Install live.
            uri_template: "goggalaxy://openGameView/{ref}",
            install_uri_template: None,
            macos_bundles: &["/Applications/GOG Galaxy.app"],
            windows_relative_paths: &["GOG Galaxy"],
            windows_builtin: false,
        }),
        "ubisoft" => Some(ProviderClient {
            label: "Ubisoft Connect",
            uri_template: "uplay://launch/{ref}/0",
            install_uri_template: None,
            // Ubisoft Connect has no macOS build, so this list is empty on
            // purpose: detection then reports the client as missing.
            macos_bundles: &[],
            windows_relative_paths: &["Ubisoft/Ubisoft Game Launcher"],
            windows_builtin: false,
        }),
        "microsoft-store" => Some(ProviderClient {
            label: "Microsoft Store",
            uri_template: "shell:AppsFolder\\{ref}!App",
            install_uri_template: None,
            macos_bundles: &[],
            windows_relative_paths: &[],
            windows_builtin: true,
        }),
        // Xbox console entitlements and Instant Gaming keys are records of what
        // you own, not something this machine can start.
        _ => None,
    }
}

impl ProviderClient {
    pub fn installed(&self) -> bool {
        if cfg!(target_os = "macos") {
            return self
                .macos_bundles
                .iter()
                .any(|bundle| Path::new(bundle).exists());
        }
        if cfg!(target_os = "windows") {
            if self.windows_builtin {
                return true;
            }
            return self.windows_relative_paths.iter().any(|relative| {
                ["ProgramFiles(x86)", "ProgramFiles", "ProgramW6432"]
                    .iter()
                    .filter_map(std::env::var_os)
                    .any(|root| PathBuf::from(root).join(relative).exists())
            });
        }
        false
    }

    fn uri(&self, app_ref: &str) -> String {
        self.uri_template
            .replace("{ref}", &percent_encode_reference(app_ref))
    }

    fn install_uri(&self, app_ref: &str) -> Option<String> {
        self.install_uri_template
            .map(|template| template.replace("{ref}", &percent_encode_reference(app_ref)))
    }
}

/// Whether the Play button on a connected-store game should be live. This is
/// what keeps Orivo from offering to start something it cannot start.
pub fn provider_launchable(provider: &str) -> bool {
    // A phone has no Epic client; Orivo installs Epic games there itself and
    // starts them through Winlator, so the card's own install state decides.
    if orivo_installs_on_this_device(provider) {
        return true;
    }
    // An Android game is an app on this very phone: Android itself starts it.
    if cfg!(target_os = "android") && provider == crate::android_games::PROVIDER {
        return true;
    }
    provider_client(provider).is_some_and(|client| client.installed())
}

/// Whether Orivo can hand this store an install request at all. Same rule as
/// launching — the client has to be here — plus a published install URI.
pub fn provider_installable(provider: &str) -> bool {
    if orivo_installs_on_this_device(provider) {
        return true;
    }
    provider_client(provider)
        .is_some_and(|client| client.install_uri_template.is_some() && client.installed())
}

/// Stores whose games Orivo downloads itself on this device rather than
/// handing the download to the store's client (`epic_android.rs` on Android,
/// `epic_macos.rs` on direct macOS).
pub fn orivo_installs_on_this_device(provider: &str) -> bool {
    provider == "epic" && crate::platform::CURRENT.epic_self_download
}

/// Ask a connected store's own client to begin a download. Like Steam's install
/// path this deliberately works for a game that is owned but not installed yet;
/// the client owns confirmation, disk selection and the download itself.
pub fn install_provider(provider: &str, app_ref: &str) -> Result<(), LaunchError> {
    let client = provider_client(provider).ok_or(LaunchError::ProviderNotLaunchable {
        label: "This store",
    })?;
    if !client.installed() {
        return Err(LaunchError::ProviderClientMissing {
            label: client.label,
        });
    }
    let uri = client
        .install_uri(app_ref)
        .ok_or(LaunchError::ProviderInstallUnsupported {
            label: client.label,
        })?;
    dispatch_provider_uri(&client, &uri)
}

fn launch_provider(provider: &str, app_ref: &str) -> Result<(), LaunchError> {
    let client = provider_client(provider).ok_or(LaunchError::ProviderNotLaunchable {
        label: crate::catalog::GameSource::from_provider_token(provider)
            .and_then(|source| match source {
                crate::catalog::GameSource::Xbox => Some("Xbox"),
                crate::catalog::GameSource::InstantGaming => Some("Instant Gaming"),
                _ => None,
            })
            .unwrap_or("This store"),
    })?;
    if !client.installed() {
        return Err(LaunchError::ProviderClientMissing {
            label: client.label,
        });
    }
    dispatch_provider_uri(&client, &client.uri(app_ref))
}

/// Hand the URI to the client through the operating system's own opener, with
/// no shell in between. On macOS the request is pinned to the bundle that was
/// just verified to exist, so a hijacked scheme handler cannot receive it.
#[cfg(target_os = "macos")]
fn dispatch_provider_uri(client: &ProviderClient, uri: &str) -> Result<(), LaunchError> {
    let bundle = client
        .macos_bundles
        .iter()
        .find(|bundle| Path::new(bundle).exists())
        .ok_or(LaunchError::ProviderClientMissing {
            label: client.label,
        })?;
    let status = provider_uri_command(bundle, uri)
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    if status.success() {
        Ok(())
    } else {
        Err(LaunchError::ProviderDispatchFailed {
            label: client.label,
            status,
        })
    }
}

#[cfg(target_os = "macos")]
fn provider_uri_command(bundle: &str, uri: &str) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command
        .args(["-a", bundle, uri])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(target_os = "windows")]
fn dispatch_provider_uri(client: &ProviderClient, uri: &str) -> Result<(), LaunchError> {
    // `explorer.exe` resolves a registered scheme without going through a
    // command interpreter, so the reference never reaches a shell parser.
    let status = Command::new("explorer.exe")
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    // Explorer reports a non-zero status even on success for shell verbs, so
    // only a spawn failure is treated as a launch failure here.
    let _ = status;
    let _ = client;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn dispatch_provider_uri(client: &ProviderClient, _uri: &str) -> Result<(), LaunchError> {
    Err(LaunchError::ProviderClientMissing {
        label: client.label,
    })
}

/// The launch reference already passed the catalog's opaque grammar, so this
/// only has to encode the few characters a URI gives meaning to — chiefly the
/// colons separating an Epic namespace, catalog item and app name.
fn percent_encode_reference(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Dispatch a fixed Steam install URI for a validated catalog AppID. Unlike a
/// normal launch this intentionally works for a game that is owned but not
/// installed yet; Steam owns its confirmation, disk selection, and download
/// lifecycle.
pub fn install_steam(app_id: u32) -> Result<(), LaunchError> {
    dispatch_steam_uri(steam_install_uri(app_id))
}

fn launch_direct(game: &Game) -> Result<Option<GameProcess>, LaunchError> {
    launch_direct_with_env(game, &[])
}

/// A direct start with variables added to the game's environment: how a built
/// nxnative app is started as a console would (`nxnative::console_env`).
pub fn launch_direct_with_env(
    game: &Game,
    env: &[(&str, String)],
) -> Result<Option<GameProcess>, LaunchError> {
    let executable = game
        .executable_path
        .as_ref()
        .ok_or_else(|| LaunchError::MissingExecutable)?;
    if !executable.is_file() {
        return Err(LaunchError::MissingExecutable);
    }
    if !is_executable(executable) {
        return Err(LaunchError::PermissionDenied(executable.clone()));
    }

    let mut command = Command::new(executable);
    command
        .args(&game.arguments)
        .envs(env.iter().map(|(key, value)| (*key, value.as_str())))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(directory) = game.working_directory.as_ref() {
        command.current_dir(directory);
    }

    match command.spawn() {
        Ok(child) => Ok(Some(GameProcess::Child(child))),
        // A game whose manifest asks for administrator rights (or that Windows
        // takes for an installer) cannot be created by a normal process. A
        // double-click would show the elevation prompt, so Orivo asks for it too.
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(elevated::ERROR_ELEVATION_REQUIRED) => {
            elevated::spawn(
                executable,
                &game.arguments,
                game.working_directory.as_deref(),
            )
        }
        Err(error) => Err(classify_spawn_error(error)),
    }
}

/// `ERROR_BAD_EXE_FORMAT`, kept outside `cfg(windows)` so the classification
/// is testable on any host.
const ERROR_BAD_EXE_FORMAT: i32 = 193;

/// Shown as is: it names no path, and the front matches it to keep this
/// expected refusal out of Sentry (`EXPECTED_REFUSALS` in src/sentry.ts).
const NOT_RUNNABLE_MESSAGE: &str =
    "This file is not a program Windows can run. Use Locate to pick another one.";

/// An OS code 193 is the file's fault, not a failure of Orivo; any other error
/// stays a `Process` error.
fn classify_spawn_error(error: io::Error) -> LaunchError {
    if error.raw_os_error() == Some(ERROR_BAD_EXE_FORMAT) {
        LaunchError::NotRunnable
    } else {
        LaunchError::Process(error)
    }
}

/// Windows' elevation prompt, for a game that cannot start without it.
#[cfg(windows)]
mod elevated {
    use super::{GameProcess, LaunchError};
    use std::{
        ffi::OsStr,
        io,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::Path,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_CANCELLED, WAIT_TIMEOUT},
        System::Threading::{GetProcessId, INFINITE, WaitForSingleObject},
        UI::Shell::{
            SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        },
    };

    pub const ERROR_ELEVATION_REQUIRED: i32 =
        windows_sys::Win32::Foundation::ERROR_ELEVATION_REQUIRED as i32;
    const SW_SHOWNORMAL: i32 = 1;
    const WAIT_OBJECT_0: u32 = 0;

    pub struct ElevatedProcess(OwnedHandle);

    impl ElevatedProcess {
        pub fn id(&self) -> Option<u32> {
            // SAFETY: the handle is owned and open for as long as `self` lives.
            let pid = unsafe { GetProcessId(self.0.as_raw_handle()) };
            (pid != 0).then_some(pid)
        }

        pub fn try_wait(&mut self) -> io::Result<bool> {
            // SAFETY: the handle is owned and open for as long as `self` lives.
            let result = unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) };
            if result == WAIT_OBJECT_0 {
                Ok(true)
            } else if result == WAIT_TIMEOUT {
                Ok(false)
            } else {
                Err(io::Error::last_os_error())
            }
        }

        pub fn wait(&mut self) -> io::Result<()> {
            // SAFETY: the handle is owned and open for as long as `self` lives.
            let result = unsafe { WaitForSingleObject(self.0.as_raw_handle(), INFINITE) };
            if result == WAIT_OBJECT_0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// The `runas` verb is what Explorer uses for a program that needs
    /// elevation: Windows shows its prompt, and the game starts only if the
    /// player accepts it.
    pub fn spawn(
        executable: &Path,
        arguments: &[String],
        directory: Option<&Path>,
    ) -> Result<Option<GameProcess>, LaunchError> {
        let verb = wide(OsStr::new("runas"));
        let file = wide(executable.as_os_str());
        let parameters = wide(OsStr::new(&super::windows_command_line(arguments)));
        let directory = directory.map(|directory| wide(directory.as_os_str()));

        // SAFETY: every field is plain data, and all-zero is the documented
        // "not set" for each of them.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = parameters.as_ptr();
        info.lpDirectory = directory
            .as_ref()
            .map_or(std::ptr::null(), |directory| directory.as_ptr());
        info.nShow = SW_SHOWNORMAL;

        // SAFETY: `info` and the strings it points to outlive the call.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            let error = io::Error::last_os_error();
            return Err(if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                LaunchError::ElevationDeclined(executable.to_path_buf())
            } else {
                LaunchError::Process(error)
            });
        }
        if info.hProcess.is_null() {
            // Started, but Windows did not say which process it is: the game
            // runs, only its play time goes uncounted.
            return Ok(None);
        }
        // SAFETY: `SEE_MASK_NOCLOSEPROCESS` hands this handle to the caller,
        // who is now its only owner.
        let handle = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        Ok(Some(GameProcess::Elevated(ElevatedProcess(handle))))
    }
}

/// Join arguments into one Windows command line, quoted the way the C runtime
/// splits it back (the rules `std::process::Command` follows), needed here
/// because the elevation prompt takes the line as a single string.
#[cfg(any(windows, test))]
fn windows_command_line(arguments: &[String]) -> String {
    let mut line = String::new();
    for (index, argument) in arguments.iter().enumerate() {
        if index > 0 {
            line.push(' ');
        }
        let quoted = argument.is_empty() || argument.contains([' ', '\t', '\n', '\u{b}', '"']);
        if quoted {
            line.push('"');
        }
        let mut backslashes = 0;
        for character in argument.chars() {
            if character == '\\' {
                backslashes += 1;
            } else {
                if character == '"' {
                    // The backslashes before a quote are doubled, and the
                    // quote itself escaped.
                    line.push_str(&"\\".repeat(backslashes + 1));
                }
                backslashes = 0;
            }
            line.push(character);
        }
        if quoted {
            // Backslashes before the closing quote would escape it otherwise.
            line.push_str(&"\\".repeat(backslashes));
            line.push('"');
        }
    }
    line
}

/// Whether a Direct game's file is a shortcut Orivo opens rather than runs:
/// a `.url` to a game launcher, or a Windows `.lnk` only the shell can follow.
pub fn is_shortcut_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("url") || extension.eq_ignore_ascii_case("lnk")
        })
}

fn open_shortcut(path: &Path) -> Result<(), LaunchError> {
    if !path.is_file() {
        return Err(LaunchError::MissingExecutable);
    }
    let is_url = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("url"));
    if is_url {
        // Read again at every launch, and checked again: the file may have
        // changed since it was imported, and only a launcher address is ever
        // handed to the opener.
        let url = crate::shortcut::launcher_url(path)
            .ok_or_else(|| LaunchError::ShortcutUnsupported(path.to_path_buf()))?;
        dispatch_shortcut_url(&url)
    } else {
        open_shell_link(path)
    }
}

#[cfg(target_os = "macos")]
fn dispatch_shortcut_url(url: &str) -> Result<(), LaunchError> {
    let status = shortcut_url_command(url)
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    if status.success() {
        Ok(())
    } else {
        Err(LaunchError::ShortcutDispatchFailed(status))
    }
}

/// A Steam address goes to the Steam bundle itself, as Orivo's own Steam
/// launches do; other launchers through their registered scheme.
#[cfg(target_os = "macos")]
fn shortcut_url_command(url: &str) -> Command {
    let mut command = Command::new("/usr/bin/open");
    if url
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("steam"))
    {
        command.args(["-b", "com.valvesoftware.steam"]);
    }
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Windows: explorer resolves the registered scheme with no shell in between,
/// exactly like a store hand-off. Its exit status means nothing for a verb.
#[cfg(target_os = "windows")]
fn dispatch_shortcut_url(url: &str) -> Result<(), LaunchError> {
    explorer_open(std::ffi::OsStr::new(url))
}

#[cfg(target_os = "linux")]
fn dispatch_shortcut_url(url: &str) -> Result<(), LaunchError> {
    let status = Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    if status.success() {
        Ok(())
    } else {
        Err(LaunchError::ShortcutDispatchFailed(status))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn dispatch_shortcut_url(_url: &str) -> Result<(), LaunchError> {
    Err(LaunchError::ShortcutUnsupported(PathBuf::new()))
}

/// A `.lnk` is opened the way a double-click opens it, so everything the
/// shortcut carries — elevation, compatibility settings, a Store app — is
/// honoured by Windows itself.
#[cfg(target_os = "windows")]
fn open_shell_link(path: &Path) -> Result<(), LaunchError> {
    explorer_open(path.as_os_str())
}

#[cfg(not(target_os = "windows"))]
fn open_shell_link(path: &Path) -> Result<(), LaunchError> {
    Err(LaunchError::ShortcutUnsupported(path.to_path_buf()))
}

#[cfg(target_os = "windows")]
fn explorer_open(target: &std::ffi::OsStr) -> Result<(), LaunchError> {
    Command::new("explorer.exe")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    Ok(())
}

/// Steam is handed a URL assembled from a validated catalog app id. We wait
/// for the OS opener to accept the URI, not for the game process itself, so a
/// missing or unregistered handler surfaces as a dispatch failure instead of a
/// silent no-op. Each supported OS has its own opener, chosen below.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn launch_steam(app_id: u32) -> Result<(), LaunchError> {
    dispatch_steam_uri(steam_launch_uri(app_id))
}

/// macOS and Linux: wait for `/usr/bin/open` / `xdg-open` to accept the URI
/// (`-W` would block on the game itself), so their exit status stays a real
/// answer about the handler.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn dispatch_steam_uri(uri: String) -> Result<(), LaunchError> {
    let status = steam_uri_command(&uri)
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    if status.success() {
        Ok(())
    } else {
        Err(LaunchError::SteamDispatchFailed(status))
    }
}

/// Windows: the same explorer hand-off `dispatch_provider_uri` uses — it
/// resolves the registered scheme with no shell in between, so the reference
/// never reaches a command interpreter. Explorer's exit status is meaningless
/// (non-zero even on success for verbs), so only a spawn failure counts.
#[cfg(target_os = "windows")]
fn dispatch_steam_uri(uri: String) -> Result<(), LaunchError> {
    Command::new("explorer.exe")
        .arg(&uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(LaunchError::Process)?
        .wait()
        .map_err(LaunchError::Process)?;
    Ok(())
}

/// Pinned to the registered Steam bundle rather than the default URL handler,
/// so a hijacked `steam://` scheme registration cannot receive the request.
#[cfg(target_os = "macos")]
fn steam_uri_command(uri: &str) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command
        .args(["-b", "com.valvesoftware.steam", uri])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Linux: the desktop's standard opener hands `steam://` to Steam's own
/// registered handler.
#[cfg(target_os = "linux")]
fn steam_uri_command(uri: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn launch_steam(_app_id: u32) -> Result<(), LaunchError> {
    Err(LaunchError::SteamUnsupported)
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
fn dispatch_steam_uri(_uri: String) -> Result<(), LaunchError> {
    Err(LaunchError::SteamUnsupported)
}

fn steam_launch_uri(app_id: u32) -> String {
    format!("steam://run/{app_id}")
}

fn steam_install_uri(app_id: u32) -> String {
    format!("steam://install/{app_id}")
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.metadata()
        .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Windows has no execute bit, and a read-only attribute does not stop a
/// program from running: only whether the file can be read matters.
#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    std::fs::File::open(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_exe_format_is_not_runnable_and_other_errors_stay_process_errors() {
        let bad = classify_spawn_error(io::Error::from_raw_os_error(ERROR_BAD_EXE_FORMAT));
        assert!(matches!(bad, LaunchError::NotRunnable));
        assert_eq!(bad.to_string(), NOT_RUNNABLE_MESSAGE);
        assert!(!bad.to_string().contains('\\') && !bad.to_string().contains('/'));
        let other = classify_spawn_error(io::Error::from_raw_os_error(5));
        assert!(matches!(other, LaunchError::Process(_)));
    }
    use crate::catalog::GameSource;
    use std::{collections::BTreeMap, path::PathBuf};

    /// The program behind a `.lnk` is started with the shortcut's arguments and
    /// from its folder, which is what makes the card start the game the
    /// shortcut did.
    #[cfg(windows)]
    #[test]
    fn a_resolved_shortcut_starts_its_program_with_its_arguments_and_folder() {
        let root = std::env::temp_dir().join(format!(
            "orivo-launch-shortcut-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        let directory = root.join("Game Folder");
        std::fs::create_dir_all(&directory).unwrap();
        let script = directory.join("game.bat");
        let marker = root.join("marker.txt");
        std::fs::write(
            &script,
            format!(
                "@echo off\r\necho %~1^|%~2^|%CD%> \"{}\"\r\n",
                marker.display()
            ),
        )
        .unwrap();
        let link = root.join("Game.lnk");
        std::fs::write(
            &link,
            crate::shortcut::tests::shell_link_bytes(
                script.to_str().unwrap(),
                Some(directory.to_str().unwrap()),
                Some(r#"-windowed "--name=Player One""#),
                false,
            ),
        )
        .unwrap();

        let game = crate::game_folder::game_for_path(&link).unwrap();
        let mut child = launch_owned(&game)
            .unwrap()
            .expect("a process of Orivo's own");
        child.wait().unwrap();
        let written = std::fs::read_to_string(&marker).unwrap();
        assert_eq!(
            written.trim(),
            format!("-windowed|--name=Player One|{}", directory.display())
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_web_shortcut_is_never_opened_even_if_it_was_edited_after_import() {
        let root = std::env::temp_dir().join(format!(
            "orivo-launch-url-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&root).unwrap();
        let shortcut = root.join("Game.url");
        std::fs::write(&shortcut, "[InternetShortcut]\nURL=steam://rungameid/570\n").unwrap();
        let game = crate::game_folder::game_for_path(&shortcut).unwrap();
        assert!(is_shortcut_file(game.executable_path.as_deref().unwrap()));
        std::fs::write(&shortcut, "[InternetShortcut]\nURL=https://example.com\n").unwrap();
        assert!(matches!(
            launch_owned(&game),
            Err(LaunchError::ShortcutUnsupported(_))
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn quotes_arguments_for_a_windows_command_line_as_the_c_runtime_reads_them() {
        let line = |values: &[&str]| {
            windows_command_line(
                &values
                    .iter()
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(line(&[]), "");
        assert_eq!(line(&["-windowed", "-dx11"]), "-windowed -dx11");
        assert_eq!(
            line(&["--name=Player One", ""]),
            r#""--name=Player One" """#
        );
        assert_eq!(line(&[r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(line(&[r"C:\Games\"]), r"C:\Games\");
        assert_eq!(line(&[r"C:\My Games\"]), r#""C:\My Games\\""#);
        assert_eq!(line(&[r#"a\"b"#]), r#""a\\\"b""#);
    }

    #[test]
    fn reports_missing_executable_before_spawning() {
        let game = Game::from_executable("/definitely/not/a/game").unwrap();

        assert!(matches!(
            launch(&game),
            Err(LaunchError::MissingExecutable)
        ));
    }

    #[test]
    fn constructs_a_steam_uri_only_from_a_numeric_app_id() {
        assert_eq!(steam_launch_uri(480), "steam://run/480");
        assert_eq!(steam_install_uri(480), "steam://install/480");
    }

    #[test]
    fn refuses_a_steam_record_when_its_installation_is_gone() {
        let game = Game {
            id: "steam:480".into(),
            title: "Spacewar".into(),
            executable_path: None,
            source: GameSource::Steam,
            source_id: Some("480".into()),
            alternate_launch_targets: Vec::new(),
            launch_target: LaunchTarget::Steam { app_id: 480 },
            installation_path: Some(PathBuf::from("/definitely/not/a/Steam/game")),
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
        };

        assert!(matches!(launch(&game), Err(LaunchError::SteamNotInstalled)));
    }

    /// The backstop, not the third-party runner path. A card whose plugin was
    /// removed, or a stale request that skipped the host, must be refused with a
    /// sentence rather than turned into an invocation.
    #[test]
    fn refuses_a_runner_target_that_reached_the_launch_service_unresolved() {
        let game = Game {
            id: "runner:com.orivo.ryujinx:abc123".into(),
            title: "Example Switch Game".into(),
            executable_path: None,
            source: GameSource::Local,
            source_id: None,
            alternate_launch_targets: Vec::new(),
            launch_target: LaunchTarget::Runner {
                runner_id: "com.orivo.ryujinx".into(),
                game_ref: "rom:sha256:abc123".into(),
                profile_id: "profile-7f3b".into(),
            },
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
        };

        assert!(matches!(
            launch(&game),
            Err(LaunchError::RunnerUnavailable { runner_id }) if runner_id == "com.orivo.ryujinx"
        ));
    }

    #[test]
    fn builds_one_fixed_uri_per_store_from_a_validated_reference() {
        assert_eq!(
            provider_client("epic").unwrap().uri("d5241c:a1b2c3:Sugar"),
            "com.epicgames.launcher://apps/d5241c%3Aa1b2c3%3ASugar?action=launch&silent=true"
        );
        assert_eq!(
            provider_client("gog").unwrap().uri("1207658924"),
            "goggalaxy://openGameView/1207658924"
        );
        assert_eq!(
            provider_client("ubisoft").unwrap().uri("5416"),
            "uplay://launch/5416/0"
        );
        assert_eq!(
            provider_client("microsoft-store")
                .unwrap()
                .uri("Microsoft.MinecraftUWP_8wekyb3d8bbwe"),
            "shell:AppsFolder\\Microsoft.MinecraftUWP_8wekyb3d8bbwe!App"
        );
    }

    #[test]
    fn only_epic_publishes_an_install_uri_and_it_encodes_its_reference() {
        assert_eq!(
            provider_client("epic")
                .unwrap()
                .install_uri("d5241c:a1b2c3:Sugar")
                .as_deref(),
            Some("com.epicgames.launcher://apps/d5241c%3Aa1b2c3%3ASugar?action=install")
        );
        assert!(provider_client("gog").unwrap().install_uri("123").is_none());
        assert!(
            provider_client("microsoft-store")
                .unwrap()
                .install_uri("x")
                .is_none()
        );
        // No client on this machine, no install request — same rule as Play.
        assert!(!provider_installable("instant-gaming"));
    }

    #[test]
    fn stores_that_sell_entitlements_never_get_a_launch_path() {
        assert!(provider_client("xbox").is_none());
        assert!(provider_client("instant-gaming").is_none());
        assert!(provider_client("steam").is_none());
        assert!(!provider_launchable("xbox"));
        assert!(!provider_launchable("instant-gaming"));
    }

    #[test]
    fn refuses_an_entitlement_only_store_before_touching_the_operating_system() {
        let game = Game {
            id: "instant-gaming:1234".into(),
            title: "Elden Ring".into(),
            executable_path: None,
            source: GameSource::InstantGaming,
            source_id: Some("1234".into()),
            alternate_launch_targets: Vec::new(),
            launch_target: LaunchTarget::Provider {
                provider: "instant-gaming".into(),
                app_ref: "1234".into(),
            },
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
        };

        assert!(matches!(
            launch(&game),
            Err(LaunchError::ProviderNotLaunchable { label }) if label == "Instant Gaming"
        ));
    }

    #[test]
    fn a_reference_can_never_smuggle_a_uri_delimiter_through_the_encoder() {
        assert_eq!(percent_encode_reference("a:b"), "a%3Ab");
        assert_eq!(percent_encode_reference("a b&c"), "a%20b%26c");
        assert_eq!(percent_encode_reference("../etc"), "..%2Fetc");
        assert_eq!(
            percent_encode_reference("Microsoft.MinecraftUWP_8wekyb3d8bbwe"),
            "Microsoft.MinecraftUWP_8wekyb3d8bbwe"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pins_the_verified_store_bundle_rather_than_the_default_url_handler() {
        use std::ffi::OsStr;

        let command = provider_uri_command(
            "/Applications/Epic Games Launcher.app",
            "com.epicgames.launcher://apps/x",
        );
        let arguments = command.get_args().collect::<Vec<_>>();
        assert_eq!(command.get_program(), OsStr::new("/usr/bin/open"));
        assert_eq!(
            arguments,
            vec![
                OsStr::new("-a"),
                OsStr::new("/Applications/Epic Games Launcher.app"),
                OsStr::new("com.epicgames.launcher://apps/x"),
            ]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pins_the_steam_bundle_instead_of_using_the_default_url_handler() {
        use std::ffi::OsStr;

        let command = steam_uri_command(&steam_launch_uri(480));
        let arguments = command.get_args().collect::<Vec<_>>();
        assert_eq!(command.get_program(), OsStr::new("/usr/bin/open"));
        assert_eq!(
            arguments,
            vec![
                OsStr::new("-b"),
                OsStr::new("com.valvesoftware.steam"),
                OsStr::new("steam://run/480"),
            ]
        );
    }
}
