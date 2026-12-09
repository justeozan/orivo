//! Game compatibility lookup backed by AppleGamingWiki (macOS), ProtonDB
//! (Linux), Switch emulator catalogs (nxnative, Ryujinx/Ryubing, Citron), and
//! the remembered host machine profile.
//!
//! Two host-owned files live under `app_data_dir`:
//! * `machine-profile.json` remembers the computer Orivo is running on (OS,
//!   architecture, chip, RAM, OS version) so every compatibility verdict is
//!   judged for this machine and kept across sessions.
//! * `compatibility-cache.json` is a derived, rebuildable cache of raw wiki,
//!   ProtonDB, and Switch emulator facts. Deleting it loses nothing; verdicts
//!   are always re-evaluated against the remembered machine profile when read.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

pub const COMPATIBILITY_CACHE_FILE: &str = "compatibility-cache.json";
const MACHINE_PROFILE_FILE: &str = "machine-profile.json";
const MACHINE_PROFILE_SCHEMA_VERSION: u32 = 1;
const COMPATIBILITY_CACHE_SCHEMA_VERSION: u32 = 3;

const RYUBING_COMPAT_CSV_URL: &str =
    "https://git.ryujinx.app/projects/Ryubing/raw/branch/master/docs/compatibility.csv";
const NXNATIVE_COMPAT_JSON_URL: &str =
    "https://raw.githubusercontent.com/heyflorin/nx-game-list/main/data/data.json";
const CITRON_COMPAT_JSON_URL: &str =
    "https://raw.githubusercontent.com/citron-neo/Citron-Compatability/main/compatibility_list.json";

/// Wiki ratings change rarely; a week avoids hammering AppleGamingWiki while
/// still picking up new macOS ports and CrossOver updates.
const FOUND_CACHE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// A missing page might be created for a new release; recheck after a day.
const MISSING_CACHE_TTL_MS: u64 = 24 * 60 * 60 * 1000;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_BATCH_TITLES: usize = 25;
const MAX_LOOKUP_GAMES: usize = 100;
const USER_AGENT: &str = "Orivo/0.4 (+https://orivo.io)";

// ---------------------------------------------------------------------------
// Host machine profile — detected once, persisted in `machine-profile.json`.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostOs {
    Macos,
    Windows,
    Linux,
    Ios,
    Android,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostMachineProfile {
    pub os: HostOs,
    pub arch: String,
    pub apple_silicon: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_gb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MachineProfileDocument {
    schema_version: u32,
    profile: HostMachineProfile,
    updated_at_epoch_ms: u64,
}

/// Returns the remembered profile for this computer, persisting it to
/// `machine-profile.json` when first seen or when the hardware changes.
pub fn remembered_machine(app_data_dir: &Path) -> HostMachineProfile {
    static DETECTED: OnceLock<HostMachineProfile> = OnceLock::new();
    let detected = DETECTED.get_or_init(detect_host_machine).clone();
    persist_machine_if_changed(app_data_dir, &detected);
    detected
}

fn persist_machine_if_changed(app_data_dir: &Path, detected: &HostMachineProfile) {
    let path = app_data_dir.join(MACHINE_PROFILE_FILE);
    if let Ok(bytes) = fs::read(&path)
        && let Ok(doc) = serde_json::from_slice::<MachineProfileDocument>(&bytes)
        && doc.schema_version == MACHINE_PROFILE_SCHEMA_VERSION
        && doc.profile == *detected
    {
        return;
    }
    let document = MachineProfileDocument {
        schema_version: MACHINE_PROFILE_SCHEMA_VERSION,
        profile: detected.clone(),
        updated_at_epoch_ms: now_epoch_ms(),
    };
    let _ = write_json_atomically(&path, &document);
}

pub fn detect_host_machine() -> HostMachineProfile {
    let os = current_host_os();
    #[cfg(target_os = "macos")]
    {
        let apple_silicon = sysctl_i64(b"hw.optional.arm64\0").is_some_and(|v| v == 1);
        let arch = if apple_silicon {
            "arm64".to_string()
        } else {
            std::env::consts::ARCH.to_string()
        };
        let chip = sysctl_string(b"machdep.cpu.brand_string\0");
        let chip_family = chip.as_deref().and_then(extract_chip_family);
        let memory_gb = sysctl_u64(b"hw.memsize\0").map(bytes_to_gb);
        let os_version = sysctl_string(b"kern.osproductversion\0");
        let model = sysctl_string(b"hw.model\0");
        let label = format_machine_label(os, apple_silicon, chip.as_deref(), memory_gb);
        HostMachineProfile {
            os,
            arch,
            apple_silicon,
            chip,
            chip_family,
            memory_gb,
            os_version,
            model,
            label,
        }
    }
    #[cfg(target_os = "linux")]
    {
        let arch = std::env::consts::ARCH.to_string();
        let chip = read_linux_cpu_model();
        let chip_family = chip.as_deref().and_then(extract_chip_family);
        let memory_gb = read_linux_memory_gb();
        let os_version = read_linux_os_version();
        let label = format_machine_label(os, false, chip.as_deref(), memory_gb);
        HostMachineProfile {
            os,
            arch,
            apple_silicon: false,
            chip,
            chip_family,
            memory_gb,
            os_version,
            model: None,
            label,
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let arch = std::env::consts::ARCH.to_string();
        let chip = std::env::var("PROCESSOR_IDENTIFIER")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let chip_family = chip.as_deref().and_then(extract_chip_family);
        let label = format_machine_label(os, false, chip.as_deref(), None);
        HostMachineProfile {
            os,
            arch,
            apple_silicon: false,
            chip,
            chip_family,
            memory_gb: None,
            os_version: None,
            model: None,
            label,
        }
    }
}

fn current_host_os() -> HostOs {
    match std::env::consts::OS {
        "macos" => HostOs::Macos,
        "windows" => HostOs::Windows,
        "linux" => HostOs::Linux,
        "ios" => HostOs::Ios,
        "android" => HostOs::Android,
        _ => HostOs::Other,
    }
}

#[cfg(target_os = "macos")]
fn sysctl_i64(name: &[u8]) -> Option<i64> {
    let mut value: i64 = 0;
    let mut size = std::mem::size_of::<i64>();
    // SAFETY: `name` is a static NUL-terminated ASCII sysctl key; `value`
    // receives at most `size` bytes.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr() as *const libc::c_char,
            &mut value as *mut i64 as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0).then_some(value)
}

#[cfg(target_os = "macos")]
fn sysctl_u64(name: &[u8]) -> Option<u64> {
    let mut value: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: `name` is a static NUL-terminated ASCII sysctl key; `value`
    // receives at most `size` bytes.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr() as *const libc::c_char,
            &mut value as *mut u64 as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0).then_some(value)
}

#[cfg(target_os = "macos")]
fn sysctl_string(name: &[u8]) -> Option<String> {
    let mut size: usize = 0;
    // SAFETY: First call queries required buffer size with a null output pointer.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr() as *const libc::c_char,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || size == 0 || size > 256 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: `buf` has length `size`, matching what the kernel requested.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr() as *const libc::c_char,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(size);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    let text = String::from_utf8_lossy(&buf).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(target_os = "linux")]
fn read_linux_cpu_model() -> Option<String> {
    let text = fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("model name")
            && let Some((_, value)) = rest.split_once(':')
        {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_memory_gb() -> Option<u32> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(bytes_to_gb(kb.saturating_mul(1024)));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn read_linux_os_version() -> Option<String> {
    let text = fs::read_to_string("/etc/os-release").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
            let trimmed = rest.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn bytes_to_gb(bytes: u64) -> u32 {
    let gib = (bytes as f64 / (1024.0 * 1024.0 * 1024.0)).round();
    gib.clamp(1.0, u32::MAX as f64) as u32
}

pub fn extract_chip_family(brand: &str) -> Option<String> {
    let trimmed = brand.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    for (idx, token) in tokens.iter().enumerate() {
        let lower = token.to_ascii_lowercase();
        if lower.len() >= 2
            && lower.starts_with('m')
            && lower[1..].bytes().all(|b| b.is_ascii_digit())
        {
            let generation = format!("M{}", &lower[1..]);
            if let Some(next) = tokens.get(idx + 1) {
                let tier = match next.to_ascii_lowercase().as_str() {
                    "pro" => Some("Pro"),
                    "max" => Some("Max"),
                    "ultra" => Some("Ultra"),
                    _ => None,
                };
                if let Some(tier) = tier {
                    return Some(format!("{generation} {tier}"));
                }
            }
            return Some(generation);
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("intel") {
        return Some("Intel".to_string());
    }
    if lower.contains("amd") || lower.contains("ryzen") {
        return Some("AMD".to_string());
    }
    None
}

fn format_machine_label(
    os: HostOs,
    apple_silicon: bool,
    chip: Option<&str>,
    memory_gb: Option<u32>,
) -> String {
    let base = match os {
        HostOs::Macos => {
            if let Some(family) = chip.and_then(extract_chip_family) {
                if apple_silicon {
                    format!("Apple {family}")
                } else {
                    format!("Mac {family}")
                }
            } else if apple_silicon {
                "Apple Silicon Mac".to_string()
            } else {
                "Intel Mac".to_string()
            }
        }
        HostOs::Windows => "Windows PC".to_string(),
        HostOs::Linux => "Linux".to_string(),
        HostOs::Ios => "iOS".to_string(),
        HostOs::Android => "Android".to_string(),
        HostOs::Other => "Device".to_string(),
    };
    match memory_gb {
        Some(gb) if gb > 0 => format!("{base} · {gb} GB"),
        _ => base,
    }
}

// ---------------------------------------------------------------------------
// Public compatibility contract types (mirrored in `src/contracts.ts`).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompatibilityRating {
    Perfect,
    Playable,
    Runs,
    Unplayable,
}

impl CompatibilityRating {
    fn rank(self) -> u8 {
        match self {
            Self::Perfect => 4,
            Self::Playable => 3,
            Self::Runs => 2,
            Self::Unplayable => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompatibilityMethod {
    Native,
    /// `serde`'s `kebab-case` turns `Rosetta2` into `rosetta2` without a hyphen;
    /// pin the wire spelling to match `src/contracts.ts`.
    #[serde(rename = "rosetta-2")]
    Rosetta2,
    Wine,
    Crossover,
    Parallels,
    IosApp,
    Proton,
    Nxnative,
    Ryujinx,
    Citron,
}

impl CompatibilityMethod {
    /// Preference rank when two methods share the same compatibility rating.
    /// Native needs no layer; Rosetta 2 is transparent; Wine is built into
    /// Orivo; among Switch runners nxnative (native Metal on Apple Silicon)
    /// comes before Ryujinx (official Orivo runner) and Citron.
    fn preference(self) -> u8 {
        match self {
            Self::Native => 10,
            Self::Rosetta2 => 9,
            Self::Proton => 8,
            Self::Wine => 7,
            Self::Crossover => 6,
            Self::Parallels => 5,
            Self::IosApp => 4,
            Self::Nxnative => 3,
            Self::Ryujinx => 2,
            Self::Citron => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CompatibilitySource {
    AppleGamingWiki,
    Protondb,
    SwitchEmulators,
    Platform,
}

impl CompatibilitySource {
    fn label(self) -> &'static str {
        match self {
            Self::AppleGamingWiki => "AppleGamingWiki",
            Self::Protondb => "ProtonDB",
            Self::SwitchEmulators => "Switch",
            Self::Platform => "Platform",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityMethodEntry {
    pub method: CompatibilityMethod,
    pub rating: CompatibilityRating,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityDeviceReport {
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub framerate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameCompatibilityView {
    pub rating: CompatibilityRating,
    pub method: CompatibilityMethod,
    pub source: CompatibilitySource,
    pub source_label: String,
    pub machine_label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<CompatibilityMethodEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_report: Option<CompatibilityDeviceReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wiki_page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompatibilityLookupRequest {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub supported_platforms: Vec<String>,
    #[serde(default)]
    pub available_platforms: Vec<String>,
}

// ---------------------------------------------------------------------------
// Derived cache (`compatibility-cache.json`).
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedWikiEntry {
    found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wiki_page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    steam_app_id: Option<String>,
    #[serde(default)]
    methods: Vec<CompatibilityMethodEntry>,
    #[serde(default)]
    reports: Vec<CompatibilityDeviceReport>,
    fetched_at_epoch_ms: u64,
}

impl CachedWikiEntry {
    fn is_fresh(&self, now_ms: u64) -> bool {
        let ttl = if self.found {
            FOUND_CACHE_TTL_MS
        } else {
            MISSING_CACHE_TTL_MS
        };
        now_ms.saturating_sub(self.fetched_at_epoch_ms) < ttl
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedProtonEntry {
    found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tier: Option<String>,
    fetched_at_epoch_ms: u64,
}

impl CachedProtonEntry {
    fn is_fresh(&self, now_ms: u64) -> bool {
        let ttl = if self.found {
            FOUND_CACHE_TTL_MS
        } else {
            MISSING_CACHE_TTL_MS
        };
        now_ms.saturating_sub(self.fetched_at_epoch_ms) < ttl
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedSwitchRecord {
    rating: CompatibilityRating,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_id: Option<String>,
    /// Optional host OS buckets (`"mac"`, `"ios"`) when an emulator's list
    /// restricts a game to specific devices. Empty means all OSes the emulator
    /// supports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    platforms: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    framerate: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedSwitchCatalog {
    fetched_at_epoch_ms: u64,
    #[serde(default)]
    by_title: BTreeMap<String, CachedSwitchRecord>,
    #[serde(default)]
    by_title_id: BTreeMap<String, String>,
}

impl CachedSwitchCatalog {
    fn is_fresh(&self, now_ms: u64) -> bool {
        if self.fetched_at_epoch_ms == 0 {
            return false;
        }
        let ttl = if !self.by_title.is_empty() {
            FOUND_CACHE_TTL_MS
        } else {
            MISSING_CACHE_TTL_MS
        };
        now_ms.saturating_sub(self.fetched_at_epoch_ms) < ttl
    }

    fn insert_record(&mut self, title_key: String, record: CachedSwitchRecord, is_demo: bool) {
        if title_key.is_empty() {
            return;
        }
        if let Some(tid) = record.title_id.as_deref() {
            self.by_title_id
                .entry(tid.to_ascii_uppercase())
                .or_insert_with(|| title_key.clone());
        }
        match self.by_title.get(&title_key) {
            Some(existing) => {
                // Never let a demo or lower-rated variant overwrite a better entry.
                if is_demo {
                    return;
                }
                let replace = record.rating.rank() > existing.rating.rank()
                    || (record.rating.rank() == existing.rating.rank()
                        && record.framerate.is_some()
                        && existing.framerate.is_none());
                if replace {
                    self.by_title.insert(title_key, record);
                }
            }
            None => {
                self.by_title.insert(title_key, record);
            }
        }
    }

    fn lookup(&self, game_id: &str, title: &str) -> Option<&CachedSwitchRecord> {
        if let Some(tid) = extract_switch_title_id(game_id, title)
            && let Some(key) = self.by_title_id.get(&tid)
            && let Some(rec) = self.by_title.get(key)
        {
            return Some(rec);
        }
        for key in switch_lookup_title_keys(game_id, title) {
            if let Some(rec) = self.by_title.get(&key) {
                return Some(rec);
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompatibilityCacheDocument {
    schema_version: u32,
    #[serde(default)]
    apple_gaming_wiki: BTreeMap<String, CachedWikiEntry>,
    #[serde(default)]
    protondb: BTreeMap<String, CachedProtonEntry>,
    #[serde(default)]
    switch_nxnative: CachedSwitchCatalog,
    #[serde(default)]
    switch_ryujinx: CachedSwitchCatalog,
    #[serde(default)]
    switch_citron: CachedSwitchCatalog,
}

pub struct CompatibilityCache {
    path: PathBuf,
    document: CompatibilityCacheDocument,
}

impl CompatibilityCache {
    pub fn load(app_data_dir: &Path) -> Self {
        let path = app_data_dir.join(COMPATIBILITY_CACHE_FILE);
        let document = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<CompatibilityCacheDocument>(&bytes).ok())
            .filter(|doc| doc.schema_version == COMPATIBILITY_CACHE_SCHEMA_VERSION)
            .unwrap_or_else(|| CompatibilityCacheDocument {
                schema_version: COMPATIBILITY_CACHE_SCHEMA_VERSION,
                ..Default::default()
            });
        Self { path, document }
    }

    fn save(&self) -> io::Result<()> {
        write_compact_json_atomically(&self.path, &self.document)
    }

    /// Synchronous read-only evaluation used by `get_store_home`,
    /// `browse_store_games`, and `get_game_detail` so no UI read ever blocks on
    /// the network.
    pub fn evaluate_cached(
        &self,
        machine: &HostMachineProfile,
        game_id: &str,
        title: &str,
        supported_platforms: &[&str],
        available_platforms: &[&str],
    ) -> Option<GameCompatibilityView> {
        let is_switch = is_switch_game(game_id, title, available_platforms);
        let switch_primary = is_switch_primary_game(game_id, title, supported_platforms, available_platforms);

        if switch_primary
            && let Some(view) = self.evaluate_switch_emulators(machine, game_id, title)
        {
            return Some(view);
        }

        let key = normalize_title_key(title);
        let steam_id = extract_steam_app_id(game_id);
        let desktop_verdict = match machine.os {
            HostOs::Macos => {
                if let Some(entry) = self.document.apple_gaming_wiki.get(&key)
                    && entry.found
                    && let Some(view) = evaluate_wiki_entry(entry, machine)
                {
                    Some(view)
                } else {
                    platform_fallback(machine, supported_platforms)
                }
            }
            HostOs::Linux => {
                if let Some(app_id) = steam_id
                    && let Some(entry) = self.document.protondb.get(app_id)
                    && entry.found
                    && let Some(view) = evaluate_proton_entry(entry, machine, supported_platforms)
                {
                    Some(view)
                } else {
                    platform_fallback(machine, supported_platforms)
                }
            }
            HostOs::Windows => platform_fallback(machine, supported_platforms),
            _ => None,
        };

        if desktop_verdict.is_some() {
            return desktop_verdict;
        }
        if is_switch && !switch_primary {
            return self.evaluate_switch_emulators(machine, game_id, title);
        }
        None
    }

    fn evaluate_switch_emulators(
        &self,
        machine: &HostMachineProfile,
        game_id: &str,
        title: &str,
    ) -> Option<GameCompatibilityView> {
        let mut methods: Vec<CompatibilityMethodEntry> = Vec::new();
        let mut source_names: Vec<&'static str> = Vec::new();
        let mut matched_report: Option<CompatibilityDeviceReport> = None;

        // 1. nxnative (Switch Natif) — Apple Silicon Mac & iOS.
        if supports_nxnative(machine)
            && let Some(record) = self.document.switch_nxnative.lookup(game_id, title)
            && nxnative_record_matches_machine(record, machine)
        {
            methods.push(CompatibilityMethodEntry {
                method: CompatibilityMethod::Nxnative,
                rating: record.rating,
            });
            source_names.push("nxnative");
            if let Some(fps) = record.framerate.as_deref().filter(|s| !s.trim().is_empty()) {
                matched_report = Some(CompatibilityDeviceReport {
                    device: if machine.os == HostOs::Ios {
                        "iOS".to_string()
                    } else {
                        "Mac".to_string()
                    },
                    method: Some("nxnative".to_string()),
                    framerate: Some(fps.to_string()),
                    resolution: None,
                    settings: None,
                });
            }
        }

        // 2. Ryujinx (Ryubing) — macOS, Windows, Linux.
        if supports_ryujinx(machine)
            && let Some(record) = self.document.switch_ryujinx.lookup(game_id, title)
        {
            methods.push(CompatibilityMethodEntry {
                method: CompatibilityMethod::Ryujinx,
                rating: record.rating,
            });
            source_names.push("Ryubing");
        }

        // 3. Citron — Apple Silicon Mac, Windows, Linux, Android.
        if supports_citron(machine)
            && let Some(record) = self.document.switch_citron.lookup(game_id, title)
        {
            methods.push(CompatibilityMethodEntry {
                method: CompatibilityMethod::Citron,
                rating: record.rating,
            });
            source_names.push("Citron");
        }

        if methods.is_empty() {
            return None;
        }

        methods.sort_by(|a, b| {
            b.rating
                .rank()
                .cmp(&a.rating.rank())
                .then_with(|| b.method.preference().cmp(&a.method.preference()))
        });

        let best = methods[0].clone();
        let source_label = if source_names.is_empty() {
            CompatibilitySource::SwitchEmulators.label().to_string()
        } else {
            source_names.join(" · ")
        };

        Some(GameCompatibilityView {
            rating: best.rating,
            method: best.method,
            source: CompatibilitySource::SwitchEmulators,
            source_label,
            machine_label: machine.label.clone(),
            methods,
            matched_report,
            wiki_page: None,
        })
    }
}

/// Convenience helper for synchronous callers (`store.rs`, `lib.rs`) that
/// already have `app_data_dir`.
pub fn cached_compatibility_for(
    app_data_dir: &Path,
    game_id: &str,
    title: &str,
    supported_platforms: &[&str],
    available_platforms: &[&str],
) -> Option<GameCompatibilityView> {
    let machine = remembered_machine(app_data_dir);
    let cache = CompatibilityCache::load(app_data_dir);
    cache.evaluate_cached(&machine, game_id, title, supported_platforms, available_platforms)
}

fn supports_nxnative(machine: &HostMachineProfile) -> bool {
    (machine.os == HostOs::Macos && machine.apple_silicon) || machine.os == HostOs::Ios
}

fn supports_ryujinx(machine: &HostMachineProfile) -> bool {
    matches!(machine.os, HostOs::Macos | HostOs::Windows | HostOs::Linux)
}

fn supports_citron(machine: &HostMachineProfile) -> bool {
    (machine.os == HostOs::Macos && machine.apple_silicon)
        || matches!(machine.os, HostOs::Windows | HostOs::Linux | HostOs::Android)
}

fn nxnative_record_matches_machine(
    record: &CachedSwitchRecord,
    machine: &HostMachineProfile,
) -> bool {
    if record.rating == CompatibilityRating::Unplayable || record.platforms.is_empty() {
        return true;
    }
    let want = match machine.os {
        HostOs::Macos => "mac",
        HostOs::Ios => "ios",
        _ => return false,
    };
    record.platforms.iter().any(|p| p.eq_ignore_ascii_case(want))
}

fn is_switch_game(game_id: &str, title: &str, available_platforms: &[&str]) -> bool {
    available_platforms
        .iter()
        .any(|p| p.eq_ignore_ascii_case("switch"))
        || game_id.starts_with("runner:com.orivo.ryujinx:")
        || extract_switch_title_id(game_id, title).is_some()
}

fn is_switch_primary_game(
    game_id: &str,
    title: &str,
    supported_platforms: &[&str],
    available_platforms: &[&str],
) -> bool {
    if game_id.starts_with("runner:com.orivo.ryujinx:") {
        return true;
    }
    if !is_switch_game(game_id, title, available_platforms) {
        return false;
    }
    let has_pc = !supported_platforms.is_empty()
        || available_platforms
            .iter()
            .any(|p| p.eq_ignore_ascii_case("pc"));
    !has_pc
}

// ---------------------------------------------------------------------------
// Evaluation against the remembered user machine.
// ---------------------------------------------------------------------------

fn evaluate_wiki_entry(
    entry: &CachedWikiEntry,
    machine: &HostMachineProfile,
) -> Option<GameCompatibilityView> {
    let mut applicable: Vec<CompatibilityMethodEntry> = Vec::new();
    for item in &entry.methods {
        if machine.apple_silicon {
            applicable.push(item.clone());
        } else {
            // Intel Macs do not run Rosetta 2 or iOS apps. On AppleGamingWiki,
            // the `rosetta 2` row tests the game's Intel (x86_64) macOS build,
            // which runs natively on an Intel Mac.
            match item.method {
                CompatibilityMethod::IosApp => continue,
                CompatibilityMethod::Rosetta2 => applicable.push(CompatibilityMethodEntry {
                    method: CompatibilityMethod::Native,
                    rating: item.rating,
                }),
                _ => applicable.push(item.clone()),
            }
        }
    }

    // Deduplicate methods if Intel Mac mapped both Native and Rosetta2 -> Native.
    let mut best_by_method: BTreeMap<CompatibilityMethod, CompatibilityRating> = BTreeMap::new();
    for item in applicable {
        best_by_method
            .entry(item.method)
            .and_modify(|existing| {
                if item.rating.rank() > existing.rank() {
                    *existing = item.rating;
                }
            })
            .or_insert(item.rating);
    }

    let mut methods: Vec<CompatibilityMethodEntry> = best_by_method
        .into_iter()
        .map(|(method, rating)| CompatibilityMethodEntry { method, rating })
        .collect();

    methods.sort_by(|a, b| {
        b.rating
            .rank()
            .cmp(&a.rating.rank())
            .then_with(|| b.method.preference().cmp(&a.method.preference()))
    });

    let best = methods.first()?.clone();
    let matched_report = match_best_device_report(&entry.reports, machine);

    Some(GameCompatibilityView {
        rating: best.rating,
        method: best.method,
        source: CompatibilitySource::AppleGamingWiki,
        source_label: CompatibilitySource::AppleGamingWiki.label().to_string(),
        machine_label: machine.label.clone(),
        methods,
        matched_report,
        wiki_page: entry.wiki_page.clone(),
    })
}

fn evaluate_proton_entry(
    entry: &CachedProtonEntry,
    machine: &HostMachineProfile,
    supported_platforms: &[&str],
) -> Option<GameCompatibilityView> {
    if supported_platforms
        .iter()
        .any(|p| p.eq_ignore_ascii_case("linux"))
    {
        return Some(GameCompatibilityView {
            rating: CompatibilityRating::Perfect,
            method: CompatibilityMethod::Native,
            source: CompatibilitySource::Protondb,
            source_label: CompatibilitySource::Protondb.label().to_string(),
            machine_label: machine.label.clone(),
            methods: vec![CompatibilityMethodEntry {
                method: CompatibilityMethod::Native,
                rating: CompatibilityRating::Perfect,
            }],
            matched_report: None,
            wiki_page: None,
        });
    }
    let tier = entry.tier.as_deref()?.to_ascii_lowercase();
    let (rating, method) = match tier.as_str() {
        "native" => (CompatibilityRating::Perfect, CompatibilityMethod::Native),
        "platinum" => (CompatibilityRating::Perfect, CompatibilityMethod::Proton),
        "gold" | "silver" => (CompatibilityRating::Playable, CompatibilityMethod::Proton),
        "bronze" => (CompatibilityRating::Runs, CompatibilityMethod::Proton),
        "borked" => (CompatibilityRating::Unplayable, CompatibilityMethod::Proton),
        _ => return None,
    };
    Some(GameCompatibilityView {
        rating,
        method,
        source: CompatibilitySource::Protondb,
        source_label: CompatibilitySource::Protondb.label().to_string(),
        machine_label: machine.label.clone(),
        methods: vec![CompatibilityMethodEntry { method, rating }],
        matched_report: None,
        wiki_page: None,
    })
}

fn platform_fallback(
    machine: &HostMachineProfile,
    supported_platforms: &[&str],
) -> Option<GameCompatibilityView> {
    let target = match machine.os {
        HostOs::Macos => "macos",
        HostOs::Windows => "windows",
        HostOs::Linux => "linux",
        _ => return None,
    };
    if !supported_platforms
        .iter()
        .any(|platform| platform.eq_ignore_ascii_case(target))
    {
        return None;
    }
    Some(GameCompatibilityView {
        rating: CompatibilityRating::Perfect,
        method: CompatibilityMethod::Native,
        source: CompatibilitySource::Platform,
        source_label: CompatibilitySource::Platform.label().to_string(),
        machine_label: machine.label.clone(),
        methods: vec![CompatibilityMethodEntry {
            method: CompatibilityMethod::Native,
            rating: CompatibilityRating::Perfect,
        }],
        matched_report: None,
        wiki_page: None,
    })
}

fn match_best_device_report(
    reports: &[CompatibilityDeviceReport],
    machine: &HostMachineProfile,
) -> Option<CompatibilityDeviceReport> {
    let chip_family = machine
        .chip_family
        .as_deref()
        .map(str::to_ascii_lowercase);
    let chip_gen = chip_family
        .as_deref()
        .and_then(|family| family.split_whitespace().next())
        .map(str::to_string);

    let mut best: Option<(i32, &CompatibilityDeviceReport)> = None;
    for report in reports {
        if report.device.trim().is_empty() {
            continue;
        }
        let device_lower = report.device.to_ascii_lowercase();
        let mut score = 0;

        if let Some(family) = chip_family.as_deref() {
            if contains_word_phrase(&device_lower, family) {
                score += 60;
            } else if let Some(generation) = chip_gen.as_deref()
                && contains_word_phrase(&device_lower, generation)
            {
                score += 30;
            }
        }

        if let Some(ram) = machine.memory_gb {
            let gb_pattern = format!("{ram}gb");
            let gb_spaced = format!("{ram} gb");
            if device_lower.contains(&gb_pattern) || device_lower.contains(&gb_spaced) {
                score += 15;
            }
        }

        if report
            .framerate
            .as_deref()
            .is_some_and(|fps| !fps.trim().is_empty() && !fps.eq_ignore_ascii_case("unknown"))
        {
            score += 20;
        }
        if report
            .settings
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            score += 5;
        }

        if score == 0 {
            continue;
        }
        match best {
            Some((best_score, _)) if score <= best_score => {}
            _ => best = Some((score, report)),
        }
    }
    best.map(|(_, report)| report.clone())
}

fn contains_word_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
        let after = abs + needle.len();
        let after_ok = after == haystack.len()
            || !haystack[after..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric);
        if before_ok && after_ok {
            return true;
        }
        start = abs + needle.len();
    }
    false
}

// ---------------------------------------------------------------------------
// AppleGamingWiki MediaWiki parser.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedWikiPage {
    title: String,
    steam_app_id: Option<String>,
    methods: Vec<CompatibilityMethodEntry>,
    reports: Vec<CompatibilityDeviceReport>,
}

fn parse_apple_gaming_wiki_page(title: &str, wikitext: &str) -> Option<ParsedWikiPage> {
    let steam_app_id = extract_infobox_steam_appid(wikitext);
    let block = extract_template_block(wikitext, "Compatibility/macOS")?;
    let params = parse_top_level_template_params(block);

    let mut methods = Vec::new();
    let mapping: [(&str, CompatibilityMethod); 6] = [
        ("native", CompatibilityMethod::Native),
        ("rosetta 2", CompatibilityMethod::Rosetta2),
        ("crossover", CompatibilityMethod::Crossover),
        ("wine", CompatibilityMethod::Wine),
        ("parallels", CompatibilityMethod::Parallels),
        ("ios-ipados app", CompatibilityMethod::IosApp),
    ];

    for (key, method) in mapping {
        if let Some(raw) = params.get(key)
            && let Some(rating) = parse_wiki_rating(raw)
        {
            methods.push(CompatibilityMethodEntry { method, rating });
        }
    }

    if methods.is_empty() {
        return None;
    }

    let reports = extract_refdevice_reports(block);
    Some(ParsedWikiPage {
        title: title.to_string(),
        steam_app_id,
        methods,
        reports,
    })
}

fn parse_wiki_rating(raw: &str) -> Option<CompatibilityRating> {
    // Strip trailing HTML comments or refs that occasionally sit on the value line.
    let cleaned = raw
        .split("<!--")
        .next()
        .unwrap_or(raw)
        .split("<ref")
        .next()
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    match cleaned.as_str() {
        "perfect" => Some(CompatibilityRating::Perfect),
        "playable" => Some(CompatibilityRating::Playable),
        "runs" => Some(CompatibilityRating::Runs),
        "menu" | "unplayable" => Some(CompatibilityRating::Unplayable),
        _ => None,
    }
}

/// Finds the inner content of `{{TemplateName ...}}` using balanced double
/// braces so nested `{{Refdevice|...}}` templates inside notes never truncate
/// the enclosing compatibility table.
fn extract_template_block<'a>(wikitext: &'a str, template_name: &str) -> Option<&'a str> {
    let lower = wikitext.to_ascii_lowercase();
    let needle = format!("{{{{{}", template_name.to_ascii_lowercase());
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find(&needle) {
        let start = search_from + rel;
        let after_name = start + needle.len();
        let next_char = wikitext[after_name..].chars().next();
        if !matches!(next_char, Some('|' | '}' | '\n' | '\r' | ' ' | '\t')) {
            search_from = after_name;
            continue;
        }
        let bytes = wikitext.as_bytes();
        let mut i = start;
        let mut depth: usize = 0;
        while i + 1 < bytes.len() {
            if bytes[i] == b'{' && bytes[i + 1] == b'{' {
                depth += 1;
                i += 2;
            } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&wikitext[after_name..i]);
                }
                i += 2;
            } else {
                i += 1;
            }
        }
        return None;
    }
    None
}

/// Splits a MediaWiki template body on top-level `|` separators (ignoring pipes
/// inside nested `{{...}}` or `[[...]]` constructs).
fn parse_top_level_template_params(body: &str) -> HashMap<String, String> {
    let mut params = HashMap::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut brace_depth: usize = 0;
    let mut bracket_depth: usize = 0;
    let mut part_start = 0;
    let mut parts: Vec<&str> = Vec::new();

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            brace_depth += 1;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b'[' {
            bracket_depth += 1;
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b']' && bytes[i + 1] == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
            i += 2;
            continue;
        }
        if bytes[i] == b'|' && brace_depth == 0 && bracket_depth == 0 {
            parts.push(&body[part_start..i]);
            part_start = i + 1;
        }
        i += 1;
    }
    parts.push(&body[part_start..]);

    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            let key = key.trim().to_ascii_lowercase();
            if !key.is_empty() {
                params.insert(key, value.trim().to_string());
            }
        }
    }
    params
}

fn extract_infobox_steam_appid(wikitext: &str) -> Option<String> {
    let block = extract_template_block(wikitext, "Infobox game")?;
    let params = parse_top_level_template_params(block);
    params
        .get("steam appid")
        .map(|value| {
            value
                .split(|c: char| !c.is_ascii_digit())
                .find(|s| !s.is_empty())
                .unwrap_or("")
                .to_string()
        })
        .filter(|id| !id.is_empty())
}

fn extract_refdevice_reports(block: &str) -> Vec<CompatibilityDeviceReport> {
    let lower = block.to_ascii_lowercase();
    let needle = "{{refdevice";
    let mut reports = Vec::new();
    let mut search_from = 0;

    while let Some(rel) = lower[search_from..].find(needle) {
        let start = search_from + rel;
        let after = start + needle.len();
        let bytes = block.as_bytes();
        let mut i = start;
        let mut depth: usize = 0;
        let mut end = None;
        while i + 1 < bytes.len() {
            if bytes[i] == b'{' && bytes[i + 1] == b'{' {
                depth += 1;
                i += 2;
            } else if bytes[i] == b'}' && bytes[i + 1] == b'}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(i);
                    break;
                }
                i += 2;
            } else {
                i += 1;
            }
        }
        let Some(end_idx) = end else {
            break;
        };
        let params = parse_top_level_template_params(&block[after..end_idx]);
        let device = clean_report_value(params.get("device").map(String::as_str));
        if let Some(device) = device {
            reports.push(CompatibilityDeviceReport {
                device,
                method: clean_report_value(params.get("method").map(String::as_str)),
                framerate: clean_report_value(params.get("framerate").map(String::as_str)),
                resolution: clean_report_value(params.get("resolution").map(String::as_str)),
                settings: clean_report_value(params.get("settings").map(String::as_str)),
            });
        }
        search_from = end_idx + 2;
    }

    reports
}

fn clean_report_value(raw: Option<&str>) -> Option<String> {
    let text = raw?.trim();
    if text.is_empty()
        || text.eq_ignore_ascii_case("unknown")
        || text.eq_ignore_ascii_case("na")
        || text.eq_ignore_ascii_case("n/a")
    {
        return None;
    }
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!compact.is_empty()).then_some(compact)
}

// ---------------------------------------------------------------------------
// Title normalization and Steam AppID helpers.
// ---------------------------------------------------------------------------

pub fn normalize_title_key(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut prev_space = false;
    for ch in title.chars() {
        let mapped = match ch {
            '™' | '®' | '©' => continue,
            '’' | '‘' | '\'' => continue,
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ō' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ō' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'ū' | 'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ū' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => ' ',
        };
        if mapped == ' ' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn candidate_wiki_titles(title: &str) -> Vec<String> {
    let cleaned = title
        .replace(['™', '®', '©'], "")
        .replace('’', "'")
        .trim()
        .to_string();
    let mut candidates = Vec::new();
    let mut push_unique = |value: String| {
        let trimmed = value.trim();
        if trimmed.len() >= 2 && !candidates.iter().any(|c: &String| c.eq_ignore_ascii_case(trimmed)) {
            candidates.push(trimmed.to_string());
        }
    };

    if !cleaned.is_empty() {
        push_unique(cleaned.clone());
    }
    if cleaned.contains('\'') {
        push_unique(cleaned.replace('\'', "’"));
    }

    // Trailing Arabic ↔ Roman numeral variants (e.g. "Alan Wake 2" ↔ "Alan Wake II").
    let numerals: [(&str, &str); 5] = [
        (" 2", " II"),
        (" 3", " III"),
        (" 4", " IV"),
        (" 5", " V"),
        (" 6", " VI"),
    ];
    for (arabic, roman) in numerals {
        if let Some(stem) = cleaned.strip_suffix(arabic) {
            push_unique(format!("{stem}{roman}"));
        } else if let Some(stem) = cleaned.strip_suffix(roman) {
            push_unique(format!("{stem}{arabic}"));
        }
    }

    // Colon after the first word when absent (e.g. "Halo Infinite" -> "Halo: Infinite").
    if !cleaned.contains(':')
        && let Some((first, rest)) = cleaned.split_once(' ')
        && first.len() >= 3
        && !rest.trim().is_empty()
    {
        push_unique(format!("{first}: {}", rest.trim()));
    }

    // Strip common edition suffixes (e.g. ": Complete Edition", "- Director's Cut").
    let edition_markers = [
        ": complete edition",
        ": definitive edition",
        ": game of the year edition",
        ": goty edition",
        ": enhanced edition",
        ": remastered",
        " - director's cut",
        " director's cut",
        " complete edition",
        " definitive edition",
    ];
    let lower = cleaned.to_ascii_lowercase();
    for marker in edition_markers {
        if let Some(idx) = lower.find(marker) {
            let stripped = cleaned[..idx].trim().trim_end_matches([':', '-', ' ']);
            if stripped.len() >= 3 {
                push_unique(stripped.to_string());
            }
        }
    }
    // Subtitle-stripped fallback (e.g. "The Witcher 3: Wild Hunt" -> "The Witcher 3").
    if let Some((prefix, _)) = cleaned.split_once(':') {
        let prefix = prefix.trim();
        if prefix.len() >= 4 {
            push_unique(prefix.to_string());
        }
    }
    candidates
}

fn extract_steam_app_id(game_id: &str) -> Option<&str> {
    let rest = game_id
        .strip_prefix("steam:")
        .or_else(|| game_id.strip_prefix("steam-"))?;
    (!rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())).then_some(rest)
}

/// Extracts a 16-hex-character Nintendo Switch (0100…) or Switch 2 (0400…)
/// Title ID from a game id or title string when present.
pub fn extract_switch_title_id(game_id: &str, title: &str) -> Option<String> {
    for source in [game_id, title] {
        let bytes = source.as_bytes();
        if bytes.len() < 16 {
            continue;
        }
        let mut i = 0;
        while i + 16 <= bytes.len() {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
            let after_ok = i + 16 == bytes.len() || !bytes[i + 16].is_ascii_hexdigit();
            if before_ok && after_ok {
                let window = &bytes[i..i + 16];
                if window.iter().all(u8::is_ascii_hexdigit)
                    && (window.starts_with(b"0100") || window.starts_with(b"0400"))
                    && let Ok(text) = std::str::from_utf8(window)
                {
                    return Some(text.to_ascii_uppercase());
                }
            }
            i += 1;
        }
    }
    None
}

/// Candidate normalized keys for Switch catalog lookups: the game title first,
/// followed by the English slug from `store:<slug>` (catches localised Store
/// titles such as `Légendes Pokémon : Z-A` -> `pokemon legends z a`).
fn switch_lookup_title_keys(game_id: &str, title: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let title_key = normalize_title_key(title);
    if !title_key.is_empty() {
        keys.push(title_key);
    }
    if let Some(slug) = game_id.strip_prefix("store:") {
        let slug_key = normalize_title_key(slug);
        if !slug_key.is_empty() && !keys.contains(&slug_key) {
            keys.push(slug_key);
        }
    }
    keys
}

// ---------------------------------------------------------------------------
// Switch emulator catalog parsers (Ryubing CSV, nxnative JSON, Citron JSON).
// ---------------------------------------------------------------------------

fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                current.push(ch);
            }
        } else {
            match ch {
                '"' if current.is_empty() => in_quotes = true,
                ',' => {
                    fields.push(std::mem::take(&mut current));
                }
                '\r' => {}
                other => current.push(other),
            }
        }
    }
    fields.push(current);
    fields
}

fn parse_ryubing_csv(csv_text: &str, now_ms: u64) -> CachedSwitchCatalog {
    let mut catalog = CachedSwitchCatalog {
        fetched_at_epoch_ms: now_ms,
        ..Default::default()
    };
    let mut lines = csv_text.lines();
    let Some(header_line) = lines.next() else {
        return catalog;
    };
    let headers: Vec<String> = parse_csv_line(header_line)
        .into_iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_ascii_lowercase())
        .collect();
    let tid_idx = headers.iter().position(|h| h == "title_id");
    let name_idx = headers.iter().position(|h| h == "game_name");
    let status_idx = headers.iter().position(|h| h == "status");
    let (Some(name_idx), Some(status_idx)) = (name_idx, status_idx) else {
        return catalog;
    };

    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols = parse_csv_line(line);
        let Some(name) = cols.get(name_idx).map(|s| s.trim()) else {
            continue;
        };
        let Some(status) = cols.get(status_idx).map(|s| s.trim().to_ascii_lowercase()) else {
            continue;
        };
        let rating = match status.as_str() {
            "playable" => CompatibilityRating::Playable,
            "ingame" => CompatibilityRating::Runs,
            "menus" | "boots" | "nothing" => CompatibilityRating::Unplayable,
            _ => continue,
        };
        let title_key = normalize_title_key(name);
        let title_id = tid_idx
            .and_then(|idx| cols.get(idx))
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let is_demo = title_key.ends_with(" demo");
        catalog.insert_record(
            title_key,
            CachedSwitchRecord {
                rating,
                title_id,
                platforms: Vec::new(),
                framerate: None,
            },
            is_demo,
        );
    }
    catalog
}

#[derive(Debug, Deserialize)]
struct NxNativeListDocument {
    #[serde(default)]
    games: Vec<NxNativeListEntry>,
}

#[derive(Debug, Deserialize)]
struct NxNativeListEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    tier: String,
    #[serde(default)]
    platforms: Vec<String>,
    #[serde(default)]
    fps: String,
}

fn parse_nxnative_json(bytes: &[u8], now_ms: u64) -> Option<CachedSwitchCatalog> {
    let doc: NxNativeListDocument = serde_json::from_slice(bytes).ok()?;
    let mut catalog = CachedSwitchCatalog {
        fetched_at_epoch_ms: now_ms,
        ..Default::default()
    };
    for entry in doc.games {
        let rating = match entry.tier.trim().to_ascii_lowercase().as_str() {
            "verified" => CompatibilityRating::Perfect,
            "plays on mac" | "playable" | "reported working" => CompatibilityRating::Playable,
            "partial" => CompatibilityRating::Runs,
            "doesn't run yet" | "doesnt run yet" | "unplayable" => CompatibilityRating::Unplayable,
            _ => continue, // Skip "Profile only" and unknown/untested rows.
        };
        let mut platforms: Vec<String> = Vec::new();
        for p in &entry.platforms {
            let bucket = match p.trim().to_ascii_lowercase().as_str() {
                "mac" | "macos" => Some("mac"),
                "iphone" | "ipad" | "ios" => Some("ios"),
                _ => None,
            };
            if let Some(bucket) = bucket
                && !platforms.iter().any(|existing| existing == bucket)
            {
                platforms.push(bucket.to_string());
            }
        }
        let title_key = normalize_title_key(&entry.name);
        let title_id = {
            let trimmed = entry.id.trim().to_ascii_uppercase();
            (trimmed.len() == 16 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some(trimmed)
        };
        let framerate = {
            let trimmed = entry.fps.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        let is_demo = title_key.ends_with(" demo");
        catalog.insert_record(
            title_key,
            CachedSwitchRecord {
                rating,
                title_id,
                platforms,
                framerate,
            },
            is_demo,
        );
    }
    Some(catalog)
}

#[derive(Debug, Deserialize)]
struct CitronListEntry {
    compatibility: u8,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    releases: Vec<CitronReleaseEntry>,
}

#[derive(Debug, Deserialize)]
struct CitronReleaseEntry {
    #[serde(default)]
    id: String,
}

fn parse_citron_json(bytes: &[u8], now_ms: u64) -> Option<CachedSwitchCatalog> {
    let entries: Vec<CitronListEntry> = serde_json::from_slice(bytes).ok()?;
    let mut catalog = CachedSwitchCatalog {
        fetched_at_epoch_ms: now_ms,
        ..Default::default()
    };
    for entry in entries {
        let rating = match entry.compatibility {
            0 => CompatibilityRating::Perfect,
            1 | 2 => CompatibilityRating::Playable,
            3 => CompatibilityRating::Runs,
            4 | 5 => CompatibilityRating::Unplayable,
            _ => continue,
        };
        let title_key = normalize_title_key(&entry.directory);
        let title_id = entry
            .releases
            .first()
            .map(|r| r.id.trim().to_ascii_uppercase())
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let is_demo = title_key.ends_with(" demo");
        catalog.insert_record(
            title_key.clone(),
            CachedSwitchRecord {
                rating,
                title_id,
                platforms: Vec::new(),
                framerate: None,
            },
            is_demo,
        );
        for rel in entry.releases.into_iter().skip(1) {
            let tid = rel.id.trim().to_ascii_uppercase();
            if tid.len() == 16 && tid.bytes().all(|b| b.is_ascii_hexdigit()) {
                catalog
                    .by_title_id
                    .entry(tid)
                    .or_insert_with(|| title_key.clone());
            }
        }
    }
    Some(catalog)
}

// ---------------------------------------------------------------------------
// Live HTTP clients (AppleGamingWiki & ProtonDB).
// ---------------------------------------------------------------------------

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|err| format!("Compatibility HTTP client failed: {err}"))
}

async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Option<T> {
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

#[derive(Debug, Deserialize)]
struct MediaWikiQueryResponse {
    query: Option<MediaWikiQuery>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiQuery {
    #[serde(default)]
    normalized: Vec<MediaWikiMapping>,
    #[serde(default)]
    redirects: Vec<MediaWikiMapping>,
    #[serde(default)]
    pages: Vec<MediaWikiPage>,
    #[serde(default)]
    search: Vec<MediaWikiSearchHit>,
    #[serde(default)]
    allpages: Vec<MediaWikiSearchHit>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiMapping {
    from: String,
    to: String,
}

#[derive(Debug, Deserialize)]
struct MediaWikiPage {
    title: String,
    #[serde(default)]
    missing: bool,
    #[serde(default)]
    revisions: Vec<MediaWikiRevision>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiRevision {
    slots: Option<MediaWikiSlots>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiSlots {
    main: Option<MediaWikiMainSlot>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiMainSlot {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MediaWikiSearchHit {
    title: String,
}

async fn fetch_apple_gaming_wiki_batch(
    client: &reqwest::Client,
    titles: &[String],
) -> HashMap<String, ParsedWikiPage> {
    let mut results = HashMap::new();
    if titles.is_empty() {
        return results;
    }
    let joined = titles.join("|");
    let Ok(response) = client
        .get("https://www.applegamingwiki.com/w/api.php")
        .query(&[
            ("action", "query"),
            ("titles", joined.as_str()),
            ("prop", "revisions"),
            ("rvprop", "content"),
            ("rvslots", "main"),
            ("redirects", "1"),
            ("format", "json"),
            ("formatversion", "2"),
        ])
        .send()
        .await
    else {
        return results;
    };

    let Some(payload) = read_bounded_json::<MediaWikiQueryResponse>(response).await else {
        return results;
    };
    let Some(query) = payload.query else {
        return results;
    };

    // Resolve `requested -> normalized -> redirect -> final page title`.
    let mut normalized_map: HashMap<String, String> = HashMap::new();
    for item in query.normalized {
        normalized_map.insert(item.from, item.to);
    }
    let mut redirect_map: HashMap<String, String> = HashMap::new();
    for item in query.redirects {
        redirect_map.insert(item.from, item.to);
    }

    let mut pages_by_title: HashMap<String, ParsedWikiPage> = HashMap::new();
    for page in query.pages {
        if page.missing {
            continue;
        }
        let content = page
            .revisions
            .first()
            .and_then(|rev| rev.slots.as_ref())
            .and_then(|slots| slots.main.as_ref())
            .and_then(|main| main.content.as_deref());
        if let Some(wikitext) = content
            && let Some(parsed) = parse_apple_gaming_wiki_page(&page.title, wikitext)
        {
            pages_by_title.insert(page.title, parsed);
        }
    }

    for requested in titles {
        let mut cursor = requested.as_str();
        if let Some(norm) = normalized_map.get(cursor) {
            cursor = norm.as_str();
        }
        if let Some(redir) = redirect_map.get(cursor) {
            cursor = redir.as_str();
        }
        if let Some(parsed) = pages_by_title.get(cursor) {
            results.insert(requested.clone(), parsed.clone());
        }
    }

    results
}

async fn search_apple_gaming_wiki_single(
    client: &reqwest::Client,
    title: &str,
    expected_steam_id: Option<&str>,
) -> Option<ParsedWikiPage> {
    let wanted_key = normalize_title_key(title);
    let mut candidate_titles: Vec<String> = Vec::new();

    // First try prefix listing (`allpages`): AppleGamingWiki's full-text search
    // index misses many valid pages (e.g. "Fall Guys: Ultimate Knockout"),
    // whereas `apprefix` lists exact page titles reliably.
    if let Ok(response) = client
        .get("https://www.applegamingwiki.com/w/api.php")
        .query(&[
            ("action", "query"),
            ("list", "allpages"),
            ("apprefix", title),
            ("aplimit", "5"),
            ("format", "json"),
            ("formatversion", "2"),
        ])
        .send()
        .await
        && let Some(payload) = read_bounded_json::<MediaWikiQueryResponse>(response).await
        && let Some(query) = payload.query
    {
        for hit in query.allpages {
            let hit_key = normalize_title_key(&hit.title);
            if hit_key == wanted_key || hit_key.starts_with(&wanted_key) {
                candidate_titles.push(hit.title);
            }
        }
    }

    if candidate_titles.is_empty()
        && let Ok(response) = client
            .get("https://www.applegamingwiki.com/w/api.php")
            .query(&[
                ("action", "query"),
                ("list", "search"),
                ("srsearch", title),
                ("srlimit", "3"),
                ("format", "json"),
                ("formatversion", "2"),
            ])
            .send()
            .await
        && let Some(payload) = read_bounded_json::<MediaWikiQueryResponse>(response).await
        && let Some(query) = payload.query
    {
        for hit in query.search {
            let hit_key = normalize_title_key(&hit.title);
            if hit_key == wanted_key
                || wanted_key.starts_with(&hit_key)
                || hit_key.starts_with(&wanted_key)
            {
                candidate_titles.push(hit.title);
            }
        }
    }

    if candidate_titles.is_empty() {
        return None;
    }
    let pages = fetch_apple_gaming_wiki_batch(client, &candidate_titles).await;
    for candidate in candidate_titles {
        if let Some(parsed) = pages.get(&candidate) {
            if let (Some(want_id), Some(got_id)) = (expected_steam_id, parsed.steam_app_id.as_deref())
                && want_id != got_id
            {
                continue;
            }
            return Some(parsed.clone());
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct ProtonDbSummary {
    tier: Option<String>,
}

async fn fetch_protondb_tier(client: &reqwest::Client, steam_app_id: &str) -> Option<String> {
    let url = format!(
        "https://www.protondb.com/api/v1/reports/summaries/{steam_app_id}.json"
    );
    let response = client.get(url).send().await.ok()?;
    let summary = read_bounded_json::<ProtonDbSummary>(response).await?;
    summary.tier.filter(|tier| !tier.trim().is_empty())
}

async fn read_bounded_bytes(response: reqwest::Response) -> Option<Vec<u8>> {
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    Some(bytes.to_vec())
}

async fn fetch_ryubing_catalog(client: &reqwest::Client, now_ms: u64) -> Option<CachedSwitchCatalog> {
    let response = client.get(RYUBING_COMPAT_CSV_URL).send().await.ok()?;
    let bytes = read_bounded_bytes(response).await?;
    let text = String::from_utf8(bytes).ok()?;
    let catalog = parse_ryubing_csv(&text, now_ms);
    (!catalog.by_title.is_empty()).then_some(catalog)
}

async fn fetch_nxnative_catalog(client: &reqwest::Client, now_ms: u64) -> Option<CachedSwitchCatalog> {
    let response = client.get(NXNATIVE_COMPAT_JSON_URL).send().await.ok()?;
    let bytes = read_bounded_bytes(response).await?;
    let catalog = parse_nxnative_json(&bytes, now_ms)?;
    (!catalog.by_title.is_empty()).then_some(catalog)
}

async fn fetch_citron_catalog(client: &reqwest::Client, now_ms: u64) -> Option<CachedSwitchCatalog> {
    let response = client.get(CITRON_COMPAT_JSON_URL).send().await.ok()?;
    let bytes = read_bounded_bytes(response).await?;
    let catalog = parse_citron_json(&bytes, now_ms)?;
    (!catalog.by_title.is_empty()).then_some(catalog)
}

// ---------------------------------------------------------------------------
// High-level refresh & IPC entry points.
// ---------------------------------------------------------------------------

/// Fetches missing/stale compatibility records for `requests`, updates
/// `compatibility-cache.json`, and returns evaluated verdicts for this machine.
pub async fn resolve_games_compatibility(
    app_data_dir: &Path,
    requests: &[CompatibilityLookupRequest],
) -> Result<BTreeMap<String, GameCompatibilityView>, String> {
    let machine = remembered_machine(app_data_dir);
    let mut cache = CompatibilityCache::load(app_data_dir);
    let now_ms = now_epoch_ms();
    let capped = &requests[..requests.len().min(MAX_LOOKUP_GAMES)];

    let mut dirty = false;
    let mut http_client: Option<reqwest::Client> = None;

    let any_switch = capped.iter().any(|req| {
        let avail: Vec<&str> = req.available_platforms.iter().map(String::as_str).collect();
        is_switch_game(&req.id, &req.title, &avail)
    });

    if any_switch {
        let need_nxnative =
            supports_nxnative(&machine) && !cache.document.switch_nxnative.is_fresh(now_ms);
        let need_ryujinx =
            supports_ryujinx(&machine) && !cache.document.switch_ryujinx.is_fresh(now_ms);
        let need_citron =
            supports_citron(&machine) && !cache.document.switch_citron.is_fresh(now_ms);

        if need_nxnative || need_ryujinx || need_citron {
            let client = build_http_client()?;
            if need_nxnative {
                cache.document.switch_nxnative = fetch_nxnative_catalog(&client, now_ms)
                    .await
                    .unwrap_or_else(|| CachedSwitchCatalog {
                        fetched_at_epoch_ms: now_ms,
                        ..Default::default()
                    });
                dirty = true;
            }
            if need_ryujinx {
                cache.document.switch_ryujinx = fetch_ryubing_catalog(&client, now_ms)
                    .await
                    .unwrap_or_else(|| CachedSwitchCatalog {
                        fetched_at_epoch_ms: now_ms,
                        ..Default::default()
                    });
                dirty = true;
            }
            if need_citron {
                cache.document.switch_citron = fetch_citron_catalog(&client, now_ms)
                    .await
                    .unwrap_or_else(|| CachedSwitchCatalog {
                        fetched_at_epoch_ms: now_ms,
                        ..Default::default()
                    });
                dirty = true;
            }
            http_client = Some(client);
        }
    }

    match machine.os {
        HostOs::Macos => {
            let mut missing: Vec<&CompatibilityLookupRequest> = Vec::new();
            let mut seen_keys = std::collections::BTreeSet::new();
            for req in capped {
                let supp: Vec<&str> = req.supported_platforms.iter().map(String::as_str).collect();
                let avail: Vec<&str> = req.available_platforms.iter().map(String::as_str).collect();
                if is_switch_primary_game(&req.id, &req.title, &supp, &avail) {
                    continue;
                }
                let key = normalize_title_key(&req.title);
                if key.is_empty() || !seen_keys.insert(key.clone()) {
                    continue;
                }
                let is_fresh = cache
                    .document
                    .apple_gaming_wiki
                    .get(&key)
                    .is_some_and(|entry| entry.is_fresh(now_ms));
                if !is_fresh {
                    missing.push(req);
                }
            }

            if !missing.is_empty() {
                let client = match http_client.take() {
                    Some(existing) => existing,
                    None => build_http_client()?,
                };
                // Map each candidate wiki title back to the normalized key(s) it serves.
                let mut candidate_order: Vec<String> = Vec::new();
                let mut per_request_candidates: Vec<(String, Option<&str>, Vec<String>)> =
                    Vec::with_capacity(missing.len());

                for req in &missing {
                    let key = normalize_title_key(&req.title);
                    let candidates = candidate_wiki_titles(&req.title);
                    for candidate in &candidates {
                        if !candidate_order.contains(candidate) {
                            candidate_order.push(candidate.clone());
                        }
                    }
                    per_request_candidates.push((key, extract_steam_app_id(&req.id), candidates));
                }

                let mut fetched: HashMap<String, ParsedWikiPage> = HashMap::new();
                for chunk in candidate_order.chunks(MAX_BATCH_TITLES) {
                    let batch = fetch_apple_gaming_wiki_batch(&client, chunk).await;
                    fetched.extend(batch);
                }

                let allow_search_fallback = capped.len() == 1;
                for (key, steam_id, candidates) in per_request_candidates {
                    let mut matched: Option<ParsedWikiPage> = None;
                    for candidate in &candidates {
                        if let Some(parsed) = fetched.get(candidate) {
                            if let (Some(want), Some(got)) =
                                (steam_id, parsed.steam_app_id.as_deref())
                                && want != got
                            {
                                continue;
                            }
                            matched = Some(parsed.clone());
                            break;
                        }
                    }
                    if matched.is_none()
                        && allow_search_fallback
                        && let Some(first_title) = candidates.first()
                    {
                        matched =
                            search_apple_gaming_wiki_single(&client, first_title, steam_id).await;
                    }

                    let entry = match matched {
                        Some(parsed) => CachedWikiEntry {
                            found: true,
                            wiki_page: Some(parsed.title),
                            steam_app_id: parsed.steam_app_id,
                            methods: parsed.methods,
                            reports: parsed.reports,
                            fetched_at_epoch_ms: now_ms,
                        },
                        None => CachedWikiEntry {
                            found: false,
                            wiki_page: None,
                            steam_app_id: None,
                            methods: Vec::new(),
                            reports: Vec::new(),
                            fetched_at_epoch_ms: now_ms,
                        },
                    };
                    cache.document.apple_gaming_wiki.insert(key, entry);
                    dirty = true;
                }
            }
        }
        HostOs::Linux => {
            let mut missing_app_ids: Vec<String> = Vec::new();
            for req in capped {
                if let Some(app_id) = extract_steam_app_id(&req.id) {
                    let is_fresh = cache
                        .document
                        .protondb
                        .get(app_id)
                        .is_some_and(|entry| entry.is_fresh(now_ms));
                    if !is_fresh && !missing_app_ids.iter().any(|id| id == app_id) {
                        missing_app_ids.push(app_id.to_string());
                    }
                }
            }
            if !missing_app_ids.is_empty() {
                let client = match http_client.take() {
                    Some(existing) => existing,
                    None => build_http_client()?,
                };
                for app_id in missing_app_ids.into_iter().take(20) {
                    let tier = fetch_protondb_tier(&client, &app_id).await;
                    cache.document.protondb.insert(
                        app_id,
                        CachedProtonEntry {
                            found: tier.is_some(),
                            tier,
                            fetched_at_epoch_ms: now_ms,
                        },
                    );
                    dirty = true;
                }
            }
        }
        _ => {}
    }

    if dirty {
        let _ = cache.save();
    }

    let mut verdicts = BTreeMap::new();
    for req in capped {
        let platforms: Vec<&str> = req.supported_platforms.iter().map(String::as_str).collect();
        let available: Vec<&str> = req.available_platforms.iter().map(String::as_str).collect();
        if let Some(view) =
            cache.evaluate_cached(&machine, &req.id, &req.title, &platforms, &available)
        {
            verdicts.insert(req.id.clone(), view);
        }
    }
    Ok(verdicts)
}

#[tauri::command]
pub fn get_host_machine(app: AppHandle) -> Result<HostMachineProfile, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Orivo could not locate its data folder: {err}"))?;
    Ok(remembered_machine(&dir))
}

#[tauri::command]
pub async fn fetch_game_compatibility(
    app: AppHandle,
    games: Vec<CompatibilityLookupRequest>,
) -> Result<BTreeMap<String, GameCompatibilityView>, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Orivo could not locate its data folder: {err}"))?;
    resolve_games_compatibility(&dir, &games).await
}

// ---------------------------------------------------------------------------
// File & clock helpers.
// ---------------------------------------------------------------------------

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn write_json_atomically<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_json_atomically_inner(path, value, true)
}

fn write_compact_json_atomically<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    write_json_atomically_inner(path, value, false)
}

fn write_json_atomically_inner<T: Serialize>(
    path: &Path,
    value: &T,
    pretty: bool,
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("data.json");
    let sequence = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = path.with_file_name(format!(".{file_name}.{}.{sequence}.tmp", std::process::id()));
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        if pretty {
            serde_json::to_writer_pretty(&mut file, value).map_err(io::Error::other)?;
        } else {
            serde_json::to_writer(&mut file, value).map_err(io::Error::other)?;
        }
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const CYBERPUNK_WIKITEXT: &str = r#"
{{Infobox game
|cover        = Cyberpunk.jpeg
|steam appid  = 1091500
}}

{{Compatibility/macOS
|native               = perfect
|native notes         = Runs well.<ref>{{Refdevice|user=Flypathic|date=2025-07-19|device=Mac Mini M2 8GB|os=macOS 26.0|method=Native|resolution=1920x1080|settings=Low+FSR 2.1|framerate=40.62 Average}}</ref><ref>{{Refdevice|user=Wrenbun|date=2025-07-17|device=MacBook Pro M4 Pro 24GB|os=macOS 15.5|method=Native|resolution=2304x1296|settings=Psycho+FSR 3.1|framerate=69.00 Average}}</ref>
|rosetta 2            = na
|ios-ipados app       = na
|crossover            = perfect
|crossover notes      = Runs via CrossOver.
|parallels            = unknown
}}
"#;

    const ELDEN_RING_WIKITEXT: &str = r#"
{{Infobox game
|steam appid  = 1245620
}}
{{Compatibility/macOS
|native               = na
|rosetta 2            = na
|crossover            = playable
|crossover notes      = Smooth on M3 Pro.<ref>{{Refdevice|user=Ponkipo|device=MacBook Pro M1 Pro 16 GB|method=CrossOver 23.7|framerate=45 FPS}}</ref>
|wine                 = perfect
|parallels            = unplayable
}}
"#;

    const FIREWATCH_WIKITEXT: &str = r#"
{{Compatibility/macOS
|native               = na
|rosetta 2            = perfect
|crossover            = unknown
|wine                 = perfect
|parallels            = perfect
}}
"#;

    fn mac_m4_pro() -> HostMachineProfile {
        HostMachineProfile {
            os: HostOs::Macos,
            arch: "arm64".into(),
            apple_silicon: true,
            chip: Some("Apple M4 Pro".into()),
            chip_family: Some("M4 Pro".into()),
            memory_gb: Some(24),
            os_version: Some("15.5".into()),
            model: Some("Mac16,8".into()),
            label: "Apple M4 Pro · 24 GB".into(),
        }
    }

    fn intel_mac() -> HostMachineProfile {
        HostMachineProfile {
            os: HostOs::Macos,
            arch: "x86_64".into(),
            apple_silicon: false,
            chip: Some("Intel(R) Core(TM) i9-9980HK".into()),
            chip_family: Some("Intel".into()),
            memory_gb: Some(32),
            os_version: Some("15.5".into()),
            model: Some("MacBookPro16,1".into()),
            label: "Mac Intel · 32 GB".into(),
        }
    }

    #[test]
    fn parses_cyberpunk_wikitext_with_nested_device_reports() {
        let parsed = parse_apple_gaming_wiki_page("Cyberpunk 2077", CYBERPUNK_WIKITEXT).unwrap();
        assert_eq!(parsed.steam_app_id.as_deref(), Some("1091500"));
        assert_eq!(
            parsed.methods,
            vec![
                CompatibilityMethodEntry {
                    method: CompatibilityMethod::Native,
                    rating: CompatibilityRating::Perfect,
                },
                CompatibilityMethodEntry {
                    method: CompatibilityMethod::Crossover,
                    rating: CompatibilityRating::Perfect,
                },
            ]
        );
        assert_eq!(parsed.reports.len(), 2);
        assert_eq!(parsed.reports[1].device, "MacBook Pro M4 Pro 24GB");
        assert_eq!(
            parsed.reports[1].framerate.as_deref(),
            Some("69.00 Average")
        );
    }

    #[test]
    fn prefers_device_report_matching_users_remembered_chip() {
        let parsed = parse_apple_gaming_wiki_page("Cyberpunk 2077", CYBERPUNK_WIKITEXT).unwrap();
        let entry = CachedWikiEntry {
            found: true,
            wiki_page: Some(parsed.title),
            steam_app_id: parsed.steam_app_id,
            methods: parsed.methods,
            reports: parsed.reports,
            fetched_at_epoch_ms: 1000,
        };
        let view = evaluate_wiki_entry(&entry, &mac_m4_pro()).unwrap();
        assert_eq!(view.rating, CompatibilityRating::Perfect);
        assert_eq!(view.method, CompatibilityMethod::Native);
        assert_eq!(view.machine_label, "Apple M4 Pro · 24 GB");
        assert_eq!(
            view.matched_report.as_ref().map(|r| r.device.as_str()),
            Some("MacBook Pro M4 Pro 24GB")
        );
    }

    #[test]
    fn picks_highest_rating_and_prefers_lower_friction_on_ties() {
        let parsed = parse_apple_gaming_wiki_page("Elden Ring", ELDEN_RING_WIKITEXT).unwrap();
        let entry = CachedWikiEntry {
            found: true,
            wiki_page: Some(parsed.title),
            steam_app_id: parsed.steam_app_id,
            methods: parsed.methods,
            reports: parsed.reports,
            fetched_at_epoch_ms: 1000,
        };
        let view = evaluate_wiki_entry(&entry, &mac_m4_pro()).unwrap();
        assert_eq!(view.rating, CompatibilityRating::Perfect);
        assert_eq!(view.method, CompatibilityMethod::Wine);
    }

    #[test]
    fn intel_mac_maps_rosetta_2_entries_to_native_and_skips_ios_apps() {
        let parsed = parse_apple_gaming_wiki_page("Firewatch", FIREWATCH_WIKITEXT).unwrap();
        let entry = CachedWikiEntry {
            found: true,
            wiki_page: Some(parsed.title),
            steam_app_id: None,
            methods: parsed.methods,
            reports: parsed.reports,
            fetched_at_epoch_ms: 1000,
        };
        let m4_view = evaluate_wiki_entry(&entry, &mac_m4_pro()).unwrap();
        assert_eq!(m4_view.method, CompatibilityMethod::Rosetta2);

        let intel_view = evaluate_wiki_entry(&entry, &intel_mac()).unwrap();
        assert_eq!(intel_view.method, CompatibilityMethod::Native);
        assert_eq!(intel_view.rating, CompatibilityRating::Perfect);
    }

    #[test]
    fn extracts_apple_silicon_and_x86_chip_families() {
        assert_eq!(extract_chip_family("Apple M4 Pro").as_deref(), Some("M4 Pro"));
        assert_eq!(extract_chip_family("Apple M1 Max").as_deref(), Some("M1 Max"));
        assert_eq!(extract_chip_family("Apple M2").as_deref(), Some("M2"));
        assert_eq!(
            extract_chip_family("Intel(R) Core(TM) i7-9750H").as_deref(),
            Some("Intel")
        );
    }

    #[test]
    fn normalizes_titles_and_generates_subtitle_candidates() {
        assert_eq!(
            normalize_title_key("God of War Ragnarök™"),
            "god of war ragnarok"
        );
        let witcher = candidate_wiki_titles("The Witcher 3: Wild Hunt");
        assert!(witcher.contains(&"The Witcher 3: Wild Hunt".to_string()));
        assert!(witcher.contains(&"The Witcher 3".to_string()));

        let alan = candidate_wiki_titles("Alan Wake 2");
        assert!(alan.contains(&"Alan Wake II".to_string()));

        let halo = candidate_wiki_titles("Halo Infinite");
        assert!(halo.contains(&"Halo: Infinite".to_string()));
    }

    #[test]
    fn serializes_method_wire_names_to_match_frontend_contract() {
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::Rosetta2).unwrap(),
            serde_json::json!("rosetta-2")
        );
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::IosApp).unwrap(),
            serde_json::json!("ios-app")
        );
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::Crossover).unwrap(),
            serde_json::json!("crossover")
        );
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::Nxnative).unwrap(),
            serde_json::json!("nxnative")
        );
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::Ryujinx).unwrap(),
            serde_json::json!("ryujinx")
        );
        assert_eq!(
            serde_json::to_value(CompatibilityMethod::Citron).unwrap(),
            serde_json::json!("citron")
        );
        assert_eq!(
            serde_json::to_value(CompatibilitySource::SwitchEmulators).unwrap(),
            serde_json::json!("switch-emulators")
        );
    }

    #[test]
    fn parses_switch_catalogs_and_evaluates_per_emulator_for_remembered_machine() {
        let ryubing_csv = concat!(
            "\"title_id\",\"game_name\",\"labels\",\"status\",\"last_updated\"\n",
            "0100F2C0115B6000,\"The Legend of Zelda™: Tears of the Kingdom\",gpu,ingame,2024-05-01\n",
            "010015100B514000,\"Super Mario Bros.™ Wonder\",,playable,2024-06-01\n",
            "0100F43008C44000,\"Pokémon™ Legends: Z-A\",,ingame,2025-10-01\n",
            "01005D2011EA8000,\"Kingdom Hearts Melody of Memory\",,playable,2024-01-01\n"
        );
        let nxnative_json = r#"{
            "games": [
                {
                    "id": "0100F2C0115B6000",
                    "name": "The Legend of Zelda: Tears of the Kingdom",
                    "tier": "Verified",
                    "platforms": ["Mac", "iPhone", "iPad"],
                    "fps": "60 fps"
                },
                {
                    "id": "0400C3F00006E000",
                    "name": "Mario Kart World",
                    "tier": "Plays on Mac",
                    "platforms": ["Mac"],
                    "fps": "60 fps"
                },
                {
                    "id": "0100F43008C44000",
                    "name": "Pokémon Legends: Z-A",
                    "tier": "Playable",
                    "platforms": ["Mac", "iPhone"],
                    "fps": ""
                },
                {
                    "id": "0100999900000000",
                    "name": "Untested Profile Game",
                    "tier": "Profile only",
                    "platforms": ["Mac"],
                    "fps": ""
                }
            ]
        }"#
        .as_bytes();
        let citron_json = r#"[
            {
                "compatibility": 0,
                "directory": "The Legend of Zelda: Tears of the Kingdom",
                "releases": [{ "id": "0100F2C0115B6000" }]
            },
            {
                "compatibility": 1,
                "directory": "Pokémon Legends: Z-A",
                "releases": [{ "id": "0100F43008C44000" }]
            }
        ]"#
        .as_bytes();

        let mut cache = CompatibilityCache {
            path: PathBuf::new(),
            document: CompatibilityCacheDocument {
                schema_version: COMPATIBILITY_CACHE_SCHEMA_VERSION,
                switch_ryujinx: parse_ryubing_csv(ryubing_csv, 1000),
                switch_nxnative: parse_nxnative_json(nxnative_json, 1000).unwrap(),
                switch_citron: parse_citron_json(citron_json, 1000).unwrap(),
                ..Default::default()
            },
        };

        // Untested "Profile only" nxnative entry must not produce a verdict.
        assert!(
            cache
                .evaluate_cached(
                    &mac_m4_pro(),
                    "store:untested-profile-game",
                    "Untested Profile Game",
                    &[],
                    &["switch"],
                )
                .is_none()
        );

        // Apple Silicon Mac gets nxnative (Perfect, preferred on tie) + Citron (Perfect) + Ryujinx (Runs)
        // plus the 60 fps report.
        let totk = cache
            .evaluate_cached(
                &mac_m4_pro(),
                "store:zelda-tears-of-the-kingdom",
                "The Legend of Zelda: Tears of the Kingdom",
                &[],
                &["switch"],
            )
            .unwrap();
        assert_eq!(totk.source, CompatibilitySource::SwitchEmulators);
        assert_eq!(totk.rating, CompatibilityRating::Perfect);
        assert_eq!(totk.method, CompatibilityMethod::Nxnative);
        assert_eq!(
            totk.methods,
            vec![
                CompatibilityMethodEntry {
                    method: CompatibilityMethod::Nxnative,
                    rating: CompatibilityRating::Perfect,
                },
                CompatibilityMethodEntry {
                    method: CompatibilityMethod::Citron,
                    rating: CompatibilityRating::Perfect,
                },
                CompatibilityMethodEntry {
                    method: CompatibilityMethod::Ryujinx,
                    rating: CompatibilityRating::Runs,
                },
            ]
        );
        assert_eq!(
            totk.matched_report.as_ref().and_then(|r| r.framerate.as_deref()),
            Some("60 fps")
        );

        // Intel Mac excludes nxnative and Citron, keeping Ryujinx only.
        let totk_intel = cache
            .evaluate_cached(
                &intel_mac(),
                "store:zelda-tears-of-the-kingdom",
                "The Legend of Zelda: Tears of the Kingdom",
                &[],
                &["switch"],
            )
            .unwrap();
        assert_eq!(totk_intel.method, CompatibilityMethod::Ryujinx);
        assert_eq!(totk_intel.rating, CompatibilityRating::Runs);
        assert_eq!(totk_intel.methods.len(), 1);

        // Localised French Store title matches via the English `store:` slug.
        let pokemon = cache
            .evaluate_cached(
                &mac_m4_pro(),
                "store:pokemon-legends-z-a",
                "Légendes Pokémon : Z-A",
                &[],
                &["switch"],
            )
            .unwrap();
        assert_eq!(pokemon.method, CompatibilityMethod::Nxnative);
        assert_eq!(pokemon.rating, CompatibilityRating::Playable);
        assert_eq!(pokemon.methods.len(), 3);

        // Switch 2 title (0400... TID) works on Apple Silicon Mac via nxnative.
        let mk_world = cache
            .evaluate_cached(
                &mac_m4_pro(),
                "store:mario-kart-world",
                "Mario Kart World",
                &[],
                &["switch"],
            )
            .unwrap();
        assert_eq!(mk_world.method, CompatibilityMethod::Nxnative);
        assert_eq!(mk_world.rating, CompatibilityRating::Playable);

        // Title ID lookup works even when a library ROM's title does not match.
        let rom = cache
            .evaluate_cached(
                &mac_m4_pro(),
                "runner:com.orivo.ryujinx:010015100B514000",
                "Custom Dump Name",
                &[],
                &["switch"],
            )
            .unwrap();
        assert_eq!(rom.method, CompatibilityMethod::Ryujinx);
        assert_eq!(rom.rating, CompatibilityRating::Playable);

        // Multi-platform PC + Switch prefers AppleGamingWiki when available, and
        // falls back to Switch emulators when AppleGamingWiki has no entry.
        cache.document.apple_gaming_wiki.insert(
            normalize_title_key("Kingdom Hearts Melody of Memory"),
            CachedWikiEntry {
                found: false,
                wiki_page: None,
                steam_app_id: None,
                methods: Vec::new(),
                reports: Vec::new(),
                fetched_at_epoch_ms: 1000,
            },
        );
        let kh = cache
            .evaluate_cached(
                &mac_m4_pro(),
                "store:kingdom-hearts-melody-of-memory",
                "Kingdom Hearts Melody of Memory",
                &[],
                &["pc", "switch"],
            )
            .unwrap();
        assert_eq!(kh.method, CompatibilityMethod::Ryujinx);
        assert_eq!(kh.rating, CompatibilityRating::Playable);
    }

    #[test]
    fn remembers_machine_profile_and_evaluates_cached_entries_across_reloads() {
        let dir = std::env::temp_dir().join(format!(
            "orivo-compat-test-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = fs::create_dir_all(&dir);

        let machine = mac_m4_pro();
        persist_machine_if_changed(&dir, &machine);
        let saved: MachineProfileDocument =
            serde_json::from_slice(&fs::read(dir.join(MACHINE_PROFILE_FILE)).unwrap()).unwrap();
        assert_eq!(saved.profile, machine);

        let mut cache = CompatibilityCache::load(&dir);
        cache.document.apple_gaming_wiki.insert(
            normalize_title_key("Outer Wilds"),
            CachedWikiEntry {
                found: true,
                wiki_page: Some("Outer Wilds".into()),
                steam_app_id: Some("753640".into()),
                methods: vec![CompatibilityMethodEntry {
                    method: CompatibilityMethod::Crossover,
                    rating: CompatibilityRating::Perfect,
                }],
                reports: Vec::new(),
                fetched_at_epoch_ms: now_epoch_ms(),
            },
        );
        cache.save().unwrap();

        let reloaded = CompatibilityCache::load(&dir);
        let verdict = reloaded
            .evaluate_cached(&machine, "steam:753640", "Outer Wilds", &["windows"], &[])
            .unwrap();
        assert_eq!(verdict.rating, CompatibilityRating::Perfect);
        assert_eq!(verdict.method, CompatibilityMethod::Crossover);
        assert_eq!(verdict.source, CompatibilitySource::AppleGamingWiki);

        let _ = fs::remove_dir_all(&dir);
    }
}
