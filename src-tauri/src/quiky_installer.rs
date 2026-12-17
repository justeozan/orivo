//! Host-executed game acquisition, gated on an installer plugin.
//!
//! Orivo never depends on this feature being present. When no plugin declares
//! the `installer` extension the service reports itself unavailable and the
//! Store renders exactly as it does today. When a plugin is installed, the
//! plugin supplies *data only* — a bounded catalogue of titles, download URLs,
//! digests and sizes — and the host performs every privileged step itself:
//! the HTTPS fetch (restricted to the manifest's declared allowlist), the
//! SHA-256 verification, and the silent extraction of the Windows installer
//! through Wine into a plain macOS directory.
//!
//! The WebView only ever sends an opaque catalogue slug. It cannot supply a
//! URL, a path, an installer flag or a command line.

use crate::plugin_manifest::HostCompatibility;
use crate::plugin_registry::{InstallerPlugin, PluginRegistry, PluginState};
use crate::plugin_runtime::PluginRuntime;
#[cfg(not(target_os = "windows"))]
use crate::wine_runner;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, State};

/// Every acquisition update is addressed to the one application window, never
/// broadcast to the capability-free authentication WebView.
const MAIN_WINDOW_LABEL: &str = "main";
pub const QUIKY_PROGRESS_EVENT: &str = "quiky-install-status";
pub const QUIKY_LOG_EVENT: &str = "quiky-install-log";

const CATALOG_ASSET: &str = "assets/catalog.json";
const MAX_CATALOG_BYTES: u64 = 512 * 1024;
const MAX_CATALOG_TITLES: usize = 256;
const MAX_DOWNLOAD_BYTES: u64 = 24 * 1024 * 1024 * 1024;
const DOWNLOADS_DIRECTORY: &str = "quiky-downloads";
const TOOLS_DIRECTORY: &str = "quiky-tools";
#[cfg(not(target_os = "windows"))]
const INSTALLER_PROFILE_ID: &str = "quiky-installer";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(220);
#[cfg(not(target_os = "windows"))]
const PREFIX_BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(180);
const INSTALLER_TIMEOUT: Duration = Duration::from_secs(1800);
const MAX_SIZE_SCAN_ENTRIES: usize = 200_000;

/// Official aria2 Windows release installed on demand when the user clicks
/// Install in Settings › Plugins › Quiky on Windows.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_ARIA2_VERSION: &str = "1.37.0";
#[cfg(any(target_os = "windows", test))]
const WINDOWS_ARIA2_URL: &str = "https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0-win-64bit-build1.zip";
#[cfg(any(target_os = "windows", test))]
const WINDOWS_ARIA2_SHA256: &str =
    "67d015301eef0b612191212d564c5bb0a14b5b9c4796b76454276a4d28d9b288";
#[cfg(any(target_os = "windows", test))]
const WINDOWS_ARIA2_ALLOWLIST: &[&str] = &["github.com", "*.githubusercontent.com"];
#[cfg(target_os = "windows")]
const WINDOWS_ARIA2_MAX_ZIP_BYTES: u64 = 16 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Catalogue supplied by the plugin (untrusted data, validated on every read)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuikyCatalog {
    #[serde(default)]
    provider: Option<QuikyProvider>,
    titles: Vec<QuikyCatalogTitle>,
}

/// The declarative half of a dynamic source. The host owns the HTTP client,
/// the scraper and the torrent process; the plugin only says which hub to ask
/// and where its game pages live.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuikyProvider {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    base_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuikyCatalogTitle {
    slug: String,
    title: String,
    #[serde(default)]
    match_titles: Vec<String>,
    url: String,
    /// Empty for a FitGirl page entry: the torrent's piece hashes and the
    /// repack's own MD5 list are the integrity checks for that source.
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    download_bytes: u64,
    #[serde(default)]
    installed_bytes: u64,
    installer_kind: String,
    folder_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallerKind {
    Nsis,
    Inno,
    Fitgirl,
}

impl InstallerKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "nsis" => Some(Self::Nsis),
            "inno" => Some(Self::Inno),
            "fitgirl" => Some(Self::Fitgirl),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct ResolvedTitle {
    slug: String,
    title: String,
    match_titles: Vec<String>,
    url: String,
    sha256: String,
    download_bytes: u64,
    installed_bytes: u64,
    kind: InstallerKind,
    folder_name: String,
}

// ---------------------------------------------------------------------------
// IPC views
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuikyTitleView {
    pub slug: String,
    pub title: String,
    pub match_titles: Vec<String>,
    pub download_bytes: u64,
    /// `fitgirl`, `inno` or `nsis`; the Store uses it only for a badge.
    pub source: String,
    pub installed: bool,
    /// True when the downloaded package/repack is already in cache and ready to unpack.
    pub cached: bool,
    pub install_path: Option<String>,
}

/// Which non-aria2 host tools this platform requires:
/// - macOS needs Wine/Whisky and `innoextract` to unpack Windows/FitGirl setups.
/// - Windows runs `setup.exe` natively, so neither Wine nor `innoextract` is needed.
/// - Linux needs Wine for `.exe` installers, not the macOS-only FitGirl `innoextract` pipeline.
const fn tools_requirements_for_target(is_macos: bool, is_windows: bool) -> (bool, bool) {
    (!is_windows, is_macos)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuikyToolsView {
    /// Detected Wine runtime label (`Whisky`, `Wine-Staging`, or `Wine`), or none.
    pub wine: Option<String>,
    pub aria2: bool,
    pub innoextract: bool,
    /// Whether Wine/Whisky is required on this host (`false` on Windows).
    pub wine_required: bool,
    /// Whether `innoextract` is required on this host (`true` on macOS only).
    pub innoextract_required: bool,
}

impl Default for QuikyToolsView {
    fn default() -> Self {
        let (wine_required, innoextract_required) =
            tools_requirements_for_target(cfg!(target_os = "macos"), cfg!(target_os = "windows"));
        Self {
            wine: None,
            aria2: false,
            innoextract: false,
            wine_required,
            innoextract_required,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuikyStatusView {
    pub available: bool,
    /// True when the plugin also supplies a searchable source. A static
    /// catalogue is still usable; this only controls the Store's search shelf.
    pub searchable: bool,
    pub plugin_name: String,
    pub version: String,
    pub message: String,
    pub titles: Vec<QuikyTitleView>,
    /// Installs currently in flight, so a page reopened mid-download picks up
    /// the bar and percentage without waiting for the next event tick.
    pub active: Vec<QuikyProgressView>,
    /// Availability of host tools required to download and unpack repacks.
    pub tools: QuikyToolsView,
}

impl QuikyStatusView {
    fn unavailable(message: &str) -> Self {
        Self {
            available: false,
            searchable: false,
            plugin_name: String::new(),
            version: String::new(),
            message: message.into(),
            titles: Vec::new(),
            active: Vec::new(),
            tools: QuikyToolsView::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuikyProgressView {
    pub slug: String,
    pub title: String,
    pub game_id: Option<String>,
    pub phase: &'static str,
    pub percent: u8,
    pub message: String,
    pub install_path: Option<String>,
}

/// Snapshot of an in-flight install used by the Library and Game Detail
/// projections so a downloading game appears in the Library immediately.
#[derive(Debug, Clone)]
pub struct ActiveQuikyInstall {
    pub slug: String,
    pub title: String,
    pub game_id: Option<String>,
    pub phase: &'static str,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuikyCacheUsageView {
    /// Bytes occupied by inactive download folders/files that can be cleared.
    pub bytes: u64,
    /// Number of inactive download entries in the cache folder.
    pub entries: u64,
    /// Number of active downloads skipped to avoid corrupting in-flight installs.
    pub active_entries: u64,
}

fn is_busy_phase(phase: &str) -> bool {
    matches!(phase, "queued" | "downloading" | "extracting")
}

// ---------------------------------------------------------------------------
// Service
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct InstallJob {
    title: ResolvedTitle,
    game_id: Option<String>,
    cancelled: Arc<AtomicBool>,
    progress: Mutex<QuikyProgressView>,
}

#[derive(Debug)]
pub struct QuikyService {
    plugin_root: PathBuf,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    wine_prefix_root: PathBuf,
    downloads_root: PathBuf,
    tools_root: PathBuf,
    games_root: PathBuf,
    host_version: &'static str,
    jobs: Mutex<BTreeMap<String, Arc<InstallJob>>>,
    /// Search results are ephemeral catalogue entries. The WebView receives a
    /// slug and nothing else; `start_quiky_install` resolves it back through
    /// this map, so a page URL or a magnet never crosses the IPC boundary.
    dynamic_titles: Mutex<BTreeMap<String, ResolvedTitle>>,
    /// Serialises host tool installs so two clicks never collide.
    tool_install_in_progress: AtomicBool,
}

impl QuikyService {
    pub fn new(
        plugin_root: PathBuf,
        wine_prefix_root: PathBuf,
        cache_root: PathBuf,
        games_root: PathBuf,
        host_version: &'static str,
    ) -> Self {
        let tools_root = plugin_root
            .parent()
            .unwrap_or(&plugin_root)
            .join(TOOLS_DIRECTORY);
        Self {
            plugin_root,
            wine_prefix_root,
            downloads_root: cache_root.join(DOWNLOADS_DIRECTORY),
            tools_root,
            games_root,
            host_version,
            jobs: Mutex::new(BTreeMap::new()),
            dynamic_titles: Mutex::new(BTreeMap::new()),
            tool_install_in_progress: AtomicBool::new(false),
        }
    }

    fn managed_aria2_path(&self) -> PathBuf {
        let binary = if cfg!(target_os = "windows") {
            "aria2c.exe"
        } else {
            "aria2c"
        };
        self.tools_root.join("aria2").join(binary)
    }

    fn plugin(&self) -> Option<InstallerPlugin> {
        // Deliberately *not* `plugin_compile_cache::permit()`. `get_quiky_status`
        // reaches this from the Store page, and a user whose `startPage` is the
        // Store opens that page at launch — so permitting here would read the
        // install key at every start, which is the thing the latch exists to
        // prevent. Rendering a page is not a gesture about a plugin. The permit
        // lives on `start_quiky_install`, which is one.
        //
        // The process-wide runtime: a fresh one here would give this path its own
        // compiled-component cache, its own memory ceiling and its own failure
        // counter, so a plugin parked as degraded would answer again on the next
        // Store open.
        let runtime = PluginRuntime::shared().ok()?;
        PluginRegistry::new(
            self.plugin_root.clone(),
            HostCompatibility::v1(self.host_version),
        )
        .installer_plugin(&runtime)
    }

    fn destination(&self, folder_name: &str) -> PathBuf {
        self.games_root.join(folder_name)
    }

    fn job(&self, slug: &str) -> Option<Arc<InstallJob>> {
        self.jobs.lock().ok()?.get(slug).cloned()
    }

    fn dynamic_title(&self, slug: &str) -> Option<ResolvedTitle> {
        self.dynamic_titles.lock().ok()?.get(slug).cloned()
    }

    fn has_cached_package(&self, title: &ResolvedTitle) -> bool {
        match title.kind {
            InstallerKind::Fitgirl => {
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                {
                    let dir = self.downloads_root.join(&title.slug).join("fitgirl");
                    quiky_host::fitgirl::find_repack_dir(&dir).is_some()
                        && !has_aria2_control_files(&dir)
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    false
                }
            }
            InstallerKind::Inno | InstallerKind::Nsis => {
                let package = self.downloads_root.join(&title.slug).join("installer.exe");
                package.is_file()
                    && (title.download_bytes == 0
                        || package
                            .metadata()
                            .is_ok_and(|meta| meta.len() == title.download_bytes))
            }
        }
    }

    pub fn active_installs(&self) -> Vec<ActiveQuikyInstall> {
        let Ok(jobs) = self.jobs.lock() else {
            return Vec::new();
        };
        jobs.values()
            .filter_map(|job| {
                let progress = job.progress.lock().ok()?.clone();
                if !is_busy_phase(progress.phase) {
                    return None;
                }
                Some(ActiveQuikyInstall {
                    slug: progress.slug,
                    title: job.title.title.clone(),
                    game_id: job.game_id.clone(),
                    phase: progress.phase,
                    percent: progress.percent,
                    message: progress.message,
                })
            })
            .collect()
    }

    pub fn active_install_for_game(&self, game_id: &str) -> Option<ActiveQuikyInstall> {
        self.active_installs().into_iter().find(|install| {
            install.game_id.as_deref() == Some(game_id)
                || format!("quiky:{}", install.slug) == game_id
        })
    }

    fn active_progress_and_titles(&self) -> (Vec<QuikyProgressView>, Vec<ResolvedTitle>) {
        let Ok(jobs) = self.jobs.lock() else {
            return (Vec::new(), Vec::new());
        };
        let mut active = Vec::new();
        let mut titles = Vec::new();
        for job in jobs.values() {
            if let Ok(progress) = job.progress.lock()
                && is_busy_phase(progress.phase)
            {
                active.push(progress.clone());
                titles.push(job.title.clone());
            }
        }
        (active, titles)
    }

    fn active_slugs(&self) -> HashSet<String> {
        let Ok(jobs) = self.jobs.lock() else {
            return HashSet::new();
        };
        jobs.iter()
            .filter_map(|(slug, job)| {
                job.progress
                    .lock()
                    .ok()
                    .filter(|progress| is_busy_phase(progress.phase))
                    .map(|_| slug.clone())
            })
            .collect()
    }

    pub fn cache_usage(&self) -> QuikyCacheUsageView {
        let active = self.active_slugs();
        let Ok(entries) = fs::read_dir(&self.downloads_root) else {
            return QuikyCacheUsageView::default();
        };
        let mut usage = QuikyCacheUsageView::default();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == LOG_FILE || name_str == ".DS_Store" {
                continue;
            }
            if active.contains(name_str.as_ref()) {
                usage.active_entries += 1;
                continue;
            }
            let path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            usage.entries += 1;
            if metadata.file_type().is_dir() {
                usage.bytes = usage.bytes.saturating_add(directory_bytes(&path));
            } else {
                usage.bytes = usage.bytes.saturating_add(metadata.len());
            }
        }
        usage
    }

    pub fn clear_cache(&self) -> Result<QuikyCacheUsageView, String> {
        let active = self.active_slugs();
        let entries = match fs::read_dir(&self.downloads_root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(QuikyCacheUsageView::default());
            }
            Err(_) => {
                return Err("The download cache folder could not be read.".into());
            }
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == LOG_FILE || name_str == ".DS_Store" || active.contains(name_str.as_ref())
            {
                continue;
            }
            let path = entry.path();
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    return Err("Some download cache files could not be removed.".into());
                }
            };
            let result = if metadata.file_type().is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            if let Err(error) = result
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err("Some download cache files could not be removed.".into());
            }
        }
        Ok(self.cache_usage())
    }

    pub fn recent_logs(&self, limit: usize) -> Vec<String> {
        let capped = limit.clamp(1, 400);
        let path = self.downloads_root.join(LOG_FILE);
        let Ok(content) = fs::read_to_string(path) else {
            return Vec::new();
        };
        let mut lines: Vec<String> = content
            .lines()
            .rev()
            .filter(|line| !line.trim().is_empty())
            .take(capped)
            .map(ToOwned::to_owned)
            .collect();
        lines.reverse();
        lines
    }
}

// ---------------------------------------------------------------------------
// Catalogue loading and validation
// ---------------------------------------------------------------------------

/// A slug is an opaque identifier chosen by the plugin. It is used as a map
/// key and as a download subdirectory, so it may never contain a separator or
/// a relative segment.
fn valid_slug(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-'))
}

/// The install folder is created under the user's games directory. It must be
/// a single, non-relative, non-hidden path segment.
fn valid_folder_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && !value.starts_with('.')
        && !value.contains('/')
        && !value.contains('\\')
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|character| character.is_ascii_graphic() || character == ' ')
        && !value.contains(':')
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A URL is only usable when it is HTTPS and its host is inside the plugin
/// manifest's declared allowlist. The allowlist was shown to the user at
/// install time; catalogue data cannot widen it.
fn host_allowed(host: &str, allowlist: &[String]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allowlist.iter().any(|domain| {
        let domain = domain.trim().to_ascii_lowercase();
        match domain.strip_prefix("*.") {
            Some(suffix) => host == suffix || host.ends_with(&format!(".{suffix}")),
            None => host == domain,
        }
    })
}

fn url_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|value| !value.is_empty())?;
    // Credentials in a catalogue URL would be an exfiltration channel and are
    // never part of a legitimate download link.
    if authority.contains('@') {
        return None;
    }
    let host = authority.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn read_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.file_type().is_file() || metadata.len() > max_bytes {
        return None;
    }
    fs::read(path).ok()
}

fn read_catalog(plugin: &InstallerPlugin) -> Option<QuikyCatalog> {
    let bytes = read_bounded(&plugin.directory.join(CATALOG_ASSET), MAX_CATALOG_BYTES)?;
    serde_json::from_slice::<QuikyCatalog>(&bytes).ok()
}

fn load_catalog(plugin: &InstallerPlugin) -> Vec<ResolvedTitle> {
    let Some(catalog) = read_catalog(plugin) else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    catalog
        .titles
        .into_iter()
        .take(MAX_CATALOG_TITLES)
        .filter_map(|entry| resolve_title(entry, &plugin.network_domains))
        .filter(|title| {
            let fresh = !seen.contains(&title.slug);
            if fresh {
                seen.push(title.slug.clone());
            }
            fresh
        })
        .collect()
}

fn load_provider(plugin: &InstallerPlugin) -> Option<QuikyProvider> {
    let provider = read_catalog(plugin)?.provider?;
    let host = url_host(&provider.base_url)?;
    host_allowed(&host, &plugin.network_domains).then_some(provider)
}

fn resolve_title(entry: QuikyCatalogTitle, allowlist: &[String]) -> Option<ResolvedTitle> {
    let kind = InstallerKind::parse(&entry.installer_kind)?;
    if !valid_slug(&entry.slug)
        || !valid_folder_name(&entry.folder_name)
        || entry.title.trim().is_empty()
        || entry.title.chars().count() > 128
        || entry.download_bytes > MAX_DOWNLOAD_BYTES
    {
        return None;
    }
    // A direct installer is only accepted with the exact digest and size the
    // plugin promised. A FitGirl entry names a page, not a package: its
    // integrity comes from the torrent and the repack's own MD5 list.
    if kind != InstallerKind::Fitgirl
        && (!valid_sha256(&entry.sha256) || entry.download_bytes == 0)
    {
        return None;
    }
    if kind == InstallerKind::Fitgirl && !entry.sha256.is_empty() && !valid_sha256(&entry.sha256) {
        return None;
    }
    let host = url_host(&entry.url)?;
    if !host_allowed(&host, allowlist) {
        return None;
    }
    Some(ResolvedTitle {
        slug: entry.slug,
        title: entry.title,
        match_titles: entry
            .match_titles
            .into_iter()
            .filter(|value| !value.trim().is_empty() && value.chars().count() <= 128)
            .take(16)
            .collect(),
        url: entry.url,
        sha256: entry.sha256.to_ascii_lowercase(),
        download_bytes: entry.download_bytes,
        installed_bytes: entry.installed_bytes,
        kind,
        folder_name: entry.folder_name,
    })
}

/// A FitGirl search result has a title, not a folder name. Keep the readable
/// title where possible and fall back to a safe single path segment.
fn folder_name_from_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    let mut last_space = false;
    for character in title.chars() {
        if character.is_ascii_graphic() && character != ':' {
            if character == ' ' {
                if !last_space {
                    out.push(' ');
                }
                last_space = true;
            } else {
                out.push(character);
                last_space = false;
            }
        } else if !last_space {
            out.push('-');
            last_space = true;
        }
    }
    let mut value = out.trim_matches([' ', '-', '.']).to_string();
    if value.len() > 96 {
        value.truncate(96);
        value = value.trim_end_matches([' ', '-', '.']).to_string();
    }
    if value.is_empty() || !valid_folder_name(&value) {
        "FitGirl Repack".into()
    } else {
        value
    }
}

fn slugify(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut dash = false;
    for character in value.to_ascii_lowercase().chars() {
        if character.is_ascii_lowercase() || character.is_ascii_digit() {
            out.push(character);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

fn slug_from_page_url(value: &str) -> Option<String> {
    let url = url::Url::parse(value).ok()?;
    let segment = url
        .path_segments()?
        .filter(|segment| !segment.is_empty())
        .next_back()?;
    let slug = slugify(segment);
    (!slug.is_empty()).then_some(slug)
}

fn unique_slug(base: &str, used: &mut std::collections::BTreeSet<String>) -> String {
    let mut base = slugify(base);
    if base.is_empty() {
        base = "fitgirl-repack".into();
    }
    base.truncate(56);
    base = base.trim_matches('-').to_string();
    if base.is_empty() {
        base = "fitgirl-repack".into();
    }
    let mut candidate = base.clone();
    let mut suffix = 2_u32;
    while used.contains(&candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_quiky_status(
    app: AppHandle,
    service: State<'_, Arc<QuikyService>>,
) -> Result<QuikyStatusView, String> {
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || {
        let tools = detect_tools(&app, &service);
        let Some(plugin) = service.plugin() else {
            return QuikyStatusView {
                tools,
                ..QuikyStatusView::unavailable("No installer plugin is installed.")
            };
        };
        if plugin.state != PluginState::Ready {
            return QuikyStatusView {
                tools,
                ..QuikyStatusView::unavailable(&plugin.message)
            };
        }
        let (active, active_titles) = service.active_progress_and_titles();
        let mut seen_slugs = std::collections::BTreeSet::new();
        let mut titles = load_catalog(&plugin)
            .into_iter()
            .map(|title| {
                seen_slugs.insert(title.slug.clone());
                let destination = service.destination(&title.folder_name);
                let installed = is_destination_installed(&destination);
                let cached = !installed && service.has_cached_package(&title);
                QuikyTitleView {
                    slug: title.slug,
                    title: title.title,
                    match_titles: title.match_titles,
                    download_bytes: title.download_bytes,
                    source: match title.kind {
                        InstallerKind::Fitgirl => "fitgirl",
                        InstallerKind::Inno => "inno",
                        InstallerKind::Nsis => "nsis",
                    }
                    .to_string(),
                    installed,
                    cached,
                    install_path: installed.then(|| destination.to_string_lossy().into_owned()),
                }
            })
            .collect::<Vec<_>>();
        for title in active_titles {
            if !seen_slugs.insert(title.slug.clone()) {
                continue;
            }
            let destination = service.destination(&title.folder_name);
            let installed = is_destination_installed(&destination);
            let cached = !installed && service.has_cached_package(&title);
            titles.push(QuikyTitleView {
                slug: title.slug,
                title: title.title,
                match_titles: title.match_titles,
                download_bytes: title.download_bytes,
                source: match title.kind {
                    InstallerKind::Fitgirl => "fitgirl",
                    InstallerKind::Inno => "inno",
                    InstallerKind::Nsis => "nsis",
                }
                .to_string(),
                installed,
                cached,
                install_path: installed.then(|| destination.to_string_lossy().into_owned()),
            });
        }
        QuikyStatusView {
            available: true,
            searchable: is_searchable(search_supported(), load_provider(&plugin).is_some()),
            plugin_name: plugin.name,
            version: plugin.version,
            message: if titles.is_empty() {
                "This plugin does not list any installable title yet.".into()
            } else {
                String::new()
            },
            titles,
            active,
            tools,
        }
    })
    .await
    .map_err(|_| "The installer plugin could not be read.".to_string())
}

/// The hub scraper exists on macOS and Windows; `search_quiky` refuses elsewhere.
fn search_supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

/// What the status announces: the UI must never offer a search the host
/// would refuse, so the platform gates the plugin's own declaration.
fn is_searchable(platform_supported: bool, has_provider: bool) -> bool {
    platform_supported && has_provider
}

/// Search the plugin's declared source and return opaque catalogue entries.
///
/// The WebView sends a query, never a URL. The host scrapes the hub, validates
/// every returned page against the manifest allowlist, and keeps the page URL
/// and future magnet on this side of the IPC boundary.
#[tauri::command]
pub async fn search_quiky(
    query: String,
    service: State<'_, Arc<QuikyService>>,
) -> Result<Vec<QuikyTitleView>, String> {
    let query = query.trim().to_string();
    if query.chars().count() < 2 || query.chars().count() > 80 {
        return Err("Cherche un titre d'au moins deux caractères.".into());
    }
    if query.chars().any(char::is_control) {
        return Err("Cette recherche contient des caractères invalides.".into());
    }

    let service = Arc::clone(&service);
    let (plugin, provider) = tauri::async_runtime::spawn_blocking({
        let service = Arc::clone(&service);
        move || {
            let plugin = service.plugin()?;
            if plugin.state != PluginState::Ready {
                return None;
            }
            let provider = load_provider(&plugin)?;
            Some((plugin, provider))
        }
    })
    .await
    .map_err(|_| "Le plugin installateur n'a pas pu être lu.".to_string())?
    .ok_or_else(|| "Ce plugin ne fournit pas de source consultable.".to_string())?;

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (plugin, provider, service, query);
        return Err("La recherche FitGirl est disponible sur macOS et Windows.".into());
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let allowlist = plugin.network_domains.clone();
            let redirect_allowlist = allowlist.clone();
            let client = reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() >= 4 {
                        return attempt.stop();
                    }
                    let allowed = attempt.url().scheme() == "https"
                        && attempt
                            .url()
                            .host_str()
                            .is_some_and(|host| host_allowed(host, &redirect_allowlist));
                    if allowed {
                        attempt.follow()
                    } else {
                        attempt.stop()
                    }
                }))
                .build()
                .map_err(|_| "Le client de recherche n'a pas pu démarrer.".to_string())?;

            let hub = quiky_host::search::Hub::new(
                if provider.id.is_empty() {
                    provider.name.clone()
                } else {
                    provider.id.clone()
                },
                provider.base_url,
            );
            let hits = quiky_host::search::search_game_pages(&client, &hub, &query, 12)
                .map_err(|error| error.to_string())?;

            let catalog = load_catalog(&plugin);
            let mut used = catalog
                .iter()
                .map(|title| title.slug.clone())
                .collect::<std::collections::BTreeSet<_>>();
            let mut dynamic = service
                .dynamic_titles
                .lock()
                .map_err(|_| "Le catalogue de recherche est indisponible.".to_string())?;
            used.extend(dynamic.keys().cloned());
            if dynamic.len() > 256 {
                dynamic.clear();
            }

            let mut views = Vec::new();
            for hit in hits {
                if hit.title.trim().is_empty() || hit.title.chars().count() > 128 {
                    continue;
                }
                let normalized = hit.url.trim_end_matches('/');
                let existing = catalog
                    .iter()
                    .find(|title| {
                        title.kind == InstallerKind::Fitgirl
                            && title.url.trim_end_matches('/') == normalized
                    })
                    .or_else(|| {
                        dynamic.values().find(|title| {
                            title.kind == InstallerKind::Fitgirl
                                && title.url.trim_end_matches('/') == normalized
                        })
                    });
                let title = if let Some(existing) = existing {
                    existing.clone()
                } else {
                    let base = slug_from_page_url(&hit.url)
                        .unwrap_or_else(|| slugify(&hit.title));
                    let slug = unique_slug(&base, &mut used);
                    let folder_name = folder_name_from_title(&hit.title);
                    let title = ResolvedTitle {
                        slug,
                        title: hit.title.clone(),
                        match_titles: vec![hit.title],
                        url: hit.url,
                        sha256: String::new(),
                        download_bytes: 0,
                        installed_bytes: 0,
                        kind: InstallerKind::Fitgirl,
                        folder_name,
                    };
                    dynamic.insert(title.slug.clone(), title.clone());
                    title
                };
                let destination = service.destination(&title.folder_name);
                let installed = is_destination_installed(&destination);
                let cached = !installed && service.has_cached_package(&title);
                views.push(QuikyTitleView {
                    slug: title.slug,
                    title: title.title,
                    match_titles: title.match_titles,
                    download_bytes: title.download_bytes,
                    source: "fitgirl".into(),
                    installed,
                    cached,
                    install_path: installed.then(|| destination.to_string_lossy().into_owned()),
                });
            }
            Ok(views)
        })
        .await
        .map_err(|_| "La recherche FitGirl n'a pas abouti.".to_string())?
    }
}

#[tauri::command]
pub fn cancel_quiky_install(
    slug: String,
    service: State<'_, Arc<QuikyService>>,
) -> Result<(), String> {
    let Some(job) = service.job(&slug) else {
        return Ok(());
    };
    job.cancelled.store(true, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub async fn get_quiky_cache_usage(
    service: State<'_, Arc<QuikyService>>,
) -> Result<QuikyCacheUsageView, String> {
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.cache_usage())
        .await
        .map_err(|_| "The download cache could not be measured.".to_string())
}

#[tauri::command]
pub async fn clear_quiky_cache(
    service: State<'_, Arc<QuikyService>>,
) -> Result<QuikyCacheUsageView, String> {
    let service = Arc::clone(&service);
    tauri::async_runtime::spawn_blocking(move || service.clear_cache())
        .await
        .map_err(|_| "The download cache could not be cleared.".to_string())?
}

#[tauri::command]
pub async fn get_quiky_logs(
    limit: Option<usize>,
    service: State<'_, Arc<QuikyService>>,
) -> Result<Vec<String>, String> {
    let service = Arc::clone(&service);
    let limit = limit.unwrap_or(200);
    tauri::async_runtime::spawn_blocking(move || service.recent_logs(limit))
        .await
        .map_err(|_| "The installer logs could not be read.".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuikyInstallableTool {
    Innoextract,
    Aria2,
}

impl QuikyInstallableTool {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "innoextract" => Some(Self::Innoextract),
            "aria2" => Some(Self::Aria2),
            _ => None,
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn formula(self) -> &'static str {
        match self {
            Self::Innoextract => "innoextract",
            Self::Aria2 => "aria2",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Innoextract => "innoextract",
            Self::Aria2 => "aria2",
        }
    }

    fn is_required_on_host(self) -> bool {
        match self {
            Self::Innoextract => cfg!(target_os = "macos"),
            Self::Aria2 => true,
        }
    }

    fn is_present(self, tools: &QuikyToolsView) -> bool {
        match self {
            Self::Innoextract => tools.innoextract,
            Self::Aria2 => tools.aria2,
        }
    }
}

struct ToolInstallGuard(Arc<QuikyService>);

impl Drop for ToolInstallGuard {
    fn drop(&mut self) {
        self.0
            .tool_install_in_progress
            .store(false, Ordering::Release);
    }
}

#[tauri::command]
pub async fn install_quiky_tool(
    app: AppHandle,
    tool: String,
    service: State<'_, Arc<QuikyService>>,
) -> Result<QuikyToolsView, String> {
    let tool = QuikyInstallableTool::parse(&tool)
        .ok_or_else(|| "This tool cannot be installed automatically.".to_string())?;
    let service = Arc::clone(&service);
    if service
        .tool_install_in_progress
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("A tool installation is already running.".into());
    }
    let _guard = ToolInstallGuard(Arc::clone(&service));

    let current = {
        let app = app.clone();
        let service = Arc::clone(&service);
        tauri::async_runtime::spawn_blocking(move || detect_tools(&app, &service))
            .await
            .map_err(|_| "The tool check did not finish.".to_string())?
    };
    if !tool.is_required_on_host() || tool.is_present(&current) {
        return Ok(current);
    }

    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        let service = Arc::clone(&service);
        tauri::async_runtime::spawn_blocking(move || {
            install_tool_homebrew_blocking(Some(&app), &service, tool)
        })
        .await
        .map_err(|_| "The tool installation did not finish.".to_string())??;
    }

    #[cfg(target_os = "windows")]
    {
        match tool {
            QuikyInstallableTool::Aria2 => install_windows_aria2(&app, &service).await?,
            QuikyInstallableTool::Innoextract => return Ok(current),
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        return Err(format!(
            "Automatic install is available on macOS and Windows. Install {} with your system package manager.",
            tool.display_name()
        ));
    }

    let updated = {
        let app = app.clone();
        let service = Arc::clone(&service);
        tauri::async_runtime::spawn_blocking(move || detect_tools(&app, &service))
            .await
            .map_err(|_| "The tool verification did not finish.".to_string())?
    };
    if !tool.is_present(&updated) {
        return Err(format!(
            "Installation finished, but {} was still not found.",
            tool.display_name()
        ));
    }
    Ok(updated)
}

#[tauri::command]
pub async fn start_quiky_install(
    app: AppHandle,
    slug: String,
    game_id: Option<String>,
    service: State<'_, Arc<QuikyService>>,
) -> Result<(), String> {
    // Asking for a game to be installed is a gesture about a plugin, so the
    // compile cache may open from here on — unlike `get_quiky_status`, which the
    // Store page calls merely by being rendered. See
    // `plugin_compile_cache::permit`.
    crate::plugin_compile_cache::permit();
    let service = Arc::clone(&service);
    let plugin = {
        let service = Arc::clone(&service);
        tauri::async_runtime::spawn_blocking(move || service.plugin())
            .await
            .map_err(|_| "The installer plugin could not be read.".to_string())?
    }
    .ok_or_else(|| "No installer plugin is installed.".to_string())?;
    if plugin.state != PluginState::Ready {
        return Err(plugin.message);
    }
    let title = load_catalog(&plugin)
        .into_iter()
        .find(|candidate| candidate.slug == slug)
        .or_else(|| service.dynamic_title(&slug))
        .ok_or_else(|| "This title is not part of the installer catalogue.".to_string())?;

    // Refuse an install that cannot fit before spending the bandwidth on it.
    let required = title
        .download_bytes
        .saturating_add(title.installed_bytes)
        .saturating_add(512 * 1024 * 1024);
    let available = free_disk_bytes(&service.games_root);
    if available > 0 && available < required {
        return Err(format!(
            "Il manque de l'espace disque : {} nécessaires, {} disponibles.",
            human_bytes(required),
            human_bytes(available)
        ));
    }

    // Fail fast before spending gigabytes of bandwidth if required host tools
    // (Wine/Whisky and innoextract on macOS, plus aria2 when not cached) are missing.
    let preflight_app = app.clone();
    let preflight_service = Arc::clone(&service);
    let preflight_title = title.clone();
    let preflight_error = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(not(target_os = "windows"))]
        if detect_installer_wine(&preflight_app).is_none() {
            return Some(missing_wine_message(preflight_title.kind));
        }
        #[cfg(target_os = "windows")]
        let _ = &preflight_app;

        #[cfg(target_os = "macos")]
        if preflight_title.kind == InstallerKind::Fitgirl
            && quiky_host::extract::find_innoextract().is_none()
        {
            return Some(
                "innoextract is required to unpack FitGirl repacks. Install it from Settings › Plugins › Quiky or with `brew install innoextract` and try again."
                    .to_string(),
            );
        }

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if preflight_title.kind == InstallerKind::Fitgirl
            && !preflight_service.has_cached_package(&preflight_title)
            && find_aria2_for_service(&preflight_service).is_none()
        {
            return Some(missing_aria2_message());
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let _ = &preflight_service;
        None
    })
    .await
    .map_err(|_| "The installer prerequisites check could not finish.".to_string())?;
    if let Some(error) = preflight_error {
        return Err(error);
    }

    let cancelled = Arc::new(AtomicBool::new(false));
    let normalized_url = title.url.trim_end_matches('/');
    {
        let mut jobs = service
            .jobs
            .lock()
            .map_err(|_| "The installer is busy.".to_string())?;
        let already_running = jobs.values().any(|existing| {
            let same_target = existing.title.slug == slug
                || existing.title.url.trim_end_matches('/') == normalized_url;
            same_target
                && existing
                    .progress
                    .lock()
                    .is_ok_and(|progress| is_busy_phase(progress.phase))
        });
        if already_running {
            return Err("This game is already being installed.".into());
        }
        jobs.insert(
            slug.clone(),
            Arc::new(InstallJob {
                title: title.clone(),
                game_id: game_id.clone(),
                cancelled: Arc::clone(&cancelled),
                progress: Mutex::new(QuikyProgressView {
                    slug: slug.clone(),
                    title: title.title.clone(),
                    game_id: game_id.clone(),
                    phase: "queued",
                    percent: 0,
                    message: "Preparing…".into(),
                    install_path: None,
                }),
            }),
        );
    }
    publish(
        &app,
        &service,
        &title.slug,
        "queued",
        0,
        "Preparing…".into(),
        None,
    );

    let job_app = app.clone();
    let job_service = Arc::clone(&service);
    tauri::async_runtime::spawn(async move {
        let outcome = run_install(
            &job_app,
            &job_service,
            &title,
            game_id.as_deref(),
            &cancelled,
        )
        .await;
        match outcome {
            Ok(path) => publish(
                &job_app,
                &job_service,
                &title.slug,
                "installed",
                100,
                "Installed.".into(),
                Some(path.to_string_lossy().into_owned()),
            ),
            Err(error) if cancelled.load(Ordering::Acquire) => publish(
                &job_app,
                &job_service,
                &title.slug,
                "cancelled",
                0,
                error,
                None,
            ),
            Err(error) => publish(
                &job_app,
                &job_service,
                &title.slug,
                "failed",
                0,
                error,
                None,
            ),
        }
    });
    Ok(())
}

fn publish(
    app: &AppHandle,
    service: &QuikyService,
    slug: &str,
    phase: &'static str,
    percent: u8,
    message: String,
    install_path: Option<String>,
) {
    append_log_entry(
        Some(app),
        service,
        &format!("[{phase}] {slug} {percent}% {message}"),
    );
    let (title, game_id) = service
        .job(slug)
        .map(|job| (job.title.title.clone(), job.game_id.clone()))
        .unwrap_or_else(|| (slug.to_string(), None));
    let view = QuikyProgressView {
        slug: slug.to_string(),
        title,
        game_id,
        phase,
        percent: percent.min(100),
        message,
        install_path,
    };
    if let Some(job) = service.job(slug)
        && let Ok(mut progress) = job.progress.lock()
    {
        *progress = view.clone();
    }
    let _ = app.emit_to(MAIN_WINDOW_LABEL, QUIKY_PROGRESS_EVENT, view);
}

/// The installation log. Orivo keeps one rolling file so a failed install can
/// be diagnosed after the fact without re-running it, mirroring the
/// `install_log.txt` the original PowerShell tool wrote.
const LOG_FILE: &str = "quiky-install.log";
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

fn append_log_entry(app: Option<&AppHandle>, service: &QuikyService, line: &str) {
    let path = service.downloads_root.join(LOG_FILE);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    // A log that grows without bound is a log nobody reads. Rotating on size
    // keeps the most recent run whole rather than truncating mid-install.
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.1"));
    }
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    let entry = format!("{seconds} {line}");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{entry}");
    }
    if let Some(app) = app {
        let _ = app.emit_to(MAIN_WINDOW_LABEL, QUIKY_LOG_EVENT, entry);
    }
}

#[cfg(test)]
fn append_log(service: &QuikyService, line: &str) {
    append_log_entry(None, service, line);
}

/// Free space on the volume that holds the games folder. A repack that cannot
/// fit should be refused before the download, not after it.
fn free_disk_bytes(path: &Path) -> u64 {
    let mut probe = path.to_path_buf();
    // The folder may not exist yet on a first run; walk up to a real ancestor.
    while !probe.exists() {
        match probe.parent() {
            Some(parent) => probe = parent.to_path_buf(),
            None => return 0,
        }
    }
    free_space_of_existing(&probe)
}

/// The volume query, per family. Both answer in bytes available to this user,
/// which is the number the pre-flight check needs: a quota can leave a volume
/// with plenty of raw free space and still refuse the write.
#[cfg(unix)]
fn free_space_of_existing(probe: &Path) -> u64 {
    let Ok(encoded) = std::ffi::CString::new(probe.as_os_str().as_encoded_bytes()) else {
        return 0;
    };
    // SAFETY: `statfs` only reads through the NUL-terminated path above and
    // fills the caller-owned struct, which is zeroed before the call.
    unsafe {
        let mut stats: libc::statfs = std::mem::zeroed();
        if libc::statfs(encoded.as_ptr(), &mut stats) != 0 {
            return 0;
        }
        (stats.f_bavail as u64).saturating_mul(stats.f_bsize as u64)
    }
}

#[cfg(windows)]
fn free_space_of_existing(probe: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    // A directory path is enough: the call reports on the volume holding it.
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available: u64 = 0;
    // SAFETY: the path is NUL-terminated above and only read; the one output
    // pointer is a live local, and the two totals are opted out of with null.
    let queried = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if queried == 0 { 0 } else { available }
}

// ---------------------------------------------------------------------------
// Download
// ---------------------------------------------------------------------------

async fn run_install(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    store_game_id: Option<&str>,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let package = download_package(app, service, title, cancelled).await?;
    let service = Arc::clone(service);
    let title = title.clone();
    let cancelled = Arc::clone(cancelled);
    let app = app.clone();
    let store_game_id = store_game_id.map(str::to_owned);
    tauri::async_runtime::spawn_blocking(move || {
        extract_package(
            &app,
            &service,
            &title,
            &package,
            store_game_id.as_deref(),
            &cancelled,
        )
    })
    .await
    .map_err(|_| "The installation did not finish.".to_string())?
}

async fn download_package(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    if title.kind == InstallerKind::Fitgirl {
        return download_fitgirl_package(app, service, title, cancelled).await;
    }
    let directory = service.downloads_root.join(&title.slug);
    fs::create_dir_all(&directory)
        .map_err(|_| "The download folder is unavailable.".to_string())?;
    let package = directory.join("setup.exe");

    // A previously completed, digest-matching download is reused rather than
    // re-fetched. This makes a cancelled or failed install cheap to retry.
    if fs::metadata(&package).is_ok_and(|meta| meta.len() == title.download_bytes)
        && file_digest(&package).is_some_and(|digest| digest == title.sha256)
    {
        publish(
            app,
            service,
            &title.slug,
            "downloading",
            100,
            "Already downloaded.".into(),
            None,
        );
        return Ok(package);
    }

    publish(
        app,
        service,
        &title.slug,
        "downloading",
        0,
        "Starting the download…".into(),
        None,
    );

    let allowlist = title_allowlist(service, title);
    let temporary = directory.join("setup.exe.part");
    let total = title.download_bytes;
    fetch_verified_package(
        &title.url,
        &title.sha256,
        total,
        &allowlist,
        &temporary,
        cancelled,
        &mut |written| {
            publish(
                app,
                service,
                &title.slug,
                "downloading",
                percentage(written, total),
                format!(
                    "Downloading {} of {}",
                    human_bytes(written),
                    human_bytes(total)
                ),
                None,
            );
        },
    )
    .await?;
    fs::rename(&temporary, &package)
        .map_err(|_| "The verified package could not be stored.".to_string())?;
    publish(
        app,
        service,
        &title.slug,
        "downloading",
        100,
        "Download verified.".into(),
        None,
    );
    Ok(package)
}

/// A FitGirl install starts from a page, not a package: scrape the magnet,
/// download the torrent with aria2, then verify the repack's own MD5 list.
/// Every step stays in the host; the plugin supplied only the page URL.
async fn download_fitgirl_package(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let app = app.clone();
    let service = Arc::clone(service);
    let title = title.clone();
    let cancelled = Arc::clone(cancelled);
    tauri::async_runtime::spawn_blocking(move || {
        download_fitgirl_blocking(&app, &service, &title, &cancelled)
    })
    .await
    .map_err(|_| "The FitGirl download did not finish.".to_string())?
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn download_fitgirl_blocking(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let allowlist = title_allowlist(service, title);
    if !url_host(&title.url).is_some_and(|host| host_allowed(&host, &allowlist)) {
        return Err("This FitGirl page is outside the plugin's declared domains.".into());
    }

    let directory = service.downloads_root.join(&title.slug).join("fitgirl");
    fs::create_dir_all(&directory)
        .map_err(|_| "The FitGirl download folder is unavailable.".to_string())?;

    // Check for an already-complete repack on disk *before* scraping the
    // FitGirl webpage: retrying extraction after a missing-tool error should
    // not wait ~30s on network scraping when the files are already verified.
    if !has_aria2_control_files(&directory)
        && let Some(repack) = quiky_host::fitgirl::find_repack_dir(&directory)
    {
        publish(
            app,
            service,
            &title.slug,
            "downloading",
            99,
            "Verifying cached repack…".into(),
            None,
        );
        if let Ok(checked) = quiky_host::fitgirl::verify_bins_md5(&repack)
            && checked > 0
        {
            publish(
                app,
                service,
                &title.slug,
                "downloading",
                100,
                "Already downloaded and verified.".into(),
                None,
            );
            return Ok(repack);
        }
    }

    publish(
        app,
        service,
        &title.slug,
        "downloading",
        0,
        "Reading the FitGirl page…".into(),
        None,
    );
    let redirect_allowlist = allowlist.clone();
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 4 {
                return attempt.stop();
            }
            let allowed = attempt.url().scheme() == "https"
                && attempt
                    .url()
                    .host_str()
                    .is_some_and(|host| host_allowed(host, &redirect_allowlist));
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| "The FitGirl client could not start.".to_string())?;
    let links = quiky_host::scrape::scrape_game_page(&client, &title.url)?;
    let source = links.magnet.as_deref().or(links.torrent.as_deref());
    let Some(source) = source else {
        return Err(if links.direct.is_some() {
            "This repack only offers hoster links; Quiky needs a magnet or torrent.".into()
        } else {
            "No magnet or torrent was found on this FitGirl page.".into()
        });
    };
    if !source.starts_with("magnet:")
        && !url_host(source).is_some_and(|host| host_allowed(&host, &allowlist))
    {
        return Err("This torrent is outside the plugin's declared domains.".into());
    }

    let aria2 = find_aria2_for_service(service).ok_or_else(missing_aria2_message)?;
    publish(
        app,
        service,
        &title.slug,
        "downloading",
        1,
        "Starting aria2…".into(),
        None,
    );
    let ok = quiky_host::download::run_aria2_with_progress(
        &aria2,
        source,
        &directory,
        Some(cancelled),
        |percent, written, total| {
            let message = if total > 0 {
                format!("Downloading {} of {}", human_bytes(written), human_bytes(total))
            } else {
                format!("Downloading {}", human_bytes(written))
            };
            publish(
                app,
                service,
                &title.slug,
                "downloading",
                percent.max(1),
                message,
                None,
            );
        },
    )?;
    if !ok {
        if cancelled.load(Ordering::Acquire) {
            return Err("Installation cancelled.".into());
        }
        return Err("aria2 could not download this repack.".into());
    }

    let repack = quiky_host::fitgirl::find_repack_dir(&directory)
        .ok_or_else(|| "The downloaded folder does not contain a FitGirl repack.".to_string())?;
    let checked = quiky_host::fitgirl::verify_bins_md5(&repack).map_err(|error| error.to_string())?;
    if checked == 0 {
        return Err("The repack does not include its MD5 list; refusing to extract it.".into());
    }
    publish(
        app,
        service,
        &title.slug,
        "downloading",
        100,
        format!("Download verified ({checked} archives)."),
        None,
    );
    Ok(repack)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn download_fitgirl_blocking(
    _app: &AppHandle,
    _service: &Arc<QuikyService>,
    _title: &ResolvedTitle,
    _cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    Err("FitGirl installs are available on macOS and Windows.".into())
}

/// The whole network surface, in one place: the allowlist is re-checked on
/// every redirect hop, the stream is bounded, and the file is only accepted
/// when both its length and its SHA-256 match the catalogue entry.
async fn fetch_verified_package(
    url: &str,
    expected_sha256: &str,
    expected_bytes: u64,
    allowlist: &[String],
    temporary: &Path,
    cancelled: &AtomicBool,
    on_progress: &mut (dyn FnMut(u64) + Send),
) -> Result<(), String> {
    let redirect_allowlist = allowlist.to_vec();
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        // Every redirect hop is re-checked against the manifest allowlist, so
        // a moved asset cannot silently pull bytes from another host.
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 6 {
                return attempt.stop();
            }
            let allowed = attempt.url().scheme() == "https"
                && attempt
                    .url()
                    .host_str()
                    .is_some_and(|host| host_allowed(host, &redirect_allowlist));
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|_| "The download client could not start.".to_string())?;

    if !url_host(url).is_some_and(|host| host_allowed(&host, allowlist)) {
        return Err("This download is outside the plugin's declared domains.".into());
    }
    if expected_bytes == 0 || expected_bytes > MAX_DOWNLOAD_BYTES {
        return Err("This package is larger than Orivo allows.".into());
    }

    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "The download could not start.".to_string())?;
    if !response.status().is_success() {
        return Err("The download source rejected the request.".into());
    }
    if response
        .content_length()
        .is_some_and(|length| length != expected_bytes)
    {
        return Err("The package size does not match its catalogue entry.".into());
    }

    if let Some(parent) = temporary.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| "The download folder is unavailable.".to_string())?;
    }
    let mut file =
        fs::File::create(temporary).map_err(|_| "The download file is unavailable.".to_string())?;
    let mut digest = Sha256::new();
    let mut written = 0_u64;
    let mut last_tick = Instant::now();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if cancelled.load(Ordering::Acquire) {
            let _ = fs::remove_file(temporary);
            return Err("Installation cancelled.".into());
        }
        let chunk = chunk.map_err(|_| "The download was interrupted.".to_string())?;
        written = written.saturating_add(chunk.len() as u64);
        if written > expected_bytes {
            let _ = fs::remove_file(temporary);
            return Err("The package is larger than its catalogue entry.".into());
        }
        digest.update(&chunk);
        file.write_all(&chunk)
            .map_err(|_| "The download could not be written to disk.".to_string())?;
        if last_tick.elapsed() >= PROGRESS_INTERVAL {
            last_tick = Instant::now();
            on_progress(written);
        }
    }
    file.flush()
        .and_then(|()| file.sync_all())
        .map_err(|_| "The download could not be completed.".to_string())?;
    drop(file);

    if written != expected_bytes {
        let _ = fs::remove_file(temporary);
        return Err("The package size does not match its catalogue entry.".into());
    }
    if format!("{:x}", digest.finalize()) != expected_sha256 {
        let _ = fs::remove_file(temporary);
        return Err("The package failed its integrity check.".into());
    }
    Ok(())
}

fn title_allowlist(service: &QuikyService, title: &ResolvedTitle) -> Vec<String> {
    service
        .plugin()
        .map(|plugin| plugin.network_domains)
        .unwrap_or_else(|| url_host(&title.url).into_iter().collect())
}

// ---------------------------------------------------------------------------
// Extraction through Wine, with no visible window
// ---------------------------------------------------------------------------

fn extract_package(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    package: &Path,
    store_game_id: Option<&str>,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    if title.kind == InstallerKind::Fitgirl {
        return extract_fitgirl_package(
            app,
            service,
            title,
            package,
            store_game_id,
            cancelled,
        );
    }
    #[cfg(target_os = "windows")]
    {
        return extract_native_windows_installer(
            app,
            service,
            title,
            package,
            None,
            store_game_id,
            cancelled,
        );
    }
    #[cfg(not(target_os = "windows"))]
    {
        publish(
            app,
            service,
            &title.slug,
            "extracting",
            0,
            "Preparing the Windows runtime…".into(),
            None,
        );

        let wine = detect_installer_wine(app).ok_or_else(|| missing_wine_message(title.kind))?;
        // A prefix that already records this game makes the installer run its
        // "remove the previous version" path, which fails and raises a modal the
        // user has to click. Every install therefore starts from a virgin prefix,
        // one per title, so the installer only ever sees a clean machine.
        let profile_id = format!("{INSTALLER_PROFILE_ID}-{}", title.slug);
        let stale = service.wine_prefix_root.join(&profile_id);
        if stale.exists() {
            stop_wineserver(&wine, &stale);
            let _ = fs::remove_dir_all(&stale);
        }
        let prefix =
            wine_runner::ensure_managed_profile_prefix(&service.wine_prefix_root, &profile_id)
                .map_err(|_| "The Windows runtime could not be prepared.".to_string())?;
        bootstrap_prefix(&wine, &prefix, cancelled)?;

        let destination = service.destination(&title.folder_name);
        // Leftover files from a failed attempt would let the installer skip work
        // and report success over a half-written game.
        let _ = fs::remove_dir_all(&destination);
        fs::create_dir_all(&destination)
            .map_err(|_| "The games folder could not be created.".to_string())?;
        let marker = destination.join(INSTALLING_MARKER);
        let _ = fs::write(&marker, b"");
        let windows_destination = windows_path(&destination)
            .ok_or_else(|| "The games folder is outside the Windows view.".to_string())?;

        // Headless first: with no graphics driver the installer cannot draw
        // anything at all. The Mac driver is only used as a fallback for
        // installers that refuse to run without a display, and even then the
        // silent switches below mean no window is created.
        let mut last_error = String::new();
        for attempt in 0..2 {
            if cancelled.load(Ordering::Acquire) {
                stop_wineserver(&wine, &prefix);
                let _ = fs::remove_dir_all(&destination);
                return Err("Installation cancelled.".into());
            }
            // A wineserver left over from an earlier attempt owns the prefix and
            // makes the next `wine` invocation block instead of running.
            stop_wineserver(&wine, &prefix);
            if attempt == 0 {
                set_graphics_driver(&wine, &prefix, false);
            }
            match run_installer(
                app,
                service,
                title,
                &wine,
                &prefix,
                package,
                &windows_destination,
                &destination,
                cancelled,
            ) {
                Ok(()) => {
                    let _ = fs::remove_file(&marker);
                    if directory_has_content(&destination) {
                        stop_wineserver(&wine, &prefix);
                        // An installed game that is not in the library would leave
                        // the user with files and no way to launch them.
                        if let Some(executable) = primary_executable(&destination) {
                            let _ = crate::register_installed_game(
                                app,
                                executable,
                                store_game_id,
                                Some(&title.title),
                            );
                        }
                        return Ok(destination);
                    }
                    let _ = fs::write(&marker, b"");
                    last_error = "The installer produced no files.".into();
                }
                Err(error) => {
                    if cancelled.load(Ordering::Acquire) {
                        stop_wineserver(&wine, &prefix);
                        let _ = fs::remove_dir_all(&destination);
                        return Err("Installation cancelled.".into());
                    }
                    last_error = error;
                }
            }
        }
        stop_wineserver(&wine, &prefix);
        let _ = fs::remove_dir_all(&destination);
        Err(last_error)
    }
}

/// Silent switches passed to a native Windows installer (`setup.exe`).
#[cfg(any(target_os = "windows", test))]
fn native_windows_installer_args(kind: InstallerKind, destination: &Path) -> Vec<String> {
    let target = destination.display();
    match kind {
        InstallerKind::Inno => vec![
            "/VERYSILENT".into(),
            "/SUPPRESSMSGBOXES".into(),
            "/NORESTART".into(),
            "/SP-".into(),
            format!("/DIR={target}"),
        ],
        InstallerKind::Nsis => vec!["/S".into(), format!("/D={target}")],
        InstallerKind::Fitgirl => vec![
            "/VERYSILENT".into(),
            "/SUPPRESSMSGBOXES".into(),
            "/NORESTART".into(),
            "/NOCANCEL".into(),
            "/SP-".into(),
            format!("/DIR={target}"),
        ],
    }
}

#[cfg(target_os = "windows")]
fn extract_native_windows_installer(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    setup: &Path,
    repack_dir: Option<&Path>,
    store_game_id: Option<&str>,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_ELEVATION_REQUIRED, STILL_ACTIVE},
        System::Threading::{
            GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
        },
        UI::Shell::{
            SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        },
    };

    enum WindowsInstallerChild {
        Direct(std::process::Child),
        Elevated(OwnedHandle),
    }

    impl WindowsInstallerChild {
        fn try_wait(&mut self) -> Result<Option<bool>, String> {
            match self {
                Self::Direct(child) => match child.try_wait() {
                    Ok(Some(status)) => Ok(Some(status.success())),
                    Ok(None) => Ok(None),
                    Err(_) => Err("The installer stopped unexpectedly.".into()),
                },
                Self::Elevated(handle) => {
                    const WAIT_OBJECT_0: u32 = 0;
                    // SAFETY: `handle` is owned for the lifetime of `self`.
                    let state = unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) };
                    if state != WAIT_OBJECT_0 {
                        return Ok(None);
                    }
                    let mut exit_code: u32 = 0;
                    // SAFETY: `handle` is valid and `exit_code` is a live local.
                    let queried =
                        unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut exit_code) };
                    if queried == 0 || exit_code == STILL_ACTIVE as u32 {
                        return Ok(Some(false));
                    }
                    Ok(Some(exit_code == 0))
                }
            }
        }

        fn kill(&mut self) {
            match self {
                Self::Direct(child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Self::Elevated(handle) => {
                    // SAFETY: best-effort termination of the child handle owned by `self`.
                    unsafe {
                        TerminateProcess(handle.as_raw_handle(), 1);
                    }
                }
            }
        }
    }

    fn quote_windows_arg(arg: &str) -> String {
        // NSIS requires `/D=...` to stay unquoted at the end of the command line.
        if arg.starts_with("/D=") || !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        format!("\"{}\"", arg.replace('"', "\\\""))
    }

    fn spawn_elevated_installer(
        setup: &Path,
        args: &[String],
        work_dir: Option<&Path>,
    ) -> Result<OwnedHandle, String> {
        const SW_HIDE: i32 = 0;
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let file: Vec<u16> = setup.as_os_str().encode_wide().chain(Some(0)).collect();
        let joined = args
            .iter()
            .map(|arg| quote_windows_arg(arg))
            .collect::<Vec<_>>()
            .join(" ");
        let params: Vec<u16> = joined.encode_utf16().chain(Some(0)).collect();
        let dir_wide: Option<Vec<u16>> =
            work_dir.map(|dir| dir.as_os_str().encode_wide().chain(Some(0)).collect());

        // SAFETY: zeroed POD struct populated before calling `ShellExecuteExW`.
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.lpDirectory = dir_wide.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        info.nShow = SW_HIDE;

        // SAFETY: all wide buffers outlive the call.
        if unsafe { ShellExecuteExW(&mut info) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                return Err("Administrator permission was declined.".into());
            }
            return Err(format!("The installer could not be started: {error}"));
        }
        if info.hProcess.is_null() {
            return Err("The installer started, but its process could not be tracked.".into());
        }
        // SAFETY: `ShellExecuteExW` returned a fresh owned process handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(info.hProcess) })
    }

    publish(
        app,
        service,
        &title.slug,
        "extracting",
        0,
        "Starting the installer…".into(),
        None,
    );

    let destination = service.destination(&title.folder_name);
    let _ = fs::remove_dir_all(&destination);
    fs::create_dir_all(&destination)
        .map_err(|_| "The games folder could not be created.".to_string())?;
    let marker = destination.join(INSTALLING_MARKER);
    let _ = fs::write(&marker, b"");

    let args = native_windows_installer_args(title.kind, &destination);
    let work_dir = repack_dir.or_else(|| setup.parent());

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(setup);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Avoid triggering Windows' heuristic UAC prompt for `setup.exe` when
        // installing into a user-writable folder.
        .env("__COMPAT_LAYER", "RunAsInvoker")
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = work_dir {
        command.current_dir(dir);
    }

    let mut child = match command.spawn() {
        Ok(child) => WindowsInstallerChild::Direct(child),
        Err(error) if error.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED as i32) => {
            match spawn_elevated_installer(setup, &args, work_dir) {
                Ok(handle) => WindowsInstallerChild::Elevated(handle),
                Err(elevate_error) => {
                    let _ = fs::remove_dir_all(&destination);
                    return Err(elevate_error);
                }
            }
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&destination);
            return Err(format!("The installer could not be started: {error}"));
        }
    };

    let expected = if title.installed_bytes > 0 {
        title.installed_bytes
    } else if title.download_bytes > 0 {
        title.download_bytes.saturating_mul(3)
    } else if let Some(repack) = repack_dir {
        directory_bytes(repack).saturating_mul(2)
    } else {
        0
    };
    let deadline = Instant::now() + INSTALLER_TIMEOUT;
    loop {
        if cancelled.load(Ordering::Acquire) {
            child.kill();
            let _ = fs::remove_dir_all(&destination);
            return Err("Installation cancelled.".into());
        }
        match child.try_wait() {
            Ok(Some(true)) => break,
            Ok(Some(false)) => {
                let _ = fs::remove_dir_all(&destination);
                return Err("The installer could not unpack this package.".into());
            }
            Err(error) => {
                let _ = fs::remove_dir_all(&destination);
                return Err(error);
            }
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            child.kill();
            let _ = fs::remove_dir_all(&destination);
            return Err("The installer took too long and was stopped.".into());
        }
        let written = directory_bytes(&destination);
        publish(
            app,
            service,
            &title.slug,
            "extracting",
            percentage(written, expected).min(97),
            format!("Extracting {}", human_bytes(written)),
            None,
        );
        thread::sleep(PROGRESS_INTERVAL);
    }

    let _ = fs::remove_file(&marker);
    if !directory_has_content(&destination) {
        let _ = fs::remove_dir_all(&destination);
        return Err("The installer produced no files.".into());
    }
    if let Some(executable) = primary_executable(&destination) {
        let _ = crate::register_installed_game(
            app,
            executable,
            store_game_id,
            Some(&title.title),
        );
    }
    Ok(destination)
}

#[cfg(target_os = "macos")]
fn extract_fitgirl_package(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    repack: &Path,
    store_game_id: Option<&str>,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    publish(
        app,
        service,
        &title.slug,
        "extracting",
        0,
        "Preparing the FitGirl extractor…".into(),
        None,
    );

    let wine = detect_installer_wine(app).ok_or_else(|| missing_wine_message(title.kind))?;
    let profile_id = format!("{INSTALLER_PROFILE_ID}-fitgirl-{}", title.slug);
    let stale = service.wine_prefix_root.join(&profile_id);
    if stale.exists() {
        stop_wineserver(&wine, &stale);
        let _ = fs::remove_dir_all(&stale);
    }
    let prefix = wine_runner::ensure_managed_profile_prefix(&service.wine_prefix_root, &profile_id)
        .map_err(|_| "The Windows runtime could not be prepared.".to_string())?;
    bootstrap_prefix(&wine, &prefix, cancelled)?;

    let destination = service.destination(&title.folder_name);
    let _ = fs::remove_dir_all(&destination);
    fs::create_dir_all(&destination)
        .map_err(|_| "The games folder could not be created.".to_string())?;
    // Leave a marker while extracting so a crash or restart mid-install never
    // tricks Orivo into treating half-unpacked files as an installed game.
    let marker = destination.join(INSTALLING_MARKER);
    let _ = fs::write(&marker, b"");

    let work = service.downloads_root.join(&title.slug).join("fitgirl-work");
    if work.exists() {
        let _ = fs::remove_dir_all(&work);
    }
    fs::create_dir_all(&work)
        .map_err(|_| "The FitGirl workspace could not be created.".to_string())?;
    let bundled = quiky_host::fitgirl::ensure_bundled_tools(&work.join("bundled"))
        .map_err(|error| error.to_string())?;
    let options = quiky_host::fitgirl::FitGirlOptions {
        tools_dir: None,
        work_dir: work,
        wine: wine.clone(),
        wine_prefix: prefix.clone(),
        srep: Some(bundled.srep),
        helper: Some(bundled.helper),
        native_unarc: bundled.native_unarc,
        innoextract: quiky_host::extract::find_innoextract(),
    };

    let mut progress = |step: &str, percent: u8, message: String| {
        publish(
            app,
            service,
            &title.slug,
            "extracting",
            percent.min(99),
            format!("FitGirl {step}: {message}"),
            None,
        );
    };
    let report = match quiky_host::fitgirl::install_fitgirl(
        repack,
        &destination,
        &options,
        cancelled,
        &mut progress,
    ) {
        Ok(report) => report,
        Err(error) => {
            stop_wineserver(&wine, &prefix);
            let _ = fs::remove_dir_all(&destination);
            return Err(match error {
                quiky_host::fitgirl::FitGirlError::Cancelled => "Installation cancelled.".to_string(),
                other => other.to_string(),
            });
        }
    };

    stop_wineserver(&wine, &prefix);
    let _ = fs::remove_file(&marker);
    if !directory_has_content(&destination) {
        let _ = fs::remove_dir_all(&destination);
        return Err("The FitGirl extractor produced no files.".into());
    }
    if let Some(executable) = primary_executable(&destination) {
        let _ = crate::register_installed_game(
            app,
            executable,
            store_game_id,
            Some(&title.title),
        );
    }
    publish(
        app,
        service,
        &title.slug,
        "extracting",
        99,
        format!(
            "FitGirl installed: {} archives, {} audio banks, {} resources ({}).",
            report.archives,
            report.fgpacks,
            report.resource_files,
            human_bytes(report.installed_bytes)
        ),
        None,
    );
    Ok(destination)
}

#[cfg(target_os = "windows")]
fn extract_fitgirl_package(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    repack: &Path,
    store_game_id: Option<&str>,
    cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    let setup = quiky_host::extract::find_setup_exe(repack)
        .ok_or_else(|| "No setup.exe was found in this FitGirl repack.".to_string())?;
    extract_native_windows_installer(
        app,
        service,
        title,
        &setup,
        Some(repack),
        store_game_id,
        cancelled,
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn extract_fitgirl_package(
    _app: &AppHandle,
    _service: &Arc<QuikyService>,
    _title: &ResolvedTitle,
    _repack: &Path,
    _store_game_id: Option<&str>,
    _cancelled: &Arc<AtomicBool>,
) -> Result<PathBuf, String> {
    Err("FitGirl installs are available on macOS and Windows.".into())
}

/// `wineboot -u` creates the private prefix. Mono and Gecko are disabled so
/// Wine never raises its own download dialog on a user's screen.
#[cfg(not(target_os = "windows"))]
fn bootstrap_prefix(wine: &Path, prefix: &Path, cancelled: &AtomicBool) -> Result<(), String> {
    if prefix.join("user.reg").is_file() && prefix.join("drive_c").is_dir() {
        return Ok(());
    }
    let mut child = wine_command(wine, prefix, true)
        .arg("wineboot")
        .arg("-u")
        .spawn()
        .map_err(|_| "The Windows runtime could not start.".to_string())?;
    wait_with_deadline(&mut child, PREFIX_BOOTSTRAP_TIMEOUT, cancelled)
        .map_err(|_| "The Windows runtime did not finish preparing.".to_string())?;
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn missing_wine_message(kind: InstallerKind) -> String {
    match kind {
        InstallerKind::Fitgirl => {
            "Wine or Whisky is required to unpack this repack. Install Wine-Staging or Whisky and try again."
                .to_string()
        }
        InstallerKind::Inno | InstallerKind::Nsis => {
            "Wine or Whisky is required to unpack this installer. Install Wine-Staging or Whisky and try again."
                .to_string()
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn missing_aria2_message() -> String {
    if cfg!(target_os = "macos") {
        "aria2c is required to download FitGirl repacks. Install it from Settings › Plugins › Quiky or with `brew install aria2` and try again."
            .to_string()
    } else {
        "aria2c is required to download FitGirl repacks. Install it from Settings › Plugins › Quiky and try again."
            .to_string()
    }
}

#[cfg(not(target_os = "windows"))]
fn is_executable_file(path: &Path) -> Option<PathBuf> {
    let canonical = fs::canonicalize(path).ok()?;
    let metadata = canonical.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(canonical)
}

/// Pick the best available Wine binary for unpacking: an enabled Wine/Whisky
/// profile already configured in Orivo first, then Wine-Staging, then Whisky.
#[cfg(not(target_os = "windows"))]
fn select_installer_wine(
    configured: &[PathBuf],
    wine_staging: Option<PathBuf>,
    whisky: Option<PathBuf>,
) -> Option<PathBuf> {
    for candidate in configured {
        if let Some(usable) = is_executable_file(candidate) {
            return Some(usable);
        }
    }
    if let Some(staging) = wine_staging.and_then(|path| is_executable_file(&path)) {
        return Some(staging);
    }
    whisky.and_then(|path| is_executable_file(&path))
}

#[cfg(not(target_os = "windows"))]
fn detect_installer_wine(app: &AppHandle) -> Option<PathBuf> {
    let configured = crate::configured_wine_binaries(app);
    if let Some(usable) = select_installer_wine(&configured, None, None) {
        return Some(usable);
    }
    let cancel = AtomicBool::new(false);
    let wine_staging = wine_runner::detect_wine_staging(&cancel).ok().flatten();
    if let Some(usable) = select_installer_wine(&[], wine_staging, None) {
        return Some(usable);
    }
    let whisky = wine_runner::detect_whisky_wine(&cancel).ok().flatten();
    select_installer_wine(&[], None, whisky)
}

#[cfg(not(target_os = "windows"))]
fn wine_runtime_label(path: &Path) -> &'static str {
    let lowered = path.to_string_lossy().to_ascii_lowercase();
    if lowered.contains("whisky") {
        "Whisky"
    } else if lowered.contains("staging") {
        "Wine-Staging"
    } else {
        "Wine"
    }
}

/// Resolve `aria2c` in priority order: explicit override (`QUIKY_ARIA2`),
/// Orivo's managed tools directory, then platform fallbacks.
fn find_aria2_in(
    explicit: Option<&Path>,
    managed: &Path,
    fallbacks: &[PathBuf],
) -> Option<PathBuf> {
    if let Some(path) = explicit
        && path.is_file()
    {
        return Some(path.to_path_buf());
    }
    if managed.is_file() {
        return Some(managed.to_path_buf());
    }
    fallbacks.iter().find(|path| path.is_file()).cloned()
}

#[cfg(target_os = "windows")]
fn windows_aria2_fallback_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local_app_data)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("aria2c.exe"),
        );
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        candidates.push(
            PathBuf::from(profile)
                .join("scoop")
                .join("shims")
                .join("aria2c.exe"),
        );
    }
    if let Some(program_data) = std::env::var_os("ProgramData") {
        candidates.push(
            PathBuf::from(program_data)
                .join("chocolatey")
                .join("bin")
                .join("aria2c.exe"),
        );
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        candidates.push(
            PathBuf::from(program_files)
                .join("aria2")
                .join("aria2c.exe"),
        );
    }
    if let Some(program_files_x86) = std::env::var_os("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(program_files_x86)
                .join("aria2")
                .join("aria2c.exe"),
        );
    }
    for fixed in [
        r"C:\Program Files\aria2\aria2c.exe",
        r"C:\ProgramData\chocolatey\bin\aria2c.exe",
        r"C:\Tools\aria2c.exe",
    ] {
        let path = PathBuf::from(fixed);
        if !candidates.contains(&path) {
            candidates.push(path);
        }
    }
    candidates
}

fn find_aria2_for_service(service: &QuikyService) -> Option<PathBuf> {
    let explicit = std::env::var_os("QUIKY_ARIA2").map(PathBuf::from);
    let managed = service.managed_aria2_path();
    let mut fallbacks = Vec::new();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Some(found) = quiky_host::download::find_aria2(None) {
        fallbacks.push(found);
    }
    #[cfg(target_os = "windows")]
    fallbacks.extend(windows_aria2_fallback_candidates());
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            fallbacks.push(dir.join("aria2c"));
        }
    }
    find_aria2_in(explicit.as_deref(), &managed, &fallbacks)
}

fn detect_tools(app: &AppHandle, service: &QuikyService) -> QuikyToolsView {
    let (wine_required, innoextract_required) =
        tools_requirements_for_target(cfg!(target_os = "macos"), cfg!(target_os = "windows"));
    let aria2 = find_aria2_for_service(service).is_some();
    #[cfg(target_os = "macos")]
    let innoextract = quiky_host::extract::find_innoextract().is_some();
    #[cfg(not(target_os = "macos"))]
    let innoextract = false;

    #[cfg(not(target_os = "windows"))]
    let wine = detect_installer_wine(app).map(|path| wine_runtime_label(&path).to_string());
    #[cfg(target_os = "windows")]
    let wine = {
        let _ = app;
        None
    };

    QuikyToolsView {
        wine,
        aria2,
        innoextract,
        wine_required,
        innoextract_required,
    }
}

#[cfg(any(target_os = "macos", all(test, not(target_os = "windows"))))]
fn find_homebrew_in<P: AsRef<Path>>(candidates: &[P]) -> Option<PathBuf> {
    candidates
        .iter()
        .find_map(|candidate| is_executable_file(candidate.as_ref()))
}

#[cfg(target_os = "macos")]
fn find_homebrew() -> Option<PathBuf> {
    let mut candidates = vec![
        PathBuf::from("/opt/homebrew/bin/brew"),
        PathBuf::from("/usr/local/bin/brew"),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join("brew");
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    find_homebrew_in(&candidates)
}

#[cfg(target_os = "macos")]
fn homebrew_path(brew: &Path) -> String {
    let mut dirs = Vec::new();
    if let Some(parent) = brew.parent() {
        dirs.push(parent.to_path_buf());
    }
    for standard in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        let dir = PathBuf::from(standard);
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into())
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn last_meaningful_output(stderr: &[u8], stdout: &[u8]) -> Option<String> {
    for stream in [stderr, stdout] {
        let text = String::from_utf8_lossy(stream);
        if let Some(line) = text
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
        {
            let truncated: String = line.chars().take(180).collect();
            return Some(truncated);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn install_tool_homebrew_blocking(
    app: Option<&AppHandle>,
    service: &QuikyService,
    tool: QuikyInstallableTool,
) -> Result<(), String> {
    let Some(brew) = find_homebrew() else {
        return Err(format!(
            "Homebrew is required to install {} automatically (https://brew.sh).",
            tool.display_name()
        ));
    };
    append_log_entry(
        app,
        service,
        &format!("[tool] installing {} via {}", tool.formula(), brew.display()),
    );
    let output = Command::new(&brew)
        .args(["install", tool.formula()])
        .env("PATH", homebrew_path(&brew))
        .env("NONINTERACTIVE", "1")
        .env("HOMEBREW_NO_ENV_HINTS", "1")
        .env("HOMEBREW_NO_COLOR", "1")
        .env("HOMEBREW_NO_AUTO_UPDATE", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not start Homebrew: {error}"))?;
    if output.status.success() {
        append_log_entry(app, service, &format!("[tool] installed {}", tool.formula()));
        return Ok(());
    }
    let detail = last_meaningful_output(&output.stderr, &output.stdout)
        .unwrap_or_else(|| format!("brew exited with {}", output.status));
    append_log_entry(
        app,
        service,
        &format!("[tool] failed to install {}: {detail}", tool.formula()),
    );
    Err(format!("Could not install {}: {detail}", tool.display_name()))
}

/// Recursively locate a regular file matching `filename` (case-insensitively)
/// up to `max_depth` subdirectories deep, skipping symlinks.
#[cfg(any(target_os = "windows", test))]
fn find_file_named(root: &Path, filename: &str, max_depth: usize) -> Option<PathBuf> {
    let mut stack = vec![(root.to_path_buf(), 0_usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_file()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case(filename))
            {
                return Some(path);
            }
            if kind.is_dir() && depth < max_depth {
                stack.push((path, depth + 1));
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn extract_windows_zip(archive: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    fs::create_dir_all(destination)
        .map_err(|error| format!("Could not create aria2 extraction folder: {error}"))?;

    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let tar = system_root.join("System32").join("tar.exe");
    if tar.is_file() {
        let output = Command::new(&tar)
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(destination)
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Ok(output) = output
            && output.status.success()
        {
            return Ok(());
        }
    }

    // Fallback for older Windows builds without bsdtar: pass paths via env vars
    // so arbitrary characters in user profile paths never need shell quoting.
    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Expand-Archive -LiteralPath $env:QUIKY_ARCHIVE -DestinationPath $env:QUIKY_DEST -Force",
        ])
        .env("QUIKY_ARCHIVE", archive)
        .env("QUIKY_DEST", destination)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("Could not extract aria2 archive: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let detail = last_meaningful_output(&output.stderr, &output.stdout)
        .unwrap_or_else(|| format!("archive extraction exited with {}", output.status));
    Err(format!("Could not extract aria2 archive: {detail}"))
}

#[cfg(target_os = "windows")]
async fn install_windows_aria2(app: &AppHandle, service: &Arc<QuikyService>) -> Result<(), String> {
    append_log_entry(
        Some(app),
        service,
        &format!("[tool] downloading aria2 {WINDOWS_ARIA2_VERSION} for Windows"),
    );

    let stage = service.tools_root.join("aria2-stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)
        .map_err(|error| format!("Could not prepare tools folder: {error}"))?;
    let archive = stage.join("aria2.zip");

    let allowlist: Vec<String> = WINDOWS_ARIA2_ALLOWLIST
        .iter()
        .map(|domain| (*domain).to_string())
        .collect();
    let redirect_allowlist = allowlist.clone();
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(120))
        .user_agent(format!("orivo/{}", service.host_version))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 6 {
                return attempt.stop();
            }
            let allowed = attempt.url().scheme() == "https"
                && attempt
                    .url()
                    .host_str()
                    .is_some_and(|host| host_allowed(host, &redirect_allowlist));
            if allowed {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
        .map_err(|error| format!("Could not start aria2 download client: {error}"))?;

    let response = client
        .get(WINDOWS_ARIA2_URL)
        .send()
        .await
        .map_err(|error| format!("Could not download aria2: {error}"))?;
    if !response.status().is_success() {
        let _ = fs::remove_dir_all(&stage);
        return Err(format!(
            "Could not download aria2 (HTTP {}).",
            response.status().as_u16()
        ));
    }

    let mut file = fs::File::create(&archive)
        .map_err(|error| format!("Could not store aria2 archive: {error}"))?;
    let mut digest = Sha256::new();
    let mut written = 0_u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                drop(file);
                let _ = fs::remove_dir_all(&stage);
                return Err(format!("The aria2 download was interrupted: {error}"));
            }
        };
        written = written.saturating_add(chunk.len() as u64);
        if written > WINDOWS_ARIA2_MAX_ZIP_BYTES {
            drop(file);
            let _ = fs::remove_dir_all(&stage);
            return Err("The aria2 archive is larger than expected.".into());
        }
        digest.update(&chunk);
        if let Err(error) = file.write_all(&chunk) {
            drop(file);
            let _ = fs::remove_dir_all(&stage);
            return Err(format!("Could not write aria2 archive: {error}"));
        }
    }
    if let Err(error) = file.flush().and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_dir_all(&stage);
        return Err(format!("Could not finish writing aria2 archive: {error}"));
    }
    drop(file);

    let actual_digest = format!("{:x}", digest.finalize());
    if actual_digest != WINDOWS_ARIA2_SHA256 {
        let _ = fs::remove_dir_all(&stage);
        append_log_entry(
            Some(app),
            service,
            "[tool] failed to install aria2: SHA-256 mismatch",
        );
        return Err("The downloaded aria2 archive failed its integrity check.".into());
    }

    let target = service.managed_aria2_path();
    let app_clone = app.clone();
    let service_clone = Arc::clone(service);
    let stage_clone = stage.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let extracted = stage_clone.join("extracted");
        extract_windows_zip(&archive, &extracted)?;
        let binary = find_file_named(&extracted, "aria2c.exe", 3)
            .ok_or_else(|| "aria2c.exe was not found inside the downloaded archive.".to_string())?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create aria2 directory: {error}"))?;
        }
        let _ = fs::remove_file(&target);
        if fs::rename(&binary, &target).is_err() {
            fs::copy(&binary, &target)
                .map_err(|error| format!("Could not install aria2c.exe: {error}"))?;
        }
        let _ = fs::remove_dir_all(&stage_clone);
        append_log_entry(
            Some(&app_clone),
            &service_clone,
            &format!("[tool] installed aria2 at {}", target.display()),
        );
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "The aria2 installation did not finish.".to_string())?;

    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

/// aria2 writes a `<target>.aria2` control file beside any incomplete transfer
/// and removes it once every piece is on disk. Checking the download directory
/// (and one subdirectory level) distinguishes a finished repack from an
/// interrupted transfer.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn has_aria2_control_files(directory: &Path) -> bool {
    let Ok(entries) = fs::read_dir(directory) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("aria2"))
        {
            return true;
        }
        if file_type.is_dir()
            && let Ok(children) = fs::read_dir(&path)
        {
            for child in children.flatten() {
                if child.file_type().is_ok_and(|ft| ft.is_file())
                    && child
                        .path()
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("aria2"))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Locate the sibling `wineserver` for either a classic `bin/wine` layout or
/// a Wine 10+/11 WoW64 layout (e.g. Whisky's `lib/wine/x86_64-unix/wine`).
#[cfg(not(target_os = "windows"))]
fn find_wineserver(wine: &Path) -> Option<PathBuf> {
    let parent = wine.parent()?;
    let sibling = parent.join("wineserver");
    if sibling.is_file() {
        return Some(sibling);
    }
    let mut ancestor = parent;
    for _ in 0..4 {
        let Some(next) = ancestor.parent() else {
            break;
        };
        let candidate = next.join("bin").join("wineserver");
        if candidate.is_file() {
            return Some(candidate);
        }
        ancestor = next;
    }
    None
}

/// Wine keeps one server per prefix. Leaving it alive between attempts is
/// what turns a retry into a hang, so it is stopped before every run.
#[cfg(not(target_os = "windows"))]
fn stop_wineserver(wine: &Path, prefix: &Path) {
    let Some(server) = find_wineserver(wine) else {
        return;
    };
    let mut command = Command::new(server);
    command
        .arg("-k")
        .arg("-w")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("WINEPREFIX", prefix);
    if let Ok(mut child) = command.spawn() {
        let _ = wait_with_deadline(&mut child, Duration::from_secs(15), &AtomicBool::new(false));
    }
}

#[cfg(not(target_os = "windows"))]
fn set_graphics_driver(wine: &Path, prefix: &Path, headless: bool) {
    let mut command = wine_command(wine, prefix, true);
    command
        .arg("reg")
        .arg("add")
        .arg(r"HKEY_CURRENT_USER\Software\Wine\Drivers")
        .arg("/v")
        .arg("Graphics")
        .arg("/t")
        .arg("REG_SZ")
        .arg("/d")
        .arg(if headless { "" } else { "mac" })
        .arg("/f");
    if let Ok(mut child) = command.spawn() {
        let _ = wait_with_deadline(&mut child, Duration::from_secs(20), &AtomicBool::new(false));
    }
}

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
fn run_installer(
    app: &AppHandle,
    service: &Arc<QuikyService>,
    title: &ResolvedTitle,
    wine: &Path,
    prefix: &Path,
    package: &Path,
    windows_destination: &str,
    destination: &Path,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), String> {
    let mut command = wine_command(wine, prefix, false);
    command.arg(package);
    match title.kind {
        // Inno Setup: /VERYSILENT suppresses the progress window entirely.
        InstallerKind::Inno => {
            command
                .arg("/VERYSILENT")
                .arg("/SUPPRESSMSGBOXES")
                .arg("/NORESTART")
                .arg("/SP-")
                .arg(format!("/DIR={windows_destination}"));
        }
        // NSIS: /S is the silent switch and /D must come last, unquoted.
        InstallerKind::Nsis => {
            command.arg("/S").arg(format!("/D={windows_destination}"));
        }
        // FitGirl never reaches the generic setup.exe path: its extraction
        // pipeline is host-owned and branches before this function.
        InstallerKind::Fitgirl => {
            return Err("FitGirl repacks use their own extractor.".into());
        }
    }
    if let Some(parent) = package.parent() {
        command.current_dir(parent);
    }
    let mut child = command
        .spawn()
        .map_err(|_| "The installer could not be started.".to_string())?;

    let expected = if title.installed_bytes > 0 {
        title.installed_bytes
    } else {
        title.download_bytes.saturating_mul(3)
    };
    let deadline = Instant::now() + INSTALLER_TIMEOUT;
    loop {
        if cancelled.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Installation cancelled.".into());
        }
        match child.try_wait() {
            // A silent installer that refuses the current graphics driver
            // exits non-zero without writing anything. Reporting that as a
            // failure is what lets the caller retry on the other driver.
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err("The installer could not unpack this package.".into()),
            Err(_) => return Err("The installer stopped unexpectedly.".into()),
            Ok(None) => {}
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The installer took too long and was stopped.".into());
        }
        let written = directory_bytes(destination);
        publish(
            app,
            service,
            &title.slug,
            "extracting",
            percentage(written, expected).min(97),
            format!("Extracting {}", human_bytes(written)),
            None,
        );
        thread::sleep(PROGRESS_INTERVAL);
    }
}

/// Wine reads a broad family of `WINE*` switches, and macOS honours `DYLD_*`
/// injection. Both families are scrubbed so the parent environment can never
/// redirect the loader or the prefix of an installer Orivo starts.
#[cfg(not(target_os = "windows"))]
fn wine_command(wine: &Path, prefix: &Path, quiet: bool) -> Command {
    let mut command = Command::new(wine);
    for key in [
        "WINEPREFIX",
        "WINEARCH",
        "WINEDLLOVERRIDES",
        "WINEDEBUG",
        "WINESERVER",
        "WINELOADER",
        "WINELOADERNOEXEC",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "DYLD_FRAMEWORK_PATH",
    ] {
        command.env_remove(key);
    }
    for (key, _) in std::env::vars_os() {
        let Some(name) = key.to_str() else { continue };
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("WINE") || upper.starts_with("DYLD_") {
            command.env_remove(key);
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("WINEPREFIX", prefix)
        .env("WINEDEBUG", if quiet { "-all" } else { "fixme-all" })
        // Wine's own Mono and Gecko prompts are the only dialogs a silent
        // installer can still raise. Disabling both keeps the run invisible.
        .env("WINEDLLOVERRIDES", "mscoree,mshtml=");
    command
}

#[cfg(not(target_os = "windows"))]
fn wait_with_deadline(
    child: &mut std::process::Child,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<(), ()> {
    let deadline = Instant::now() + timeout;
    loop {
        if cancelled.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(());
        }
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Err(_) => return Err(()),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(());
            }
            Ok(None) => thread::sleep(Duration::from_millis(120)),
        }
    }
}

/// `Z:` is Wine's standard mapping of the host root, so a POSIX path becomes a
/// Windows path without creating a new drive mapping for the installer.
#[cfg(not(target_os = "windows"))]
fn windows_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    if !text.starts_with('/') || text.contains('\\') {
        return None;
    }
    Some(format!("Z:{}", text.replace('/', "\\")))
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn percentage(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((done.min(total) as f64 / total as f64) * 100.0).round() as u8
}

fn human_bytes(value: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{value} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

/// Hash an already-downloaded package in bounded chunks so a resumed install
/// never has to hold a multi-gigabyte file in memory to prove it is intact.
fn file_digest(path: &Path) -> Option<String> {
    use std::io::Read;

    let mut file = fs::File::open(path).ok()?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 128 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Some(format!("{:x}", digest.finalize()))
}

const INSTALLING_MARKER: &str = ".orivo-quiky-installing";

const CONSOLE_ROM_EXTENSIONS: &[&str] = &[
    ".nsp", ".xci", ".nro", ".iso", ".rvz", ".wbfs", ".gcz",
];

const IGNORED_HELPER_EXES: &[&str] = &[
    "unins",
    "unitycrashhandler",
    "crashreport",
    "crashhandler",
    "vcredist",
    "vc_redist",
    "dxsetup",
    "ueprereq",
    "dotnet",
    "redist",
    "quick_sfv",
    "quicksfv",
];

fn is_helper_executable(lowercase_name: &str) -> bool {
    IGNORED_HELPER_EXES
        .iter()
        .any(|token| lowercase_name.contains(token))
}

/// The game is the biggest console ROM (when a console repack ships one beside
/// bundled Windows emulators like Ryujinx/Yuzu) or otherwise the biggest
/// Windows executable the installer left behind. Uninstallers and helper tools
/// ship alongside it and must never become the library card.
fn primary_executable(directory: &Path) -> Option<PathBuf> {
    let mut best_rom: Option<(u64, PathBuf)> = None;
    let mut best_exe: Option<(u64, PathBuf)> = None;
    let mut stack = vec![directory.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            if CONSOLE_ROM_EXTENSIONS.iter().any(|ext| name.ends_with(ext)) {
                if best_rom.as_ref().is_none_or(|(largest, _)| size > *largest) {
                    best_rom = Some((size, path));
                }
                continue;
            }
            if !name.ends_with(".exe") || is_helper_executable(&name) {
                continue;
            }
            if best_exe.as_ref().is_none_or(|(largest, _)| size > *largest) {
                best_exe = Some((size, path));
            }
        }
    }
    best_rom.or(best_exe).map(|(_, path)| path)
}

fn is_destination_installed(path: &Path) -> bool {
    if path.join(INSTALLING_MARKER).exists() {
        return false;
    }
    directory_has_content(path)
}

fn directory_has_content(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}

fn directory_bytes(path: &Path) -> u64 {
    let mut total = 0_u64;
    let mut visited = 0_usize;
    let mut stack = vec![path.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_SIZE_SCAN_ENTRIES {
                return total;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                stack.push(entry.path());
            } else if let Ok(metadata) = entry.metadata() {
                total = total.saturating_add(metadata.len());
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_is_not_announced_where_the_host_cannot_run_it() {
        assert!(!is_searchable(false, true));
        assert!(!is_searchable(true, false));
        assert!(is_searchable(true, true));
        assert_eq!(
            search_supported(),
            cfg!(any(target_os = "macos", target_os = "windows"))
        );
    }

    #[test]
    fn tools_requirements_match_each_desktop_platform() {
        // macOS needs Wine/Whisky + innoextract.
        assert_eq!(tools_requirements_for_target(true, false), (true, true));
        // Windows runs setup.exe natively: neither Wine nor innoextract is needed.
        assert_eq!(tools_requirements_for_target(false, true), (false, false));
        // Linux needs Wine for .exe installers, not macOS-only innoextract.
        assert_eq!(tools_requirements_for_target(false, false), (true, false));
    }

    /// The plugin lives in its own project and is installed as a package, so
    /// the host suite looks for a checked-out build and skips when there is
    /// none rather than pinning the host to the plugin's layout.
    fn shipped_plugin_root() -> Option<PathBuf> {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).parent()?;
        [
            workspace.join("plugin-quiky/dist/stage"),
            workspace.join("plugins"),
        ]
        .into_iter()
        .find(|candidate| candidate.join("com.orivo.quiky/manifest.json").is_file())
    }

    #[test]
    fn only_allowlisted_https_hosts_are_usable() {
        let allowlist = vec![
            "cdn.openttd.org".to_string(),
            "*.githubusercontent.com".to_string(),
        ];
        assert!(host_allowed("cdn.openttd.org", &allowlist));
        assert!(host_allowed("objects.githubusercontent.com", &allowlist));
        assert!(host_allowed("githubusercontent.com", &allowlist));
        assert!(!host_allowed("evil.cdn.openttd.org", &allowlist));
        assert!(!host_allowed("attacker.example", &allowlist));
    }

    #[test]
    fn plain_http_and_credentialed_urls_have_no_host() {
        assert_eq!(
            url_host("https://cdn.openttd.org/a.exe").as_deref(),
            Some("cdn.openttd.org")
        );
        assert_eq!(url_host("http://cdn.openttd.org/a.exe"), None);
        assert_eq!(url_host("https://user:pass@cdn.openttd.org/a.exe"), None);
        assert_eq!(url_host("https:///a.exe"), None);
    }

    #[test]
    fn slugs_and_folder_names_cannot_escape_their_directory() {
        assert!(valid_slug("openttd"));
        assert!(!valid_slug("../etc"));
        assert!(!valid_slug("Open TTD"));
        assert!(valid_folder_name("OpenTTD"));
        assert!(!valid_folder_name("../Games"));
        assert!(!valid_folder_name(".hidden"));
        assert!(!valid_folder_name("C:games"));
    }

    #[test]
    fn a_catalogue_entry_outside_the_allowlist_is_dropped() {
        let entry = QuikyCatalogTitle {
            slug: "openttd".into(),
            title: "OpenTTD".into(),
            match_titles: vec!["openttd".into()],
            url: "https://elsewhere.example/openttd.exe".into(),
            sha256: "f".repeat(64),
            download_bytes: 10,
            installed_bytes: 20,
            installer_kind: "nsis".into(),
            folder_name: "OpenTTD".into(),
        };
        assert!(resolve_title(entry, &["cdn.openttd.org".to_string()]).is_none());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn a_posix_path_maps_onto_the_wine_root_drive() {
        assert_eq!(
            windows_path(Path::new("/Users/tester/Games/OpenTTD")).as_deref(),
            Some(r"Z:\Users\tester\Games\OpenTTD")
        );
        assert_eq!(windows_path(Path::new("relative/path")), None);
    }

    /// End-to-end over the real plugin package that ships in this repository:
    /// manifest validation, `installer` extension discovery and catalogue
    /// resolution all have to agree before a title can ever be offered.
    #[test]
    fn the_shipped_plugin_package_is_discovered_and_its_catalogue_resolves() {
        let Some(plugins_root) = shipped_plugin_root() else {
            // The plugin is a separate project; a checkout without its built
            // output should not fail the host's own suite.
            return;
        };
        let runtime = PluginRuntime::new().expect("runtime");
        let plugin = PluginRegistry::new(plugins_root, HostCompatibility::v1("0.3.0"))
            .installer_plugin(&runtime)
            .expect("the installer plugin is discovered");

        assert_eq!(plugin.id, "com.orivo.quiky");
        assert_eq!(plugin.state, PluginState::Ready, "{}", plugin.message);
        assert!(
            plugin
                .network_domains
                .contains(&"fitgirl-repacks.site".to_string())
        );

        let titles = load_catalog(&plugin);
        assert!(
            !titles.is_empty(),
            "the catalogue resolves at least one title"
        );
        let mini = titles
            .iter()
            .find(|title| title.slug == "mini-madness")
            .expect("mini-madness is offered");
        assert_eq!(mini.kind, InstallerKind::Fitgirl);
        assert_eq!(mini.folder_name, "Mini Madness");
        assert!(mini.url.starts_with("https://fitgirl-repacks.site/"));
        assert!(mini.sha256.is_empty(), "FitGirl is verified by its MD5 list");
    }

    /// Exercises the real network path end to end against the catalogue entry
    /// that ships with the plugin: redirect allowlisting, streaming, progress,
    /// the exact byte count and the SHA-256 gate.
    #[test]
    fn a_catalogued_package_downloads_and_verifies() {
        let Some(plugins_root) = shipped_plugin_root() else {
            return;
        };
        let runtime = PluginRuntime::new().expect("runtime");
        let plugin = PluginRegistry::new(plugins_root, HostCompatibility::v1("0.3.0"))
            .installer_plugin(&runtime)
            .expect("plugin");
        let title = load_catalog(&plugin)
            .into_iter()
            .find(|title| !title.sha256.is_empty() && title.download_bytes > 0);
        // The shipped catalogue is FitGirl-only. Its integrity comes from the
        // torrent and the repack's MD5 list, so there is no direct package to
        // stream here; a future direct entry exercises this path again.
        let Some(title) = title else {
            return;
        };

        let temporary = std::env::temp_dir()
            .join(format!("orivo-quiky-download-{}", std::process::id()))
            .join("setup.exe.part");
        let cancelled = AtomicBool::new(false);
        let mut ticks = 0_usize;
        let outcome = tauri::async_runtime::block_on(fetch_verified_package(
            &title.url,
            &title.sha256,
            title.download_bytes,
            &plugin.network_domains,
            &temporary,
            &cancelled,
            &mut |written| {
                assert!(written <= title.download_bytes);
                ticks += 1;
            },
        ));
        assert_eq!(outcome, Ok(()), "the catalogued package downloads");
        assert!(ticks > 0, "progress is reported while the package streams");
        assert_eq!(
            fs::metadata(&temporary).expect("package").len(),
            title.download_bytes
        );
        let _ = fs::remove_dir_all(temporary.parent().expect("directory"));
    }

    /// A tampered digest must stop the package before it can ever be run.
    #[test]
    fn a_package_that_fails_its_digest_is_discarded() {
        let temporary = std::env::temp_dir()
            .join(format!("orivo-quiky-digest-{}", std::process::id()))
            .join("setup.exe.part");
        let cancelled = AtomicBool::new(false);
        let outcome = tauri::async_runtime::block_on(fetch_verified_package(
            "https://cdn.openttd.org/openttd-releases/15.3/openttd-15.3-windows-win64.exe",
            &"0".repeat(64),
            8_916_160,
            &["cdn.openttd.org".to_string()],
            &temporary,
            &cancelled,
            &mut |_| {},
        ));
        assert_eq!(
            outcome,
            Err("The package failed its integrity check.".into())
        );
        assert!(!temporary.exists(), "a rejected package is removed");
        let _ = fs::remove_dir_all(temporary.parent().expect("directory"));
    }

    #[test]
    fn a_url_outside_the_allowlist_is_never_fetched() {
        let cancelled = AtomicBool::new(false);
        let outcome = tauri::async_runtime::block_on(fetch_verified_package(
            "https://attacker.example/setup.exe",
            &"0".repeat(64),
            10,
            &["cdn.openttd.org".to_string()],
            Path::new("/dev/null"),
            &cancelled,
            &mut |_| {},
        ));
        assert_eq!(
            outcome,
            Err("This download is outside the plugin's declared domains.".into())
        );
    }

    #[test]
    fn free_space_is_measured_on_the_volume_that_will_hold_the_game() {
        // A real directory reports a real figure, and a folder that does not
        // exist yet resolves through its first existing ancestor rather than
        // reporting zero and blocking every install.
        assert!(free_disk_bytes(Path::new("/")) > 0);
        let unborn = std::env::temp_dir().join("orivo-not-created-yet/deeper/still");
        assert!(free_disk_bytes(&unborn) > 0);
    }

    #[test]
    fn the_log_keeps_the_most_recent_lines_for_a_post_mortem() {
        let tail_log = |service: &QuikyService, lines: usize| -> Vec<String> {
            let Ok(contents) = fs::read_to_string(service.downloads_root.join(LOG_FILE)) else {
                return Vec::new();
            };
            let collected = contents.lines().collect::<Vec<_>>();
            collected
                .iter()
                .skip(collected.len().saturating_sub(lines))
                .map(|line| (*line).to_string())
                .collect()
        };
        let root = std::env::temp_dir().join(format!("orivo-quiky-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let service = QuikyService::new(
            root.join("plugins"),
            root.join("prefixes"),
            root.clone(),
            root.join("games"),
            "0.3.0",
        );
        assert!(tail_log(&service, 10).is_empty(), "no log yet");
        for index in 0..5 {
            append_log(&service, &format!("line-{index}"));
        }
        let tail = tail_log(&service, 3);
        assert_eq!(tail.len(), 3);
        assert!(tail[2].ends_with("line-4"), "{tail:?}");
        assert!(tail[0].ends_with("line-2"), "{tail:?}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn percentages_stay_inside_the_bar() {
        assert_eq!(percentage(0, 100), 0);
        assert_eq!(percentage(50, 100), 50);
        assert_eq!(percentage(500, 100), 100);
        assert_eq!(percentage(5, 0), 0);
    }

    #[test]
    fn active_installs_report_only_in_flight_jobs_and_match_by_game_id() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-active-{}", std::process::id()));
        let service = QuikyService::new(
            root.join("plugins"),
            root.join("prefixes"),
            root.clone(),
            root.join("games"),
            "0.3.0",
        );
        let elden_title = ResolvedTitle {
            slug: "elden-ring".into(),
            title: "ELDEN RING: Shadow of the Erdtree".into(),
            match_titles: vec!["ELDEN RING: Shadow of the Erdtree".into()],
            url: "https://fitgirl-repacks.site/elden-ring/".into(),
            sha256: String::new(),
            download_bytes: 0,
            installed_bytes: 0,
            kind: InstallerKind::Fitgirl,
            folder_name: "Elden Ring".into(),
        };
        let done_title = ResolvedTitle {
            slug: "openttd".into(),
            title: "OpenTTD".into(),
            match_titles: vec![],
            url: "https://cdn.openttd.org/openttd.exe".into(),
            sha256: "a".repeat(64),
            download_bytes: 100,
            installed_bytes: 200,
            kind: InstallerKind::Nsis,
            folder_name: "OpenTTD".into(),
        };
        {
            let mut jobs = service.jobs.lock().expect("jobs lock");
            jobs.insert(
                "elden-ring".into(),
                Arc::new(InstallJob {
                    title: elden_title.clone(),
                    game_id: Some("store:elden-ring".into()),
                    cancelled: Arc::new(AtomicBool::new(false)),
                    progress: Mutex::new(QuikyProgressView {
                        slug: "elden-ring".into(),
                        title: elden_title.title.clone(),
                        game_id: Some("store:elden-ring".into()),
                        phase: "downloading",
                        percent: 42,
                        message: "Downloading 20.0 GB of 49.0 GB".into(),
                        install_path: None,
                    }),
                }),
            );
            jobs.insert(
                "openttd".into(),
                Arc::new(InstallJob {
                    title: done_title.clone(),
                    game_id: Some("store:openttd".into()),
                    cancelled: Arc::new(AtomicBool::new(false)),
                    progress: Mutex::new(QuikyProgressView {
                        slug: "openttd".into(),
                        title: done_title.title.clone(),
                        game_id: Some("store:openttd".into()),
                        phase: "installed",
                        percent: 100,
                        message: "Installed.".into(),
                        install_path: Some("/Games/OpenTTD".into()),
                    }),
                }),
            );
        }

        let active = service.active_installs();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].slug, "elden-ring");
        assert_eq!(active[0].percent, 42);
        assert_eq!(
            service
                .active_install_for_game("store:elden-ring")
                .map(|i| i.slug),
            Some("elden-ring".into())
        );
        assert_eq!(
            service
                .active_install_for_game("quiky:elden-ring")
                .map(|i| i.slug),
            Some("elden-ring".into())
        );
        assert!(service.active_install_for_game("store:openttd").is_none());
    }

    #[cfg(not(target_os = "windows"))]
    fn write_executable(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, b"#!/bin/sh\n").expect("write stub");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn select_installer_wine_prefers_configured_then_staging_then_whisky() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-wine-select-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let configured = root.join("custom/wine");
        let staging = root.join("staging/wine");
        let whisky = root.join("whisky/lib/wine/x86_64-unix/wine");
        write_executable(&configured);
        write_executable(&staging);
        write_executable(&whisky);

        let missing = root.join("missing/wine");
        assert_eq!(
            select_installer_wine(
                &[missing.clone(), configured.clone()],
                Some(staging.clone()),
                Some(whisky.clone()),
            ),
            Some(fs::canonicalize(&configured).unwrap())
        );
        assert_eq!(
            select_installer_wine(&[missing.clone()], Some(staging.clone()), Some(whisky.clone())),
            Some(fs::canonicalize(&staging).unwrap())
        );
        assert_eq!(
            select_installer_wine(&[], None, Some(whisky.clone())),
            Some(fs::canonicalize(&whisky).unwrap())
        );
        assert_eq!(select_installer_wine(&[missing], None, None), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn find_wineserver_handles_standard_and_wow64_whisky_layouts() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-wineserver-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let standard_wine = root.join("staging/bin/wine");
        let standard_server = root.join("staging/bin/wineserver");
        write_executable(&standard_wine);
        write_executable(&standard_server);
        assert_eq!(find_wineserver(&standard_wine), Some(standard_server));

        let whisky_wine = root.join("whisky/Libraries/Wine/lib/wine/x86_64-unix/wine");
        let whisky_server = root.join("whisky/Libraries/Wine/bin/wineserver");
        write_executable(&whisky_wine);
        write_executable(&whisky_server);
        assert_eq!(find_wineserver(&whisky_wine), Some(whisky_server));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn quiky_cache_usage_and_clear_skips_active_downloads_and_log() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let service = QuikyService::new(
            root.join("plugins"),
            root.join("prefixes"),
            root.clone(),
            root.join("games"),
            "0.3.0",
        );

        let stale_dir = service.downloads_root.join("mario-wonder/fitgirl");
        fs::create_dir_all(&stale_dir).expect("stale dir");
        fs::write(stale_dir.join("fg-01.bin"), vec![0_u8; 4096]).expect("stale payload");

        let active_dir = service.downloads_root.join("hades/fitgirl");
        fs::create_dir_all(&active_dir).expect("active dir");
        fs::write(active_dir.join("fg-01.bin"), vec![0_u8; 8192]).expect("active payload");

        append_log(&service, "kept log entry");
        fs::write(service.downloads_root.join(".DS_Store"), b"finder").expect("ds store");

        let active_title = ResolvedTitle {
            slug: "hades".into(),
            title: "Hades".into(),
            match_titles: vec![],
            url: "https://fitgirl-repacks.site/hades/".into(),
            sha256: String::new(),
            download_bytes: 0,
            installed_bytes: 0,
            kind: InstallerKind::Fitgirl,
            folder_name: "Hades".into(),
        };
        service.jobs.lock().expect("jobs").insert(
            "hades".into(),
            Arc::new(InstallJob {
                title: active_title.clone(),
                game_id: None,
                cancelled: Arc::new(AtomicBool::new(false)),
                progress: Mutex::new(QuikyProgressView {
                    slug: "hades".into(),
                    title: active_title.title,
                    game_id: None,
                    phase: "downloading",
                    percent: 25,
                    message: "Downloading…".into(),
                    install_path: None,
                }),
            }),
        );

        let before = service.cache_usage();
        assert_eq!(before.bytes, 4096);
        assert_eq!(before.entries, 1);
        assert_eq!(before.active_entries, 1);

        let after = service.clear_cache().expect("clear cache");
        assert_eq!(after.bytes, 0);
        assert_eq!(after.entries, 0);
        assert_eq!(after.active_entries, 1);
        assert!(!service.downloads_root.join("mario-wonder").exists());
        assert!(service.downloads_root.join("hades/fitgirl/fg-01.bin").is_file());
        assert!(service.downloads_root.join(LOG_FILE).is_file());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn has_cached_package_detects_complete_repack_and_ignores_incomplete_aria2() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-cached-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let service = QuikyService::new(
            root.join("plugins"),
            root.join("prefixes"),
            root.clone(),
            root.join("games"),
            "0.3.0",
        );
        let title = ResolvedTitle {
            slug: "super-mario-bros-wonder".into(),
            title: "Super Mario Bros. Wonder".into(),
            match_titles: vec![],
            url: "https://fitgirl-repacks.site/super-mario-bros-wonder/".into(),
            sha256: String::new(),
            download_bytes: 0,
            installed_bytes: 0,
            kind: InstallerKind::Fitgirl,
            folder_name: "Super Mario Bros. Wonder".into(),
        };
        assert!(!service.has_cached_package(&title));

        let repack_dir = service
            .downloads_root
            .join("super-mario-bros-wonder/fitgirl/Super Mario Bros. Wonder [FitGirl Repack]");
        fs::create_dir_all(&repack_dir).expect("repack dir");
        fs::write(repack_dir.join("setup.exe"), b"MZ").expect("setup");
        fs::write(repack_dir.join("fg-01.bin"), b"ArC").expect("bin");
        assert!(service.has_cached_package(&title));

        let control = service
            .downloads_root
            .join("super-mario-bros-wonder/fitgirl/Super Mario Bros. Wonder [FitGirl Repack].aria2");
        fs::write(&control, b"partial").expect("aria2 control");
        assert!(!service.has_cached_package(&title));

        fs::remove_file(&control).expect("remove control");
        assert!(service.has_cached_package(&title));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn wine_runtime_label_distinguishes_whisky_staging_and_generic() {
        assert_eq!(
            wine_runtime_label(Path::new(
                "/Users/me/Library/Application Support/com.franke.Whisky/Libraries/Wine/lib/wine/x86_64-unix/wine"
            )),
            "Whisky"
        );
        assert_eq!(
            wine_runtime_label(Path::new(
                "/Applications/Wine Staging.app/Contents/Resources/wine/bin/wine"
            )),
            "Wine-Staging"
        );
        assert_eq!(wine_runtime_label(Path::new("/opt/homebrew/bin/wine")), "Wine");
    }

    #[test]
    fn quiky_installable_tool_allowlist_accepts_only_known_tools() {
        assert_eq!(
            QuikyInstallableTool::parse("innoextract"),
            Some(QuikyInstallableTool::Innoextract)
        );
        assert_eq!(
            QuikyInstallableTool::parse("ARIA2"),
            Some(QuikyInstallableTool::Aria2)
        );
        assert_eq!(QuikyInstallableTool::parse("innoextract; rm -rf /"), None);
        assert_eq!(QuikyInstallableTool::parse("--HEAD"), None);
        assert_eq!(QuikyInstallableTool::parse("wine"), None);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn find_homebrew_in_picks_first_executable_candidate() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-brew-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        let missing = root.join("missing-brew");
        let brew = root.join("brew");
        fs::write(&brew, b"#!/bin/sh\n").expect("write brew");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&brew, fs::Permissions::from_mode(0o755)).expect("chmod brew");
        }
        let expected = fs::canonicalize(&brew).expect("canonical brew");
        assert_eq!(find_homebrew_in(&[missing, brew]), Some(expected));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn last_meaningful_output_prefers_stderr_and_truncates() {
        assert_eq!(
            last_meaningful_output(b"first\nError: bottle unavailable\n\n", b"stdout line\n"),
            Some("Error: bottle unavailable".to_string())
        );
        assert_eq!(
            last_meaningful_output(b"   \n", b"==> Pouring innoextract\n"),
            Some("==> Pouring innoextract".to_string())
        );
        let long = "x".repeat(240);
        assert_eq!(
            last_meaningful_output(long.as_bytes(), b"").map(|s| s.len()),
            Some(180)
        );
    }

    #[test]
    fn recent_logs_returns_tail_in_chronological_order() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let service = QuikyService::new(
            root.join("plugins"),
            root.join("prefixes"),
            root.clone(),
            root.join("games"),
            "0.3.0",
        );
        assert!(service.recent_logs(10).is_empty());

        for idx in 1..=5 {
            append_log(&service, &format!("[extracting] game {idx}% step {idx}"));
        }
        let tail = service.recent_logs(3);
        assert_eq!(tail.len(), 3);
        assert!(tail[0].ends_with("[extracting] game 3% step 3"));
        assert!(tail[1].ends_with("[extracting] game 4% step 4"));
        assert!(tail[2].ends_with("[extracting] game 5% step 5"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn is_destination_installed_rejects_directories_with_installing_marker() {
        let root = std::env::temp_dir().join(format!(
            "orivo-quiky-installed-marker-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temp dir");
        assert!(!is_destination_installed(&root));

        fs::write(root.join("game.exe"), b"MZ").expect("write game");
        assert!(is_destination_installed(&root));

        let marker = root.join(INSTALLING_MARKER);
        fs::write(&marker, b"").expect("write marker");
        assert!(!is_destination_installed(&root));

        fs::remove_file(&marker).expect("remove marker");
        assert!(is_destination_installed(&root));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn primary_executable_prefers_console_rom_over_bundled_emulator_exe() {
        let root = std::env::temp_dir().join(format!(
            "orivo-quiky-primary-exec-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let emu = root.join("emu");
        fs::create_dir_all(&emu).expect("emu dir");
        let yuzu = emu.join("yuzu.exe");
        let rom = root.join("SMBW.nsp");
        fs::write(&yuzu, vec![0u8; 2048]).expect("write yuzu");
        fs::write(&rom, vec![0u8; 512]).expect("write rom");
        assert_eq!(primary_executable(&root), Some(rom));

        let pc_root = root.join("pc-only");
        fs::create_dir_all(&pc_root).expect("pc dir");
        let helper = pc_root.join("UnityCrashHandler64.exe");
        let unins = pc_root.join("unins000.exe");
        let game = pc_root.join("Hollow Knight Silksong.exe");
        fs::write(&helper, vec![0u8; 4096]).expect("write helper");
        fs::write(&unins, vec![0u8; 8192]).expect("write unins");
        fs::write(&game, vec![0u8; 512]).expect("write game");
        assert_eq!(primary_executable(&pc_root), Some(game));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_aria2_in_prefers_explicit_then_managed_then_fallbacks() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-aria2-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let explicit = root.join("override/aria2c.exe");
        let managed = root.join("quiky-tools/aria2/aria2c.exe");
        let fallback = root.join("winget/aria2c.exe");
        let missing = root.join("missing/aria2c.exe");
        for path in [&explicit, &managed, &fallback] {
            fs::create_dir_all(path.parent().unwrap()).expect("parent");
            fs::write(path, b"MZ").expect("stub");
        }

        assert_eq!(
            find_aria2_in(Some(&explicit), &managed, &[fallback.clone()]),
            Some(explicit)
        );
        assert_eq!(
            find_aria2_in(Some(&missing), &managed, &[fallback.clone()]),
            Some(managed)
        );
        assert_eq!(
            find_aria2_in(None, &missing, &[missing.clone(), fallback.clone()]),
            Some(fallback)
        );
        assert_eq!(find_aria2_in(None, &missing, &[missing.clone()]), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_file_named_locates_nested_aria2c_case_insensitively() {
        let root = std::env::temp_dir().join(format!("orivo-quiky-find-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let nested = root.join("aria2-1.37.0-win-64bit-build1");
        fs::create_dir_all(&nested).expect("nested");
        let binary = nested.join("Aria2c.EXE");
        fs::write(&binary, b"MZ").expect("write aria2c");

        assert_eq!(find_file_named(&root, "aria2c.exe", 3), Some(binary));
        assert_eq!(find_file_named(&root, "missing.exe", 3), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn native_windows_installer_args_match_installer_kind() {
        let dest = Path::new(r"C:\Games\Hades");
        assert_eq!(
            native_windows_installer_args(InstallerKind::Inno, dest),
            vec![
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/SP-",
                r"/DIR=C:\Games\Hades",
            ]
        );
        assert_eq!(
            native_windows_installer_args(InstallerKind::Nsis, dest),
            vec!["/S", r"/D=C:\Games\Hades"]
        );
        assert_eq!(
            native_windows_installer_args(InstallerKind::Fitgirl, dest),
            vec![
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/NOCANCEL",
                "/SP-",
                r"/DIR=C:\Games\Hades",
            ]
        );
    }

    #[test]
    fn windows_aria2_release_metadata_is_valid_and_allowlisted() {
        let host = url_host(WINDOWS_ARIA2_URL).expect("https host");
        let allowlist: Vec<String> = WINDOWS_ARIA2_ALLOWLIST
            .iter()
            .map(|domain| (*domain).to_string())
            .collect();
        assert!(host_allowed(&host, &allowlist));
        assert!(valid_sha256(WINDOWS_ARIA2_SHA256));
        assert!(WINDOWS_ARIA2_URL.contains(WINDOWS_ARIA2_VERSION));
    }
}
