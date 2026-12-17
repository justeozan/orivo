//! The emulators Orivo starts a local game through: a Switch emulator (Lichii
//! or Fritchii), Dolphin, the one a repack ships beside its game, and any the
//! player adds by hand.
//!
//! This half is pure: which emulator a card goes to, which file is the game,
//! and the arguments that boot it. `emulator_commands.rs` holds the window
//! side (pickers, installs, the Plugins panel's commands).
//!
//! A card stays a `Direct` record. Nothing here rewrites the catalog: the
//! choice is kept in `emulators.json`, beside it, and read at Play. An older
//! Orivo that reads the same catalog simply starts the card as it always did.
//! The page names an emulator by a closed id (`lichii`, `custom:<id>`, …); the
//! programs and the game files are chosen in native pickers and never cross
//! the bridge.

use crate::catalog::{Game, GameSource, LaunchTarget};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const SETTINGS_FILE: &str = "emulators.json";

/// The emulators Orivo can download and keep up to date itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Managed {
    Lichii,
    Fritchii,
    Dolphin,
}

impl Managed {
    pub const ALL: [Self; 3] = [Self::Lichii, Self::Fritchii, Self::Dolphin];

    pub fn id(self) -> &'static str {
        match self {
            Self::Lichii => "lichii",
            Self::Fritchii => "fritchii",
            Self::Dolphin => "dolphin",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|managed| managed.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lichii => "Lichii",
            Self::Fritchii => "Fritchii",
            Self::Dolphin => "Dolphin",
        }
    }

    pub fn system(self) -> System {
        match self {
            Self::Lichii | Self::Fritchii => System::Switch,
            Self::Dolphin => System::Dolphin,
        }
    }

    fn flavour(self) -> Flavour {
        match self {
            Self::Lichii | Self::Fritchii => Flavour::Yuzu,
            Self::Dolphin => Flavour::Dolphin,
        }
    }

    /// The file an install is looked for under, once unpacked. Compared
    /// without case: a zip made on Windows keeps whatever case it was given.
    pub fn program_names(self) -> &'static [&'static str] {
        match self {
            Self::Lichii => &["lichii.exe", "Lichii.app", "lichii"],
            Self::Fritchii => &["fritchii.exe", "fritchii"],
            Self::Dolphin => &["Dolphin.exe", "Dolphin.app", "dolphin-emu"],
        }
    }
}

/// The two Switch emulators the Switch plugin chooses between.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SwitchEmulator {
    #[default]
    Lichii,
    Fritchii,
}

impl SwitchEmulator {
    pub fn managed(self) -> Managed {
        match self {
            Self::Lichii => Managed::Lichii,
            Self::Fritchii => Managed::Fritchii,
        }
    }
}

/// The consoles a game file is recognised as, by its extension alone. Orivo
/// never opens a game file to find out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Switch,
    /// GameCube and Wii: what Dolphin plays.
    Dolphin,
}

/// Switch and Switch 2 dumps, as yuzu's forks list them, plus `.nup`.
const SWITCH_EXTENSIONS: &[&str] = &["nsp", "xci", "nca", "nro", "nso", "nup"];
/// GameCube and Wii images Dolphin opens.
const DOLPHIN_EXTENSIONS: &[&str] = &[
    "iso", "gcm", "gcz", "ciso", "wbfs", "wia", "rvz", "wad", "dol", "elf", "tgc",
];
/// Extensions another console (or a PC game) claims as well: a card on one of
/// them goes to Dolphin only when Dolphin is there, and otherwise opens as it
/// always has.
const SHARED_EXTENSIONS: &[&str] = &["iso", "elf"];

pub fn system_of(path: &Path) -> Option<System> {
    let extension = extension_of(path);
    if SWITCH_EXTENSIONS.contains(&extension.as_str()) {
        Some(System::Switch)
    } else if DOLPHIN_EXTENSIONS.contains(&extension.as_str()) {
        Some(System::Dolphin)
    } else {
        None
    }
}

/// How an emulator is told which game to boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavour {
    /// yuzu and every fork of it: Eden, Lichii, Fritchii, Citron, Sudachi.
    Yuzu,
    Ryujinx,
    Dolphin,
}

/// Emulators a repack ships beside its game, by program name, in the order
/// one is preferred when a folder holds several. Fritchii comes before Lichii
/// because its package carries a small `lichii.exe` that only starts
/// `fritchii.exe`.
const BUNDLED: &[(&str, Flavour, &str)] = &[
    ("fritchii", Flavour::Yuzu, "Fritchii"),
    ("lichii", Flavour::Yuzu, "Lichii"),
    ("eden", Flavour::Yuzu, "Eden"),
    ("citron", Flavour::Yuzu, "Citron"),
    ("sudachi", Flavour::Yuzu, "Sudachi"),
    ("suyu", Flavour::Yuzu, "Suyu"),
    ("yuzu", Flavour::Yuzu, "yuzu"),
    ("ryujinx", Flavour::Ryujinx, "Ryujinx"),
];

/// How far above a game file a bundled emulator is looked for: a repack keeps
/// its game in `data/games/` under the folder that holds the emulator.
const BUNDLED_DEPTH: usize = 3;

fn bundled_extension_matches_host(extension: &str, is_windows: bool, is_macos: bool) -> bool {
    if is_windows {
        extension == "exe"
    } else if is_macos {
        extension == "app" || extension.is_empty()
    } else {
        extension.is_empty() || extension == "appimage"
    }
}

fn bundled_flavour(program: &Path) -> Option<(Flavour, &'static str)> {
    bundled_flavour_for_host(program, cfg!(windows), cfg!(target_os = "macos"))
}

fn bundled_flavour_for_host(
    program: &Path,
    is_windows: bool,
    is_macos: bool,
) -> Option<(Flavour, &'static str)> {
    let stem = program.file_stem()?.to_str()?.to_ascii_lowercase();
    let extension = extension_of(program);
    if !bundled_extension_matches_host(&extension, is_windows, is_macos) {
        return None;
    }
    BUNDLED
        .iter()
        .find(|(name, _, _)| *name == stem)
        .map(|(_, flavour, label)| (*flavour, *label))
}

/// An emulator the player added by hand: a program and the arguments it
/// takes, where `{rom}` stands for the game file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEmulator {
    pub id: String,
    pub name: String,
    pub program: PathBuf,
    #[serde(default = "default_custom_arguments")]
    pub arguments: String,
}

pub fn default_custom_arguments() -> String {
    "\"{rom}\"".into()
}

/// What the player chose for one card. Absent fields mean "as Orivo sees fit".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameChoice {
    /// `None` is automatic; otherwise one of [`EmulatorChoice::id`].
    pub emulator: Option<String>,
    /// The game file, when the card's own program is not it.
    pub rom: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub switch_emulator: SwitchEmulator,
    /// Where each managed emulator's program is: one Orivo installed, or one
    /// the player pointed at.
    pub programs: BTreeMap<Managed, PathBuf>,
    /// The release Orivo installed, for the ones it installed itself.
    pub versions: BTreeMap<Managed, String>,
    pub custom: Vec<CustomEmulator>,
    pub games: BTreeMap<String, GameChoice>,
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)?;
        let staged = path.with_extension("json.tmp");
        fs::write(&staged, bytes)?;
        fs::rename(staged, path)
    }

    /// A managed emulator's program, if it is still on disk.
    pub fn program(&self, managed: Managed) -> Option<&Path> {
        self.programs
            .get(&managed)
            .map(PathBuf::as_path)
            .filter(|path| path.exists())
    }

    pub fn custom(&self, id: &str) -> Option<&CustomEmulator> {
        self.custom.iter().find(|custom| custom.id == id)
    }
}

/// What a card can be told to start with, as the page names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmulatorChoice {
    /// The card's own program, as before any of this.
    None,
    Managed(Managed),
    /// The emulator found beside the game.
    Bundled,
    Custom(String),
}

impl EmulatorChoice {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "none" => Some(Self::None),
            "bundled" => Some(Self::Bundled),
            _ => {
                if let Some(custom) = id.strip_prefix("custom:") {
                    return (!custom.is_empty()).then(|| Self::Custom(custom.into()));
                }
                Managed::from_id(id).map(Self::Managed)
            }
        }
    }

    pub fn id(&self) -> String {
        match self {
            Self::None => "none".into(),
            Self::Bundled => "bundled".into(),
            Self::Managed(managed) => managed.id().into(),
            Self::Custom(id) => format!("custom:{id}"),
        }
    }
}

/// A program to start and how, ready for the launcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub arguments: Vec<String>,
    pub working_directory: Option<PathBuf>,
    /// The emulator's name, for the launch status line.
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Not a game for an emulator: the card starts as it always has.
    NotEmulated,
    Plan(LaunchPlan),
    /// It is one, and something is missing. The message says what.
    Missing(String),
}

/// The cards this applies to: a local file started directly.
pub fn applies_to(game: &Game) -> bool {
    game.source == GameSource::Local
        && matches!(game.launch_target, LaunchTarget::Direct)
        && game.executable_path.is_some()
}

/// The game file for a card: the one the player picked, the card's own file
/// when it is a game file, or the only game beside an emulator the card starts.
pub fn rom_for(settings: &Settings, game: &Game) -> Option<PathBuf> {
    rom_for_host(settings, game, cfg!(windows), cfg!(target_os = "macos"))
}

fn rom_for_host(
    settings: &Settings,
    game: &Game,
    is_windows: bool,
    is_macos: bool,
) -> Option<PathBuf> {
    if let Some(rom) = settings
        .games
        .get(&game.id)
        .and_then(|choice| choice.rom.clone())
        .filter(|rom| rom.is_file())
    {
        return Some(rom);
    }
    let program = game.executable_path.as_deref()?;
    if system_of(program).is_some() {
        return Some(program.to_path_buf());
    }
    if bundled_flavour_for_host(program, is_windows, is_macos).is_some() {
        return only_game_beside(program);
    }
    None
}

/// The single Switch game in an emulator's folder or its `games` folder. Two
/// or more is a choice Orivo does not make for the player.
fn only_game_beside(program: &Path) -> Option<PathBuf> {
    let folder = program.parent()?;
    let mut found = Vec::new();
    for directory in [folder.to_path_buf(), folder.join("games")] {
        let Ok(entries) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && system_of(&path) == Some(System::Switch) {
                found.push(path);
            }
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

/// An emulator a repack put beside the game: in the game's folder or up to
/// [`BUNDLED_DEPTH`] folders above it. Only emulators runnable on this host
/// OS are returned — a repack's Windows `yuzu.exe` cannot run natively on macOS.
pub fn bundled_near(file: &Path) -> Option<(PathBuf, &'static str)> {
    bundled_program_near_for_host(file, cfg!(windows), cfg!(target_os = "macos"))
        .map(|(path, _, label)| (path, label))
}

fn bundled_program_near_for_host(
    file: &Path,
    is_windows: bool,
    is_macos: bool,
) -> Option<(PathBuf, Flavour, &'static str)> {
    let mut directory = file.parent();
    for _ in 0..=BUNDLED_DEPTH {
        let folder = directory?;
        // A drive's root is everybody's folder, not the game's.
        if folder.parent().is_none() {
            return None;
        }
        let names: Vec<(String, PathBuf)> = fs::read_dir(folder)
            .ok()?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file() || (is_macos && extension_of(path) == "app"))
            .filter_map(|path| {
                let name = path.file_name()?.to_str()?.to_ascii_lowercase();
                Some((name, path))
            })
            .collect();
        for (stem, flavour, label) in BUNDLED {
            let wanted: Vec<String> = if is_windows {
                vec![format!("{stem}.exe")]
            } else if is_macos {
                vec![format!("{stem}.app"), (*stem).to_string()]
            } else {
                vec![(*stem).to_string(), format!("{stem}.appimage")]
            };
            if let Some((_, path)) = names.iter().find(|(name, _)| wanted.contains(name)) {
                return Some((path.clone(), *flavour, label));
            }
        }
        directory = folder.parent();
    }
    None
}

/// Which emulator starts a card, and how. Reads the disk (is the program
/// there, what sits beside the game) but changes nothing.
pub fn resolve(settings: &Settings, game: &Game) -> Resolution {
    resolve_for_host(settings, game, cfg!(windows), cfg!(target_os = "macos"))
}

fn resolve_for_host(
    settings: &Settings,
    game: &Game,
    is_windows: bool,
    is_macos: bool,
) -> Resolution {
    if !applies_to(game) {
        return Resolution::NotEmulated;
    }
    let Some(own_program) = game.executable_path.as_deref() else {
        return Resolution::NotEmulated;
    };
    let choice = settings
        .games
        .get(&game.id)
        .and_then(|choice| choice.emulator.as_deref())
        .and_then(EmulatorChoice::parse);
    if choice == Some(EmulatorChoice::None) {
        return Resolution::NotEmulated;
    }
    let rom = rom_for_host(settings, game, is_windows, is_macos);

    let emulator = match &choice {
        Some(EmulatorChoice::Managed(managed)) => match settings.program(*managed) {
            Some(program) => Emulator::new(program, managed.flavour(), managed.label()),
            None => return Resolution::Missing(missing_managed(*managed)),
        },
        Some(EmulatorChoice::Custom(id)) => match settings.custom(id) {
            Some(custom) if custom.program.exists() => Emulator::custom(custom),
            Some(custom) => {
                return Resolution::Missing(format!(
                    "{} is no longer where it was. Find it again in Settings › Plugins › Custom emulator.",
                    custom.name
                ));
            }
            None => {
                return Resolution::Missing(
                    "That emulator was removed. Choose another one on the game's page.".into(),
                );
            }
        },
        Some(EmulatorChoice::Bundled) => {
            let near = rom.as_deref().unwrap_or(own_program);
            match bundled_flavour_for_host(own_program, is_windows, is_macos)
                .map(|(flavour, label)| (own_program.to_path_buf(), flavour, label))
                .or_else(|| bundled_program_near_for_host(near, is_windows, is_macos))
            {
                Some((program, flavour, label)) => Emulator::new(&program, flavour, label),
                None => {
                    return Resolution::Missing(
                        "No emulator was found beside this game. Choose another one on the game's page."
                            .into(),
                    );
                }
            }
        }
        Some(EmulatorChoice::None) => return Resolution::NotEmulated,
        None => {
            // A card that starts an emulator keeps it: what changes is that
            // the game it sits beside is now booted straight away.
            if let Some((flavour, label)) =
                bundled_flavour_for_host(own_program, is_windows, is_macos)
            {
                if rom.is_none() {
                    return Resolution::NotEmulated;
                }
                Emulator::new(own_program, flavour, label)
            } else {
                let Some(rom) = rom.as_deref() else {
                    return Resolution::NotEmulated;
                };
                match system_of(rom) {
                    None => return Resolution::NotEmulated,
                    Some(System::Switch) => {
                        if let Some((program, flavour, label)) =
                            bundled_program_near_for_host(rom, is_windows, is_macos)
                        {
                            Emulator::new(&program, flavour, label)
                        } else {
                            let managed = settings.switch_emulator.managed();
                            match settings.program(managed) {
                                Some(program) => {
                                    Emulator::new(program, managed.flavour(), managed.label())
                                }
                                None => return Resolution::Missing(missing_managed(managed)),
                            }
                        }
                    }
                    Some(System::Dolphin) => match settings.program(Managed::Dolphin) {
                        Some(program) => {
                            Emulator::new(program, Flavour::Dolphin, Managed::Dolphin.label())
                        }
                        None if SHARED_EXTENSIONS.contains(&extension_of(rom).as_str()) => {
                            return Resolution::NotEmulated;
                        }
                        None => return Resolution::Missing(missing_managed(Managed::Dolphin)),
                    },
                }
            }
        }
    };

    let Some(rom) = rom else {
        return Resolution::Missing(
            "Choose this game's file on its page so the emulator knows what to start.".into(),
        );
    };
    Resolution::Plan(emulator.plan(&rom))
}

fn missing_managed(managed: Managed) -> String {
    let plugin = match managed.system() {
        System::Switch => "Switch",
        System::Dolphin => "Dolphin",
    };
    format!(
        "{} isn't installed. Install it or find it in Settings › Plugins › {plugin}.",
        managed.label()
    )
}

enum Arguments {
    Flavour(Flavour),
    Template(String),
}

struct Emulator {
    program: PathBuf,
    arguments: Arguments,
    label: String,
}

impl Emulator {
    fn new(program: &Path, flavour: Flavour, label: &str) -> Self {
        Self {
            program: program.to_path_buf(),
            arguments: Arguments::Flavour(flavour),
            label: label.into(),
        }
    }

    fn custom(custom: &CustomEmulator) -> Self {
        Self {
            program: custom.program.clone(),
            arguments: Arguments::Template(custom.arguments.clone()),
            label: custom.name.clone(),
        }
    }

    fn plan(self, rom: &Path) -> LaunchPlan {
        let rom_text = rom.to_string_lossy().into_owned();
        let arguments = match &self.arguments {
            // Booted straight into the game, covering the screen, as a
            // console would: `-f -g` is yuzu's, kept by every fork.
            Arguments::Flavour(Flavour::Yuzu) => vec!["-f".into(), "-g".into(), rom_text],
            Arguments::Flavour(Flavour::Ryujinx) => vec!["--fullscreen".into(), rom_text],
            // `-b` closes Dolphin with the game, so Orivo comes back.
            Arguments::Flavour(Flavour::Dolphin) => vec!["-b".into(), "-e".into(), rom_text],
            Arguments::Template(template) => expand_template(template, &rom_text),
        };
        let program = runnable_program(&self.program);
        LaunchPlan {
            working_directory: program.parent().map(Path::to_path_buf),
            program,
            arguments,
            label: self.label,
        }
    }
}

/// A macOS app is started through the program inside it.
fn runnable_program(program: &Path) -> PathBuf {
    if extension_of(program) != "app" {
        return program.to_path_buf();
    }
    let binaries = program.join("Contents").join("MacOS");
    let stem = program.file_stem().map(|stem| stem.to_os_string());
    if let Some(stem) = stem {
        let named = binaries.join(&stem);
        if named.is_file() {
            return named;
        }
    }
    fs::read_dir(&binaries)
        .ok()
        .and_then(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| program.to_path_buf())
}

/// A custom emulator's arguments as a list. Words are split on spaces, a pair
/// of double quotes keeps spaces in one word, and `{rom}` is the game file. No
/// shell ever reads them. Without `{rom}`, the game goes last.
pub fn expand_template(template: &str, rom: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut quoted = false;
    for character in template.chars() {
        match character {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            character if character.is_whitespace() && !quoted => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            character => {
                word.push(character);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(word);
    }
    let mentions_rom = words.iter().any(|word| word.contains("{rom}"));
    let mut arguments: Vec<String> = words
        .into_iter()
        .map(|word| word.replace("{rom}", rom))
        .collect();
    if !mentions_rom {
        arguments.push(rom.into());
    }
    arguments
}

/// Whether a card is one the page offers an emulator choice for: a game file,
/// an emulator, or any local file once the player has added an emulator.
pub fn offers_choice(settings: &Settings, game: &Game) -> bool {
    if !applies_to(game) {
        return false;
    }
    let Some(program) = game.executable_path.as_deref() else {
        return false;
    };
    system_of(program).is_some()
        || bundled_flavour(program).is_some()
        || !settings.custom.is_empty()
        || settings.games.contains_key(&game.id)
}

/// Picks the release file for this machine from a GitHub release's assets.
pub fn github_asset<'a>(managed: Managed, names: &[&'a str], os: &str, arch: &str) -> Option<&'a str> {
    let wanted: &[&dyn Fn(&str) -> bool] = match (managed, os, arch) {
        (Managed::Lichii, "windows", _) => &[&|name| name == "lichii-windows-x86_64.zip"],
        (Managed::Lichii, "macos", _) => &[&|name| name == "lichii-macos-arm64.zip"],
        (Managed::Lichii, "linux", "aarch64") => &[&|name| name == "lichii-linux-aarch64.AppImage"],
        (Managed::Lichii, "linux", _) => &[&|name| name == "lichii-linux-x86_64.AppImage"],
        (Managed::Fritchii, "windows", _) => &[&|name| name.ends_with("-Windows-x64.zip")],
        (Managed::Fritchii, "linux", "x86_64") => {
            &[&|name| name.ends_with("-Linux-x86_64.AppImage")]
        }
        _ => &[],
    };
    wanted
        .iter()
        .find_map(|matches| names.iter().copied().find(|name| matches(name)))
}

/// Picks Dolphin's file for this machine from its update feed's artifacts,
/// which name each one by the system it is for.
pub fn dolphin_artifact<'a>(systems: &[(&'a str, &'a str)], os: &str, arch: &str) -> Option<&'a str> {
    let system = match (os, arch) {
        ("windows", "aarch64") => "Windows arm64",
        ("windows", _) => "Windows x64",
        ("macos", _) => "macOS (ARM/Intel Universal)",
        ("linux", "aarch64") => "Linux arm64 (AppImage)",
        ("linux", _) => "Linux x64 (AppImage)",
        _ => return None,
    };
    systems
        .iter()
        .find(|(name, _)| *name == system)
        .map(|(_, url)| *url)
}

/// Finds an installed program in what an archive unpacked to.
pub fn find_program(root: &Path, managed: Managed) -> Option<PathBuf> {
    fn walk(directory: &Path, names: &[&str], depth: usize) -> Option<PathBuf> {
        let mut folders = Vec::new();
        for entry in fs::read_dir(directory).ok()?.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if names.iter().any(|wanted| wanted.eq_ignore_ascii_case(&name)) {
                return Some(path);
            }
            if path.is_dir() && extension_of(&path) != "app" {
                folders.push(path);
            }
        }
        if depth == 0 {
            return None;
        }
        folders.sort();
        folders
            .iter()
            .find_map(|folder| walk(folder, names, depth - 1))
    }
    let names = managed.program_names();
    walk(root, names, 3).or_else(|| {
        // An AppImage keeps its release name: it is the only program there.
        fs::read_dir(root).ok()?.flatten().map(|entry| entry.path()).find(|path| {
            extension_of(path) == "appimage"
        })
    })
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "orivo-emulators-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn touch(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"x").unwrap();
            path
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn card(id: &str, program: &Path) -> Game {
        let mut game = Game::from_executable(program).unwrap();
        game.id = id.into();
        game
    }

    fn plan(resolution: Resolution) -> LaunchPlan {
        match resolution {
            Resolution::Plan(plan) => plan,
            other => panic!("expected a launch plan, got {other:?}"),
        }
    }

    #[test]
    fn a_card_on_an_emulator_boots_the_only_game_beside_it() {
        // Mario Kart World: the card starts lichii.exe, the game is in games/.
        let root = Root::new("mkw");
        let program = root.touch("Mario Kart World/lichii.exe");
        let rom = root.touch("Mario Kart World/games/MKW.nup");
        let plan = plan(resolve_for_host(&Settings::default(), &card("mkw", &program), true, false));
        assert_eq!(plan.program, program);
        assert_eq!(plan.arguments, vec!["-f".to_string(), "-g".into(), rom.to_string_lossy().into()]);
        assert_eq!(plan.label, "Lichii");
        assert_eq!(plan.working_directory.as_deref(), program.parent());
    }

    #[test]
    fn an_emulator_with_two_games_beside_it_is_left_to_the_player() {
        let root = Root::new("two");
        let program = root.touch("Pack/eden.exe");
        root.touch("Pack/games/one.nsp");
        root.touch("Pack/games/two.xci");
        assert_eq!(
            resolve_for_host(&Settings::default(), &card("pack", &program), true, false),
            Resolution::NotEmulated
        );
    }

    #[test]
    fn a_game_file_goes_to_the_emulator_its_repack_ships_with() {
        // Super Mario Galaxy: data/games/SMG1.nsp, sudachi.exe two folders up.
        let root = Root::new("smg");
        let sudachi = root.touch("Galaxy/sudachi.exe");
        root.touch("Galaxy/emu/Ryujinx.exe");
        let rom = root.touch("Galaxy/data/games/SMG1.nsp");
        let plan = plan(resolve_for_host(&Settings::default(), &card("smg1", &rom), true, false));
        assert_eq!(plan.program, sudachi);
        assert_eq!(plan.label, "Sudachi");
        assert_eq!(plan.arguments.last().unwrap(), &rom.to_string_lossy().into_owned());
    }

    #[test]
    fn fritchii_wins_over_the_lichii_starter_its_package_carries() {
        // Ocarina of Time: fritchii.exe and its tiny lichii.exe side by side.
        let root = Root::new("oot");
        root.touch("Ocarina/lichii.exe");
        let fritchii = root.touch("Ocarina/fritchii.exe");
        let rom = root.touch("Ocarina/games/0400486024dec000_v131072.nup");
        let plan = plan(resolve_for_host(&Settings::default(), &card("oot", &rom), true, false));
        assert_eq!(plan.program, fritchii);
        assert_eq!(plan.label, "Fritchii");
    }

    #[test]
    fn macos_ignores_bundled_windows_exe_emulators_and_uses_managed_switch_emulator() {
        let root = Root::new("macos-repack");
        root.touch("MarioWonder/yuzu.exe");
        let rom = root.touch("MarioWonder/SMBW.nsp");
        let game = card("wonder", &rom);

        assert_eq!(bundled_program_near_for_host(&rom, false, true), None);

        // Without Lichii installed, macOS asks for Lichii rather than trying to
        // execute yuzu.exe natively (which fails with Exec format error).
        let mut settings = Settings::default();
        assert!(matches!(
            resolve_for_host(&settings, &game, false, true),
            Resolution::Missing(message) if message.contains("Lichii")
        ));

        // Explicit "bundled" choice also refuses a Windows .exe on macOS.
        settings.games.insert(
            "wonder".into(),
            GameChoice { emulator: Some("bundled".into()), rom: None },
        );
        assert!(matches!(
            resolve_for_host(&settings, &game, false, true),
            Resolution::Missing(message) if message.contains("No emulator was found")
        ));

        // Once Lichii is installed, auto mode launches the NSP through it.
        let lichii_bin = root.touch("Emus/Lichii.app/Contents/MacOS/Lichii");
        let lichii_app = lichii_bin.parent().unwrap().parent().unwrap().parent().unwrap().to_path_buf();
        settings.games.clear();
        settings.programs.insert(Managed::Lichii, lichii_app);
        let plan = plan(resolve_for_host(&settings, &game, false, true));
        assert_eq!(plan.program, lichii_bin);
        assert_eq!(plan.label, "Lichii");
    }

    #[test]
    fn a_loose_switch_game_goes_to_the_switch_plugins_choice() {
        let root = Root::new("loose");
        let rom = root.touch("Roms/Odyssey.xci");
        let lichii = root.touch("Emus/lichii/lichii.exe");
        let fritchii = root.touch("Emus/fritchii/fritchii.exe");
        let game = card("odyssey", &rom);

        let mut settings = Settings::default();
        assert!(matches!(resolve(&settings, &game), Resolution::Missing(message) if message.contains("Lichii")));

        settings.programs.insert(Managed::Lichii, lichii.clone());
        settings.programs.insert(Managed::Fritchii, fritchii.clone());
        assert_eq!(plan(resolve(&settings, &game)).program, lichii);
        settings.switch_emulator = SwitchEmulator::Fritchii;
        assert_eq!(plan(resolve(&settings, &game)).program, fritchii);
    }

    #[test]
    fn the_players_choice_for_a_card_beats_the_bundled_emulator() {
        let root = Root::new("choice");
        root.touch("Ocarina/fritchii.exe");
        let rom = root.touch("Ocarina/games/oot.nup");
        let lichii = root.touch("Emus/lichii.exe");
        let mut settings = Settings::default();
        settings.programs.insert(Managed::Lichii, lichii.clone());
        settings.games.insert(
            "oot".into(),
            GameChoice { emulator: Some("lichii".into()), rom: None },
        );
        assert_eq!(plan(resolve(&settings, &card("oot", &rom))).program, lichii);

        settings.games.insert("oot".into(), GameChoice { emulator: Some("none".into()), rom: None });
        assert_eq!(resolve(&settings, &card("oot", &rom)), Resolution::NotEmulated);
    }

    #[test]
    fn dolphin_boots_a_wii_image_and_closes_with_it() {
        let root = Root::new("dolphin");
        let rom = root.touch("Wii/Mario Kart Wii.rvz");
        let game = card("mkwii", &rom);
        let mut settings = Settings::default();
        assert!(matches!(resolve(&settings, &game), Resolution::Missing(message) if message.contains("Dolphin")));
        let dolphin = root.touch("Dolphin-x64/Dolphin.exe");
        settings.programs.insert(Managed::Dolphin, dolphin.clone());
        let plan = plan(resolve(&settings, &game));
        assert_eq!(plan.program, dolphin);
        assert_eq!(plan.arguments[..2], ["-b".to_string(), "-e".into()]);
    }

    #[test]
    fn an_iso_opens_as_before_until_dolphin_is_there() {
        let root = Root::new("iso");
        let rom = root.touch("Games/Some PC game.iso");
        assert_eq!(resolve(&Settings::default(), &card("iso", &rom)), Resolution::NotEmulated);
    }

    #[test]
    fn a_custom_emulator_gets_its_own_arguments_with_the_game_in_place() {
        let root = Root::new("custom");
        let program = root.touch("Emus/pcsx2/pcsx2-qt.exe");
        let rom = root.touch("PS2/God of War.iso");
        let mut settings = Settings::default();
        settings.custom.push(CustomEmulator {
            id: "pcsx2".into(),
            name: "PCSX2".into(),
            program: program.clone(),
            arguments: "-fullscreen -- \"{rom}\"".into(),
        });
        settings.games.insert(
            "gow".into(),
            GameChoice { emulator: Some("custom:pcsx2".into()), rom: None },
        );
        let plan = plan(resolve(&settings, &card("gow", &rom)));
        assert_eq!(plan.program, program);
        assert_eq!(plan.label, "PCSX2");
        assert_eq!(
            plan.arguments,
            vec!["-fullscreen".to_string(), "--".into(), rom.to_string_lossy().into()]
        );
    }

    #[test]
    fn a_chosen_emulator_without_a_game_file_says_so() {
        let root = Root::new("nofile");
        let program = root.touch("Tools/thing.exe");
        let custom = root.touch("Emus/emu.exe");
        let mut settings = Settings::default();
        settings.custom.push(CustomEmulator {
            id: "e".into(),
            name: "Emu".into(),
            program: custom,
            arguments: default_custom_arguments(),
        });
        settings.games.insert("t".into(), GameChoice { emulator: Some("custom:e".into()), rom: None });
        assert!(matches!(resolve(&settings, &card("t", &program)), Resolution::Missing(message) if message.contains("file")));
    }

    #[test]
    fn a_picked_game_file_is_used_over_what_is_guessed() {
        let root = Root::new("picked");
        let program = root.touch("Pack/eden.exe");
        root.touch("Pack/games/one.nsp");
        let two = root.touch("Pack/games/two.nsp");
        let mut settings = Settings::default();
        settings.games.insert("p".into(), GameChoice { emulator: None, rom: Some(two.clone()) });
        assert_eq!(
            plan(resolve_for_host(&settings, &card("p", &program), true, false))
                .arguments
                .last()
                .unwrap(),
            &two.to_string_lossy().into_owned()
        );
    }

    #[test]
    fn a_plain_game_is_left_alone() {
        let root = Root::new("plain");
        let program = root.touch("Celeste/Celeste.exe");
        let game = card("celeste", &program);
        assert_eq!(resolve(&Settings::default(), &game), Resolution::NotEmulated);
        assert!(!offers_choice(&Settings::default(), &game));
    }

    #[test]
    fn templates_split_like_a_command_line_and_never_reach_a_shell() {
        assert_eq!(expand_template("\"{rom}\"", "C:\\a b\\g.iso"), vec!["C:\\a b\\g.iso"]);
        assert_eq!(expand_template("-L \"cores/x.dll\"", "g"), vec!["-L", "cores/x.dll", "g"]);
        assert_eq!(expand_template("--rom={rom}", "g"), vec!["--rom=g"]);
        assert_eq!(expand_template("a & del x", "g"), vec!["a", "&", "del", "x", "g"]);
        assert_eq!(expand_template("", "g"), vec!["g"]);
    }

    #[test]
    fn release_files_are_picked_for_this_machine() {
        let lichii = [
            "lichii-linux-x86_64.AppImage",
            "lichii-macos-arm64.zip",
            "lichii-windows-x86_64-pgo.zip",
            "lichii-windows-x86_64.zip",
        ];
        assert_eq!(github_asset(Managed::Lichii, &lichii, "windows", "x86_64"), Some("lichii-windows-x86_64.zip"));
        assert_eq!(github_asset(Managed::Lichii, &lichii, "macos", "aarch64"), Some("lichii-macos-arm64.zip"));
        let fritchii = ["Fritchii-v6.5-debug-symbols-not-needed-to-play.zip", "Fritchii-v6.5-Windows-x64.zip"];
        assert_eq!(github_asset(Managed::Fritchii, &fritchii, "windows", "x86_64"), Some("Fritchii-v6.5-Windows-x64.zip"));
        assert_eq!(github_asset(Managed::Fritchii, &fritchii, "macos", "aarch64"), None);
        let dolphin = [
            ("macOS (ARM/Intel Universal)", "mac.dmg"),
            ("Windows arm64", "arm.7z"),
            ("Windows x64", "x64.7z"),
        ];
        assert_eq!(dolphin_artifact(&dolphin, "windows", "x86_64"), Some("x64.7z"));
        assert_eq!(dolphin_artifact(&dolphin, "macos", "aarch64"), Some("mac.dmg"));
    }

    #[test]
    fn an_unpacked_install_is_found_in_its_folder() {
        let root = Root::new("find");
        let dolphin = root.touch("Dolphin-x64/Dolphin.exe");
        root.touch("Dolphin-x64/Updater.exe");
        assert_eq!(find_program(&root.0, Managed::Dolphin), Some(dolphin));
        let fritchii = Root::new("find-fritchii");
        let program = fritchii.touch("Fritchii-v6.5/fritchii.exe");
        fritchii.touch("Fritchii-v6.5/lichii.exe");
        assert_eq!(find_program(&fritchii.0, Managed::Fritchii), Some(program));
    }

    #[test]
    fn choices_read_back_as_they_were_written() {
        for id in ["none", "bundled", "lichii", "fritchii", "dolphin", "custom:abc"] {
            assert_eq!(EmulatorChoice::parse(id).unwrap().id(), id);
        }
        assert_eq!(EmulatorChoice::parse("custom:"), None);
        assert_eq!(EmulatorChoice::parse("rm -rf"), None);
    }

    #[test]
    fn settings_survive_a_save_and_a_missing_file() {
        let root = Root::new("settings");
        let path = root.0.join(SETTINGS_FILE);
        assert_eq!(Settings::load(&path), Settings::default());
        let mut settings = Settings::default();
        settings.switch_emulator = SwitchEmulator::Fritchii;
        settings.programs.insert(Managed::Dolphin, root.0.join("Dolphin.exe"));
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }
}
