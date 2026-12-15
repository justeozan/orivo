//! Epic cloud saves: restored before an Orivo-installed Epic game starts and
//! uploaded after a session that changed local saves.
//!
//! Orivo starts an Epic game on macOS straight through Wine, without the Epic
//! Games Launcher, and the launcher is what normally syncs a player's cloud
//! saves. A fresh install in a fresh Wine prefix therefore began with no
//! progress even when the account had saves in the cloud, and progress made
//! inside Orivo never reached Epic's servers.
//!
//! Both halves are built so they cannot lose player data:
//!
//! - **Restore** runs only when the game's save folder holds no file at all, so
//!   a save already on this Mac is never replaced, merged or aged against the
//!   cloud's. Every file is assembled in memory and checked against the
//!   manifest's SHA-1 digests before anything is written.
//! - **Upload** runs only when the local save folder holds files and actually
//!   changed during the play session (compared against a pre-launch snapshot),
//!   so opening and closing a game without saving cannot clobber a newer cloud
//!   save from another machine. Every chunk is uploaded and confirmed before
//!   the new manifest is written last, so a partial failure leaves the previous
//!   cloud save intact.
//!
//! How Epic stores a save: the data-storage service lists a game's cloud files
//! with short-lived `readLink`s and issues `writeLink`s on POST. A save is a
//! binary *manifest* under `…/<app>/manifests/<yyyy.mm.dd-hh.mm.ss>.manifest`
//! plus the 1 MiB `ChunksV4` chunk files it names next to it, in the same two
//! formats a game build uses (`epic_download.rs`). The game's catalog entry
//! says where the save lives, as a template such as
//! `{appdata}/../locallow/Studio/Game/{EpicID}/`.

use crate::epic_download::{
    self, ChunkFetcher, ChunkInfo, ChunkPart, EpicDownloadError, Guid, Manifest, ManifestFile,
};
use flate2::{Compression, write::ZlibEncoder};
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    pin::Pin,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// The Windows account Orivo's Whisky / D3DMetal prefixes run games as.
const WINE_USER: &str = "crossover";
/// A save is a few files. Anything past this is not one, and would only be
/// read into memory to be refused later.
const MAX_SAVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_SAVE_FILES: usize = 10_000;
/// Bound on the pre-launch restore, so an unreachable service delays a launch
/// by seconds at most.
pub const RESTORE_TIMEOUT: Duration = Duration::from_secs(25);
/// Bound on the post-exit upload, which runs in the background after the game
/// closes and never blocks the UI.
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const PART_SUFFIX: &str = ".orivo-part";

const MANIFEST_MAGIC: u32 = 0x44BE_C00C;
const CHUNK_MAGIC: u32 = 0xB1FE_3AA2;
const STORED_COMPRESSED: u8 = 0x01;
const CHUNK_HASH_BOTH: u8 = 0x03;
/// Matches the manifest version Epic Games Launcher itself writes for `ChunksV4`
/// cloud saves.
const SAVE_FEATURE_LEVEL: u32 = 17;
/// Every Epic `ChunksV4` cloud chunk is a 1 MiB window, zero-padded at the end.
const CHUNK_WINDOW: usize = 1024 * 1024;
const WRITE_LINK_BATCH: usize = 50;
const CONCURRENT_UPLOADS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreOutcome {
    /// The save folder already holds files; the cloud was not consulted.
    LocalSavesPresent,
    /// The account has no complete save for this game in the cloud.
    NothingInCloud,
    Restored { files: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadOutcome {
    /// No local save files exist to upload.
    NoLocalSaves,
    /// The latest cloud manifest already holds the exact same files and digests.
    AlreadyUpToDate,
    Uploaded { files: usize, chunks: usize },
}

/// What a pre-launch restore remembers so the post-exit hook can upload only
/// when the player actually wrote new save data during the session.
#[derive(Debug, Clone)]
pub struct PreparedCloudSync {
    pub namespace: String,
    pub catalog_item_id: String,
    pub app_name: String,
    pub save_dir: PathBuf,
    pub before: SaveSnapshot,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SaveSnapshot {
    entries: BTreeMap<String, (u64, Option<SystemTime>)>,
}

impl SaveSnapshot {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[derive(Deserialize)]
struct RawListing {
    #[serde(default)]
    files: BTreeMap<String, RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default, rename = "readLink")]
    read_link: String,
    #[serde(default, rename = "writeLink")]
    write_link: String,
}

/// What the data-storage service lists for one game: cloud file name to the
/// link it can be read from.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CloudListing {
    pub files: BTreeMap<String, String>,
}

impl CloudListing {
    pub fn parse(body: &[u8]) -> Result<Self, EpicDownloadError> {
        let raw: RawListing = serde_json::from_slice(body)
            .map_err(|error| EpicDownloadError::Format(format!("cloud save list: {error}")))?;
        Ok(Self {
            files: raw
                .files
                .into_iter()
                .map(|(name, file)| (name, file.read_link))
                .collect(),
        })
    }
}

/// Short-lived S3 `writeLink`s returned by Epic's data-storage service for one
/// upload batch.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WriteLinks {
    pub files: BTreeMap<String, String>,
}

impl WriteLinks {
    pub fn parse(body: &[u8]) -> Result<Self, EpicDownloadError> {
        let raw: RawListing = serde_json::from_slice(body)
            .map_err(|error| EpicDownloadError::Format(format!("cloud save write links: {error}")))?;
        Ok(Self {
            files: raw
                .files
                .into_iter()
                .filter(|(_, file)| !file.write_link.is_empty())
                .map(|(name, file)| (name, file.write_link))
                .collect(),
        })
    }

    /// Find the HTTPS write link for a relative save path (`ChunksV4/...` or
    /// `manifests/...`), whether the server keyed it relative or prefixed with
    /// `savesync/<account>/<app>/`.
    pub fn resolve(&self, relative_path: &str) -> Option<&str> {
        let suffix = format!("/{relative_path}");
        let link = self.files.get(relative_path).or_else(|| {
            self.files
                .iter()
                .find(|(key, _)| key.ends_with(&suffix))
                .map(|(_, value)| value)
        })?;
        link.starts_with("https://").then_some(link.as_str())
    }
}

/// The newest save manifest of `app_name`, as its listed name. Names look like
/// `<a>/<b>/<app>/manifests/<yyyy.mm.dd-hh.mm.ss>.manifest`, so the newest is
/// the greatest stamp.
fn latest_manifest<'a>(listing: &'a CloudListing, app_name: &str) -> Option<&'a str> {
    listing
        .files
        .keys()
        .filter_map(|name| {
            let parts: Vec<&str> = name.split('/').collect();
            let stamp = parts.get(4)?;
            (parts.len() == 5
                && parts[2].eq_ignore_ascii_case(app_name)
                && parts[3].eq_ignore_ascii_case("manifests")
                && stamp.ends_with(".manifest"))
            .then_some((*stamp, name.as_str()))
        })
        .max_by_key(|(stamp, _)| *stamp)
        .map(|(_, name)| name)
}

/// Where a save's chunk files are listed: the manifest's own folder, up to and
/// including the app name.
fn chunk_prefix(manifest_name: &str) -> String {
    manifest_name.splitn(4, '/').take(3).collect::<Vec<_>>().join("/")
}

/// The listed chunk file for each chunk a manifest names. Matched by the
/// chunk's GUID rather than by rebuilding its path, so the chunk folder's name
/// (which follows the manifest's feature level) cannot make a save look empty.
fn locate_chunks<'a>(
    listing: &'a CloudListing,
    prefix: &str,
    manifest: &Manifest,
) -> HashMap<Guid, &'a str> {
    let wanted: HashMap<String, Guid> = manifest
        .chunks
        .iter()
        .map(|chunk| (format!("_{}.chunk", chunk.guid.hex()).to_ascii_lowercase(), chunk.guid))
        .collect();
    let folder = format!("{prefix}/");
    let mut found = HashMap::new();
    for name in listing.files.keys() {
        if !name.starts_with(&folder) {
            continue;
        }
        let lowered = name.to_ascii_lowercase();
        if let Some((_, guid)) = wanted.iter().find(|(suffix, _)| lowered.ends_with(suffix.as_str())) {
            found.insert(*guid, name.as_str());
        }
    }
    found
}

/// Cut every file of a save out of its chunk windows and check each against
/// the digest the manifest gave it.
fn assemble(
    manifest: &Manifest,
    windows: &HashMap<Guid, Vec<u8>>,
) -> Result<Vec<(String, Vec<u8>)>, EpicDownloadError> {
    let mut files = Vec::new();
    for file in &manifest.files {
        if !file.symlink_target.is_empty() {
            continue;
        }
        let mut data = Vec::with_capacity(file.size() as usize);
        for part in &file.parts {
            let window = windows
                .get(&part.guid)
                .ok_or_else(|| EpicDownloadError::Format(format!("{} lacks a chunk", file.name)))?;
            let start = part.offset as usize;
            let end = start
                .checked_add(part.size as usize)
                .filter(|end| *end <= window.len())
                .ok_or_else(|| EpicDownloadError::Format(format!("{} reads past its chunk", file.name)))?;
            data.extend_from_slice(&window[start..end]);
        }
        if file.sha1 != [0; 20] && epic_download::sha1_of(&data) != file.sha1 {
            return Err(EpicDownloadError::Integrity(file.name.clone()));
        }
        files.push((file.name.clone(), data));
    }
    Ok(files)
}

fn is_ignored_save_entry(name: &str) -> bool {
    name.ends_with(PART_SUFFIX)
        || name.eq_ignore_ascii_case(".DS_Store")
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

/// Whether `directory` holds a regular save file anywhere below it. Empty slot
/// folders, which a game makes on its first start, are not a save.
pub fn holds_files(directory: &Path) -> bool {
    let Ok(entries) = fs::read_dir(directory) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => holds_files(&entry.path()),
            Ok(kind) if kind.is_file() => !is_ignored_save_entry(&name),
            _ => false,
        }
    })
}

/// Record each regular save file's size and modification timestamp so a
/// post-exit check can tell whether the play session actually wrote saves.
pub fn snapshot_save_folder(save_dir: &Path) -> SaveSnapshot {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (u64, Option<SystemTime>)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                walk(root, &path, out);
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            if is_ignored_save_entry(&file_name.to_string_lossy()) {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let key = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            out.insert(key, (meta.len(), meta.modified().ok()));
        }
    }
    let mut entries = BTreeMap::new();
    walk(save_dir, save_dir, &mut entries);
    SaveSnapshot { entries }
}

/// Write all of `files` below `save_dir`, or none: every path is vetted before
/// the first byte lands, and a file that already exists is left as it is.
fn write_files(save_dir: &Path, files: &[(String, Vec<u8>)]) -> Result<usize, EpicDownloadError> {
    let mut targets = Vec::with_capacity(files.len());
    for (name, data) in files {
        targets.push((epic_download::install_path(save_dir, name)?, data));
    }
    let mut written = 0;
    for (path, data) in targets {
        if path.exists() {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut partial = path.clone().into_os_string();
        partial.push(PART_SUFFIX);
        let partial = PathBuf::from(partial);
        fs::write(&partial, data)?;
        fs::rename(&partial, &path)?;
        written += 1;
    }
    Ok(written)
}

/// Restore the newest cloud save of `app_name` into `save_dir`, unless the
/// folder already holds files.
pub async fn restore(
    listing: &CloudListing,
    app_name: &str,
    fetcher: &dyn ChunkFetcher,
    save_dir: &Path,
) -> Result<RestoreOutcome, EpicDownloadError> {
    if holds_files(save_dir) {
        return Ok(RestoreOutcome::LocalSavesPresent);
    }
    let Some(manifest_name) = latest_manifest(listing, app_name) else {
        return Ok(RestoreOutcome::NothingInCloud);
    };
    let manifest = epic_download::parse_manifest(&fetcher.fetch(manifest_name.to_string()).await?)?;
    if manifest.install_size() > MAX_SAVE_BYTES {
        return Err(EpicDownloadError::Unsupported("This cloud save is too large to restore.".into()));
    }
    let prefix = chunk_prefix(manifest_name);
    let listed = locate_chunks(listing, &prefix, &manifest);

    // Only the chunks a file actually reads are fetched.
    let mut windows = HashMap::new();
    for chunk in &manifest.chunks {
        let needed = manifest
            .files
            .iter()
            .any(|file| file.parts.iter().any(|part| part.guid == chunk.guid));
        if !needed {
            continue;
        }
        let Some(name) = listed.get(&chunk.guid) else {
            // A save whose data is not all there is not restored half-way.
            return Ok(RestoreOutcome::NothingInCloud);
        };
        let bytes = fetcher.fetch((*name).to_string()).await?;
        windows.insert(chunk.guid, epic_download::decode_chunk(&bytes, chunk)?);
    }

    let files = assemble(&manifest, &windows)?;
    if files.is_empty() {
        return Ok(RestoreOutcome::NothingInCloud);
    }
    let written = write_files(save_dir, &files)?;
    Ok(RestoreOutcome::Restored { files: written })
}

// ---------------------------------------------------------------------------
// Packing and uploading a local save
// ---------------------------------------------------------------------------

/// Epic's chunk rolling hash: reflected CRC-64-ECMA (`0xC96C5795D7870F42`)
/// table, rotated left by 1 bit per input byte.
pub fn rolling_hash(window: &[u8]) -> u64 {
    let mut table = [0u64; 256];
    for (index, slot) in table.iter_mut().enumerate() {
        let mut value = index as u64;
        for _ in 0..8 {
            value = if value & 1 != 0 {
                (value >> 1) ^ 0xC96C_5795_D787_0F42
            } else {
                value >> 1
            };
        }
        *slot = value;
    }
    let mut hash = 0u64;
    for &byte in window {
        hash = hash.rotate_left(1) ^ table[byte as usize];
    }
    hash
}

/// The `ChunksV4/<00..99>` bucket a chunk belongs in: IEEE CRC-32 of the
/// chunk's 16 little-endian GUID bytes, modulo 100.
pub fn data_group(guid: Guid) -> u8 {
    let mut bytes = [0u8; 16];
    for (index, word) in guid.0.iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    ((!crc) % 100) as u8
}

fn random_guid() -> Result<Guid, EpicDownloadError> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw)
        .map_err(|error| EpicDownloadError::Io(format!("random chunk id: {error}")))?;
    Ok(Guid([
        u32::from_le_bytes(raw[0..4].try_into().expect("4")),
        u32::from_le_bytes(raw[4..8].try_into().expect("4")),
        u32::from_le_bytes(raw[8..12].try_into().expect("4")),
        u32::from_le_bytes(raw[12..16].try_into().expect("4")),
    ]))
}

fn zlib_compress(bytes: &[u8]) -> Result<Vec<u8>, EpicDownloadError> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}

fn write_fstring(out: &mut Vec<u8>, text: &str) {
    if text.is_empty() {
        out.extend_from_slice(&0i32.to_le_bytes());
        return;
    }
    if text.is_ascii() {
        out.extend_from_slice(&((text.len() + 1) as i32).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
        out.push(0);
    } else {
        let units: Vec<u16> = text.encode_utf16().collect();
        out.extend_from_slice(&(-((units.len() + 1) as i32)).to_le_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
}

fn write_section(out: &mut Vec<u8>, version: u8, body: impl FnOnce(&mut Vec<u8>)) {
    let mut content = vec![version];
    body(&mut content);
    out.extend_from_slice(&((content.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(&content);
}

/// Encode one 1 MiB chunk window into Epic's v3 binary chunk file format.
pub fn encode_chunk(guid: Guid, window: &[u8]) -> Result<(ChunkInfo, Vec<u8>), EpicDownloadError> {
    let hash = rolling_hash(window);
    let sha1 = epic_download::sha1_of(window);
    let group = data_group(guid);
    let compressed = zlib_compress(window)?;

    let mut bytes = Vec::with_capacity(66 + compressed.len());
    bytes.extend_from_slice(&CHUNK_MAGIC.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&66u32.to_le_bytes());
    bytes.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    for word in guid.0 {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&hash.to_le_bytes());
    bytes.push(STORED_COMPRESSED);
    bytes.extend_from_slice(&sha1);
    bytes.push(CHUNK_HASH_BOTH);
    bytes.extend_from_slice(&(window.len() as u32).to_le_bytes());
    debug_assert_eq!(bytes.len(), 66);
    bytes.extend_from_slice(&compressed);

    let info = ChunkInfo {
        guid,
        rolling_hash: hash,
        sha1,
        group,
        window_size: window.len() as u32,
        file_size: bytes.len() as u64,
    };
    Ok((info, bytes))
}

/// Serialize a `Manifest` into Epic's compressed binary manifest format.
pub fn encode_binary_manifest(manifest: &Manifest) -> Result<Vec<u8>, EpicDownloadError> {
    let mut body = Vec::new();
    // ManifestMeta (v1: includes trailing empty build_id)
    write_section(&mut body, 1, |out| {
        out.extend_from_slice(&manifest.feature_level.to_le_bytes());
        out.push(0); // is_file_data
        out.extend_from_slice(&0u32.to_le_bytes()); // app_id
        write_fstring(out, &manifest.app_name);
        write_fstring(out, &manifest.build_version);
        write_fstring(out, &manifest.launch_exe);
        write_fstring(out, &manifest.launch_command);
        out.extend_from_slice(&0u32.to_le_bytes()); // prerequisite_ids
        write_fstring(out, ""); // prerequisite_name
        write_fstring(out, ""); // prerequisite_path
        write_fstring(out, ""); // prerequisite_args
        write_fstring(out, ""); // build_id
    });
    // ChunkDataList (v0)
    write_section(&mut body, 0, |out| {
        out.extend_from_slice(&(manifest.chunks.len() as u32).to_le_bytes());
        for chunk in &manifest.chunks {
            for word in chunk.guid.0 {
                out.extend_from_slice(&word.to_le_bytes());
            }
        }
        for chunk in &manifest.chunks {
            out.extend_from_slice(&chunk.rolling_hash.to_le_bytes());
        }
        for chunk in &manifest.chunks {
            out.extend_from_slice(&chunk.sha1);
        }
        for chunk in &manifest.chunks {
            out.push(chunk.group);
        }
        for chunk in &manifest.chunks {
            out.extend_from_slice(&chunk.window_size.to_le_bytes());
        }
        for chunk in &manifest.chunks {
            out.extend_from_slice(&(chunk.file_size as i64).to_le_bytes());
        }
    });
    // FileManifestList (v0)
    write_section(&mut body, 0, |out| {
        out.extend_from_slice(&(manifest.files.len() as u32).to_le_bytes());
        for file in &manifest.files {
            write_fstring(out, &file.name);
        }
        for file in &manifest.files {
            write_fstring(out, &file.symlink_target);
        }
        for file in &manifest.files {
            out.extend_from_slice(&file.sha1);
        }
        for _ in &manifest.files {
            out.push(0); // flags
        }
        for _ in &manifest.files {
            out.extend_from_slice(&0u32.to_le_bytes()); // install_tags
        }
        for file in &manifest.files {
            out.extend_from_slice(&(file.parts.len() as u32).to_le_bytes());
            for part in &file.parts {
                out.extend_from_slice(&28u32.to_le_bytes());
                for word in part.guid.0 {
                    out.extend_from_slice(&word.to_le_bytes());
                }
                out.extend_from_slice(&part.offset.to_le_bytes());
                out.extend_from_slice(&part.size.to_le_bytes());
            }
        }
    });
    // CustomFields (v0)
    write_section(&mut body, 0, |out| {
        out.extend_from_slice(&0u32.to_le_bytes());
    });

    let compressed = zlib_compress(&body)?;
    let mut out = Vec::with_capacity(41 + compressed.len());
    out.extend_from_slice(&MANIFEST_MAGIC.to_le_bytes());
    out.extend_from_slice(&41u32.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&epic_download::sha1_of(&body));
    out.push(STORED_COMPRESSED);
    out.extend_from_slice(&manifest.feature_level.to_le_bytes());
    debug_assert_eq!(out.len(), 41);
    out.extend_from_slice(&compressed);
    Ok(out)
}

/// Format a UTC timestamp the way Epic names cloud save manifests:
/// `YYYY.MM.DD-HH.MM.SS`.
pub fn format_utc_stamp(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}.{month:02}.{day:02}-{hour:02}.{minute:02}.{second:02}")
}

/// Read every regular save file under `save_dir`, skipping OS metadata files
/// and symlinks, bounded by `MAX_SAVE_FILES` and `MAX_SAVE_BYTES`.
fn collect_save_files(save_dir: &Path) -> Result<Vec<(String, Vec<u8>)>, EpicDownloadError> {
    fn walk(
        root: &Path,
        dir: &Path,
        total_bytes: &mut u64,
        out: &mut Vec<(String, PathBuf)>,
    ) -> Result<(), EpicDownloadError> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                walk(root, &path, total_bytes, out)?;
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let file_name = entry.file_name();
            if is_ignored_save_entry(&file_name.to_string_lossy()) {
                continue;
            }
            if out.len() >= MAX_SAVE_FILES {
                return Err(EpicDownloadError::Unsupported(
                    "This save folder has too many files to upload.".into(),
                ));
            }
            let len = entry.metadata()?.len();
            *total_bytes = total_bytes.saturating_add(len);
            if *total_bytes > MAX_SAVE_BYTES {
                return Err(EpicDownloadError::Unsupported(
                    "This save folder is too large to upload.".into(),
                ));
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|_| EpicDownloadError::UnsafePath(path.display().to_string()))?;
            let key = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((key, path));
        }
        Ok(())
    }

    let mut discovered = Vec::new();
    let mut total_bytes = 0u64;
    walk(save_dir, save_dir, &mut total_bytes, &mut discovered)?;
    discovered.sort_by(|left, right| left.0.cmp(&right.0));

    let mut files = Vec::with_capacity(discovered.len());
    for (name, path) in discovered {
        let data = fs::read(&path)?;
        files.push((name, data));
    }
    Ok(files)
}

/// Everything ready to be PUT to Epic's cloud storage for one save snapshot.
struct SaveBundle {
    manifest_path: String,
    manifest_bytes: Vec<u8>,
    chunks: Vec<(String, Vec<u8>)>,
    file_count: usize,
}

fn pack_save(
    files: &[(String, Vec<u8>)],
    manifest_app_name: &str,
    stamp: &str,
    window_size: usize,
) -> Result<SaveBundle, EpicDownloadError> {
    let total_stream: usize = files.iter().map(|(_, data)| data.len()).sum();
    let mut stream = Vec::with_capacity(total_stream);
    for (_, data) in files {
        stream.extend_from_slice(data);
    }

    let chunk_count = stream.len().div_ceil(window_size);
    let mut guids = Vec::with_capacity(chunk_count);
    let mut chunk_infos = Vec::with_capacity(chunk_count);
    let mut chunk_payloads = Vec::with_capacity(chunk_count);

    for slice in stream.chunks(window_size) {
        let guid = random_guid()?;
        let mut window = vec![0u8; window_size];
        window[..slice.len()].copy_from_slice(slice);
        let (info, encoded) = encode_chunk(guid, &window)?;
        guids.push(guid);
        chunk_infos.push(info);
        chunk_payloads.push(encoded);
    }

    let mut manifest_files = Vec::with_capacity(files.len());
    let mut cursor = 0usize;
    for (name, data) in files {
        let mut parts = Vec::new();
        let mut left = data.len();
        while left > 0 {
            let chunk_index = cursor / window_size;
            let offset = cursor % window_size;
            let size = left.min(window_size - offset);
            parts.push(ChunkPart {
                guid: guids[chunk_index],
                offset: offset as u32,
                size: size as u32,
            });
            cursor += size;
            left -= size;
        }
        manifest_files.push(ManifestFile {
            name: name.clone(),
            sha1: epic_download::sha1_of(data),
            parts,
            symlink_target: String::new(),
        });
    }

    let manifest = Manifest {
        feature_level: SAVE_FEATURE_LEVEL,
        app_name: manifest_app_name.to_string(),
        build_version: stamp.to_string(),
        launch_exe: String::new(),
        launch_command: String::new(),
        chunks: chunk_infos,
        files: manifest_files,
    };
    let chunks = manifest
        .chunks
        .iter()
        .zip(chunk_payloads)
        .map(|(info, bytes)| (manifest.chunk_path(info), bytes))
        .collect();
    let manifest_bytes = encode_binary_manifest(&manifest)?;

    Ok(SaveBundle {
        manifest_path: format!("manifests/{stamp}.manifest"),
        manifest_bytes,
        chunks,
        file_count: files.len(),
    })
}

fn manifest_matches_local(manifest: &Manifest, local: &[(String, Vec<u8>)]) -> bool {
    let mut remote: Vec<(&str, [u8; 20])> = manifest
        .files
        .iter()
        .filter(|file| file.symlink_target.is_empty())
        .map(|file| (file.name.as_str(), file.sha1))
        .collect();
    if remote.len() != local.len() {
        return false;
    }
    remote.sort_by(|left, right| left.0.cmp(right.0));
    local
        .iter()
        .zip(remote)
        .all(|((name, data), (remote_name, remote_sha1))| {
            name.as_str() == remote_name && epic_download::sha1_of(data) == remote_sha1
        })
}

/// Transport abstraction for uploading cloud saves, so the atomic ordering and
/// failure guarantees are exercised in unit tests without hitting the network.
pub trait ChunkUploader: Send + Sync {
    fn request_write_links(
        &self,
        paths: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<WriteLinks, EpicDownloadError>> + Send + '_>>;

    fn put(
        &self,
        link: String,
        bytes: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(), EpicDownloadError>> + Send + '_>>;
}

/// Upload the local save folder to Epic's cloud. Chunks always land before the
/// manifest so any failure leaves the previous cloud save untouched.
#[allow(clippy::too_many_arguments)]
pub async fn upload(
    listing: &CloudListing,
    app_name: &str,
    manifest_app_name: &str,
    stamp: &str,
    fetcher: &dyn ChunkFetcher,
    uploader: &dyn ChunkUploader,
    save_dir: &Path,
) -> Result<UploadOutcome, EpicDownloadError> {
    upload_with_window(
        listing,
        app_name,
        manifest_app_name,
        stamp,
        CHUNK_WINDOW,
        fetcher,
        uploader,
        save_dir,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn upload_with_window(
    listing: &CloudListing,
    app_name: &str,
    manifest_app_name: &str,
    stamp: &str,
    window_size: usize,
    fetcher: &dyn ChunkFetcher,
    uploader: &dyn ChunkUploader,
    save_dir: &Path,
) -> Result<UploadOutcome, EpicDownloadError> {
    let files = collect_save_files(save_dir)?;
    if files.is_empty() {
        return Ok(UploadOutcome::NoLocalSaves);
    }

    if let Some(latest_name) = latest_manifest(listing, app_name)
        && let Ok(raw) = fetcher.fetch(latest_name.to_string()).await
        && let Ok(remote_manifest) = epic_download::parse_manifest(&raw)
        && manifest_matches_local(&remote_manifest, &files)
    {
        return Ok(UploadOutcome::AlreadyUpToDate);
    }

    let bundle = pack_save(&files, manifest_app_name, stamp, window_size)?;

    // Request write links for every chunk and the manifest before uploading a
    // single byte, batched so large saves stay within request size limits.
    let mut all_paths: Vec<String> = bundle.chunks.iter().map(|(path, _)| path.clone()).collect();
    all_paths.push(bundle.manifest_path.clone());

    let mut links = WriteLinks::default();
    for batch in all_paths.chunks(WRITE_LINK_BATCH) {
        let partial = uploader.request_write_links(batch.to_vec()).await?;
        links.files.extend(partial.files);
    }

    let mut chunk_jobs = Vec::with_capacity(bundle.chunks.len());
    for (path, bytes) in bundle.chunks {
        let link = links
            .resolve(&path)
            .ok_or_else(|| EpicDownloadError::Network(format!("no write link for {path}")))?
            .to_string();
        chunk_jobs.push((link, bytes));
    }
    let manifest_link = links
        .resolve(&bundle.manifest_path)
        .ok_or_else(|| {
            EpicDownloadError::Network(format!("no write link for {}", bundle.manifest_path))
        })?
        .to_string();

    let chunk_count = chunk_jobs.len();
    // Upload every chunk first; any error aborts before the manifest is sent.
    let mut uploads = stream::iter(chunk_jobs)
        .map(|(link, bytes)| uploader.put(link, bytes))
        .buffer_unordered(CONCURRENT_UPLOADS);
    while let Some(result) = uploads.next().await {
        result?;
    }

    uploader.put(manifest_link, bundle.manifest_bytes).await?;
    Ok(UploadOutcome::Uploaded {
        files: bundle.file_count,
        chunks: chunk_count,
    })
}

// ---------------------------------------------------------------------------
// Where a save lives
// ---------------------------------------------------------------------------

/// The folder an Epic save template names, inside this game's Wine prefix.
/// `None` when the template uses something Orivo does not know, or would lead
/// outside the prefix and the game's own folder: restoring nowhere is better
/// than restoring somewhere a template chose.
pub fn resolve_save_folder(
    template: &str,
    wine_prefix: &Path,
    install_dir: &Path,
    epic_id: &str,
) -> Option<PathBuf> {
    if epic_id.is_empty() || !epic_id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let drive = wine_prefix.join("drive_c");
    let profile = drive.join("users").join(WINE_USER);
    let appdata_root = profile.join("AppData");
    let appdata = appdata_root.join("Local");
    let normalised = template.replace('\\', "/");
    let mut folder = PathBuf::new();
    for (index, part) in normalised.split('/').enumerate() {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            if !folder.pop() {
                return None;
            }
            continue;
        }
        if part.contains(':') || part.contains('\0') {
            return None;
        }
        if part.starts_with('{') && part.ends_with('}') {
            let known = match part.to_ascii_lowercase().as_str() {
                "{appdata}" => appdata.clone(),
                "{locallow}" => appdata_root.join("LocalLow"),
                "{roaming}" => appdata_root.join("Roaming"),
                "{userdir}" => profile.join("Documents"),
                "{userprofile}" => profile.clone(),
                "{usersavedgames}" => profile.join("Saved Games"),
                "{installdir}" => install_dir.to_path_buf(),
                "{epicid}" => {
                    folder.push(epic_id);
                    continue;
                }
                _ => return None,
            };
            // A location may only open the template: `a/{AppData}` is nonsense.
            if index != 0 && !folder.as_os_str().is_empty() {
                return None;
            }
            folder = known;
            continue;
        }
        if part.contains('{') || part.contains('}') {
            return None;
        }
        if folder.as_os_str().is_empty() {
            return None;
        }
        // Epic's Windows templates sometimes spell standard AppData subfolders
        // in lowercase (e.g. `{appdata}/../locallow/...`), which would diverge
        // from Wine's `LocalLow` on a case-sensitive volume.
        if folder == appdata_root {
            let canonical = match part.to_ascii_lowercase().as_str() {
                "local" => "Local",
                "locallow" => "LocalLow",
                "roaming" => "Roaming",
                _ => part,
            };
            folder.push(canonical);
        } else {
            folder.push(part);
        }
    }
    let inside = |root: &Path| folder.starts_with(root) && folder != root;
    // A save sits in a game's own folder, never in the profile's shared ones.
    let shared = [
        profile.clone(),
        appdata_root.clone(),
        appdata,
        appdata_root.join("LocalLow"),
        appdata_root.join("Roaming"),
        profile.join("Documents"),
        profile.join("Saved Games"),
    ];
    let folder_lower = folder.to_string_lossy().to_ascii_lowercase();
    let is_shared = shared
        .iter()
        .any(|candidate| candidate.to_string_lossy().to_ascii_lowercase() == folder_lower);
    let in_profile = inside(&profile) && !is_shared;
    (folder.is_absolute() && (in_profile || inside(install_dir))).then_some(folder)
}

// ---------------------------------------------------------------------------
// Over the network
// ---------------------------------------------------------------------------

/// Reads a listed cloud file through the short-lived link the service gave.
struct LinkFetcher {
    client: reqwest::Client,
    links: BTreeMap<String, String>,
}

impl ChunkFetcher for LinkFetcher {
    fn fetch(
        &self,
        path: String,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, EpicDownloadError>> + Send + '_>> {
        Box::pin(async move {
            let link = self
                .links
                .get(&path)
                .filter(|link| link.starts_with("https://"))
                .ok_or_else(|| EpicDownloadError::Network("no link for a cloud save file".into()))?;
            let mut last_error = String::from("no answer");
            for attempt in 0..3u32 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                }
                match self.client.get(link).send().await {
                    Ok(response) if response.status().is_success() => match response.bytes().await {
                        Ok(bytes) => return Ok(bytes.to_vec()),
                        Err(error) => last_error = error.to_string(),
                    },
                    Ok(response) => last_error = format!("the server answered {}", response.status()),
                    Err(error) => last_error = error.to_string(),
                }
            }
            Err(EpicDownloadError::Network(last_error))
        })
    }
}

/// Requests presigned `writeLink`s through Epic's API and PUTs raw bytes to S3
/// with no bearer token attached (S3 presigned URLs reject extra auth headers).
struct EpicUploader {
    session: crate::source_epic::CloudSaveSession,
    app_name: String,
    client: reqwest::Client,
}

impl ChunkUploader for EpicUploader {
    fn request_write_links(
        &self,
        paths: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<WriteLinks, EpicDownloadError>> + Send + '_>> {
        Box::pin(async move {
            let body = self
                .session
                .write_links(&self.app_name, &paths)
                .await
                .map_err(|error| EpicDownloadError::Network(error.to_string()))?;
            WriteLinks::parse(&body)
        })
    }

    fn put(
        &self,
        link: String,
        bytes: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(), EpicDownloadError>> + Send + '_>> {
        Box::pin(async move {
            if !link.starts_with("https://") {
                return Err(EpicDownloadError::Network(
                    "refused non-HTTPS cloud save upload link".into(),
                ));
            }
            let mut last_error = String::from("no answer");
            for attempt in 0..3u32 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(attempt))).await;
                }
                match self.client.put(&link).body(bytes.clone()).send().await {
                    Ok(response) if response.status().is_success() => return Ok(()),
                    Ok(response) => {
                        let status = response.status();
                        last_error = format!("the server answered {status}");
                        // 4xx on a presigned S3 PUT will not succeed on retry.
                        if status.is_client_error() {
                            break;
                        }
                    }
                    Err(error) => last_error = error.to_string(),
                }
            }
            Err(EpicDownloadError::Network(last_error))
        })
    }
}

/// Bring the account's cloud save for one Orivo-installed Epic game onto this
/// Mac when it has none here, and return a snapshot of the save folder so the
/// exit monitor knows whether to upload changes afterwards.
/// Every failure is a message, never a reason to stop the game from starting.
pub async fn prepare_for_launch(
    namespace: &str,
    catalog_item_id: &str,
    app_name: &str,
    install_dir: &Path,
    wine_prefix: &Path,
) -> Result<(RestoreOutcome, Option<PreparedCloudSync>), String> {
    let work = async {
        let session = crate::source_epic::CloudSaveSession::open()
            .await
            .map_err(|error| error.to_string())?;
        let (template, listing) = futures_util::future::join(
            session.template(namespace, catalog_item_id, app_name),
            session.listing(app_name),
        )
        .await;
        let Some(template) = template.map_err(|error| error.to_string())? else {
            return Ok((RestoreOutcome::NothingInCloud, None));
        };
        let body = listing.map_err(|error| error.to_string())?;
        let Some(save_dir) =
            resolve_save_folder(&template, wine_prefix, install_dir, session.account_id())
        else {
            return Ok((RestoreOutcome::NothingInCloud, None));
        };
        let listing = CloudListing::parse(&body).map_err(|error| error.to_string())?;
        let fetcher = LinkFetcher {
            client: epic_download::download_client().map_err(|error| error.to_string())?,
            links: listing.files.clone(),
        };
        let outcome = restore(&listing, app_name, &fetcher, &save_dir)
            .await
            .map_err(|error| error.to_string())?;
        let before = snapshot_save_folder(&save_dir);
        let prepared = PreparedCloudSync {
            namespace: namespace.to_string(),
            catalog_item_id: catalog_item_id.to_string(),
            app_name: app_name.to_string(),
            save_dir,
            before,
        };
        Ok((outcome, Some(prepared)))
    };
    tokio::time::timeout(RESTORE_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err("Epic's cloud did not answer in time".into()))
}

/// Upload the game's save folder after the Wine process exits, only if the
/// session actually modified local saves.
pub async fn upload_for_exit(prepared: &PreparedCloudSync) -> Result<UploadOutcome, String> {
    let after = snapshot_save_folder(&prepared.save_dir);
    if after.is_empty() {
        return Ok(UploadOutcome::NoLocalSaves);
    }
    if after == prepared.before {
        return Ok(UploadOutcome::AlreadyUpToDate);
    }
    upload_folder(
        &prepared.namespace,
        &prepared.catalog_item_id,
        &prepared.app_name,
        &prepared.save_dir,
    )
    .await
}

/// Upload a local Epic save folder directly to Epic's cloud storage.
pub async fn upload_folder(
    namespace: &str,
    catalog_item_id: &str,
    app_name: &str,
    save_dir: &Path,
) -> Result<UploadOutcome, String> {
    let session = crate::source_epic::CloudSaveSession::open()
        .await
        .map_err(|error| error.to_string())?;
    upload_folder_with_session(&session, namespace, catalog_item_id, app_name, save_dir).await
}

async fn upload_folder_with_session(
    session: &crate::source_epic::CloudSaveSession,
    namespace: &str,
    catalog_item_id: &str,
    app_name: &str,
    save_dir: &Path,
) -> Result<UploadOutcome, String> {
    let work = async {
        let body = session
            .listing(app_name)
            .await
            .map_err(|error| error.to_string())?;
        let listing = CloudListing::parse(&body).map_err(|error| error.to_string())?;
        let client = epic_download::download_client().map_err(|error| error.to_string())?;
        let fetcher = LinkFetcher {
            client: client.clone(),
            links: listing.files.clone(),
        };
        let uploader = EpicUploader {
            session: session.clone(),
            app_name: app_name.to_string(),
            client,
        };
        let manifest_app_name = format!(
            "{namespace}:{catalog_item_id}:{app_name}:{}",
            session.account_id()
        );
        let stamp = format_utc_stamp(SystemTime::now());
        upload(
            &listing,
            app_name,
            &manifest_app_name,
            &stamp,
            &fetcher,
            &uploader,
            save_dir,
        )
        .await
        .map_err(|error| error.to_string())
    };
    tokio::time::timeout(UPLOAD_TIMEOUT, work)
        .await
        .unwrap_or_else(|_| Err("Epic's cloud did not finish uploading in time".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epic_download::tests::build;
    use std::sync::Mutex;

    struct MemoryFetcher {
        files: HashMap<String, Vec<u8>>,
        requested: Mutex<Vec<String>>,
    }

    impl ChunkFetcher for MemoryFetcher {
        fn fetch(
            &self,
            path: String,
        ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, EpicDownloadError>> + Send + '_>> {
            Box::pin(async move {
                self.requested.lock().unwrap().push(path.clone());
                self.files
                    .get(&path)
                    .cloned()
                    .ok_or_else(|| EpicDownloadError::Network(format!("404 {path}")))
            })
        }
    }

    struct MemoryUploader {
        prefix: String,
        uploaded: Mutex<Vec<(String, Vec<u8>)>>,
        fail_on_substr: Option<String>,
    }

    impl ChunkUploader for MemoryUploader {
        fn request_write_links(
            &self,
            paths: Vec<String>,
        ) -> Pin<Box<dyn Future<Output = Result<WriteLinks, EpicDownloadError>> + Send + '_>>
        {
            Box::pin(async move {
                let files = paths
                    .into_iter()
                    .map(|path| {
                        let key = format!("{}/{path}", self.prefix);
                        let link = format!("https://s3.example/{key}");
                        (key, link)
                    })
                    .collect();
                Ok(WriteLinks { files })
            })
        }

        fn put(
            &self,
            link: String,
            bytes: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(), EpicDownloadError>> + Send + '_>> {
            Box::pin(async move {
                if let Some(needle) = &self.fail_on_substr
                    && link.contains(needle)
                {
                    return Err(EpicDownloadError::Network("simulated upload error".into()));
                }
                let key = link
                    .strip_prefix("https://s3.example/")
                    .unwrap_or(&link)
                    .to_string();
                self.uploaded.lock().unwrap().push((key, bytes));
                Ok(())
            })
        }
    }

    const APP: &str = "Boga";
    const MANIFEST_NAME: &str = "savesync/acct/Boga/manifests/2026.12.11-23.18.56.manifest";

    fn scratch(label: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "orivo-cloud-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    /// A cloud holding one save made of the given files, split into small
    /// chunks, the chunk folder named `chunk_folder`.
    fn cloud(files: &[(&str, &[u8])], chunk_folder: &str) -> (CloudListing, MemoryFetcher) {
        let built = build(files, 64);
        let manifest = epic_download::parse_manifest(&built.manifest).unwrap();
        let mut store = HashMap::new();
        let mut listing = CloudListing::default();
        store.insert(MANIFEST_NAME.to_string(), built.manifest.clone());
        listing.files.insert(MANIFEST_NAME.to_string(), "link".into());
        for chunk in &manifest.chunks {
            let original = manifest.chunk_path(chunk);
            let name = format!(
                "savesync/acct/Boga/{chunk_folder}/{}",
                original.split_once('/').unwrap().1
            );
            store.insert(name.clone(), built.chunks[&original].clone());
            listing.files.insert(name, "link".into());
        }
        (
            listing,
            MemoryFetcher {
                files: store,
                requested: Mutex::new(Vec::new()),
            },
        )
    }

    fn sample() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("profile/profile.dat", (0..300u32).map(|value| (value % 251) as u8).collect()),
            ("autosave0/checkpoint.dat", (0..150u32).map(|value| (value * 3 % 255) as u8).collect()),
            ("empty.cfg", Vec::new()),
        ]
    }

    fn refs<'a>(files: &'a [(&'static str, Vec<u8>)]) -> Vec<(&'static str, &'a [u8])> {
        files.iter().map(|(name, data)| (*name, data.as_slice())).collect()
    }

    #[test]
    fn parses_the_listing_and_picks_the_newest_save_of_this_game_only() {
        let body = br#"{"files": {
            "savesync/acct/Boga/manifests/2026.12.01-10.00.00.manifest": {"readLink": "https://a"},
            "savesync/acct/Boga/manifests/2026.12.11-23.18.56.manifest": {"readLink": "https://b"},
            "savesync/acct/Other/manifests/2027.01.01-00.00.00.manifest": {"readLink": "https://c"},
            "savesync/acct/Boga/ChunksV4/00/x_AA.chunk": {"readLink": "https://d"}
        }}"#;
        let listing = CloudListing::parse(body).unwrap();
        assert_eq!(listing.files.len(), 4);
        assert_eq!(latest_manifest(&listing, "Boga"), Some(MANIFEST_NAME));
        assert_eq!(latest_manifest(&listing, "boga"), Some(MANIFEST_NAME));
        assert_eq!(latest_manifest(&listing, "Missing"), None);
        assert!(CloudListing::parse(b"not json").is_err());
    }

    #[test]
    fn restores_every_file_even_when_the_chunk_folder_is_named_differently() {
        for folder in ["ChunksV4", "ChunksV3", "chunks"] {
            let files = sample();
            let (listing, fetcher) = cloud(&refs(&files), folder);
            let save_dir = scratch("restore").join("save");
            let outcome = tauri::async_runtime::block_on(restore(&listing, APP, &fetcher, &save_dir)).unwrap();
            assert_eq!(outcome, RestoreOutcome::Restored { files: 3 }, "{folder}");
            for (name, data) in &files {
                assert_eq!(&fs::read(save_dir.join(name)).unwrap(), data, "{folder} {name}");
            }
            // No half-written file is left behind.
            assert!(!save_dir.join("profile/profile.dat.orivo-part").exists());
            fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn leaves_a_save_that_is_already_on_this_mac_alone_and_never_asks_the_cloud() {
        let files = sample();
        let (listing, fetcher) = cloud(&refs(&files), "ChunksV4");
        let save_dir = scratch("present").join("save");
        fs::create_dir_all(save_dir.join("autosave0")).unwrap();
        fs::write(save_dir.join("autosave0/checkpoint.dat"), b"my progress").unwrap();

        let outcome = tauri::async_runtime::block_on(restore(&listing, APP, &fetcher, &save_dir)).unwrap();
        assert_eq!(outcome, RestoreOutcome::LocalSavesPresent);
        assert_eq!(fs::read(save_dir.join("autosave0/checkpoint.dat")).unwrap(), b"my progress");
        assert!(fetcher.requested.lock().unwrap().is_empty());
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn empty_slot_folders_do_not_count_as_a_save() {
        let save_dir = scratch("slots").join("save");
        fs::create_dir_all(save_dir.join("autosave0")).unwrap();
        fs::create_dir_all(save_dir.join("quicksave1")).unwrap();
        fs::write(save_dir.join(".DS_Store"), b"finder").unwrap();
        assert!(!holds_files(&save_dir));
        fs::write(save_dir.join("quicksave1/checkpoint.dat"), b"x").unwrap();
        assert!(holds_files(&save_dir));
        assert!(!holds_files(&save_dir.join("missing")));
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn does_nothing_when_the_cloud_has_no_save_for_the_game() {
        let (_, fetcher) = cloud(&refs(&sample()), "ChunksV4");
        let save_dir = scratch("none").join("save");
        let outcome = tauri::async_runtime::block_on(restore(&CloudListing::default(), APP, &fetcher, &save_dir)).unwrap();
        assert_eq!(outcome, RestoreOutcome::NothingInCloud);
        assert!(!save_dir.exists());
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_save_with_a_missing_chunk_is_not_restored_half_way() {
        let files = sample();
        let (mut listing, fetcher) = cloud(&refs(&files), "ChunksV4");
        let dropped = listing.files.keys().find(|name| name.contains("ChunksV4")).cloned().unwrap();
        listing.files.remove(&dropped);
        let save_dir = scratch("partial").join("save");
        let outcome = tauri::async_runtime::block_on(restore(&listing, APP, &fetcher, &save_dir)).unwrap();
        assert_eq!(outcome, RestoreOutcome::NothingInCloud);
        assert!(!holds_files(&save_dir));
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_damaged_chunk_fails_the_restore_and_writes_nothing() {
        let files = sample();
        let (listing, mut fetcher) = cloud(&refs(&files), "ChunksV4");
        let victim = fetcher.files.keys().find(|name| name.contains("ChunksV4")).cloned().unwrap();
        let bytes = fetcher.files.get_mut(&victim).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        let save_dir = scratch("damaged").join("save");
        let outcome = tauri::async_runtime::block_on(restore(&listing, APP, &fetcher, &save_dir));
        assert!(outcome.is_err());
        assert!(!holds_files(&save_dir));
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_whose_bytes_disagree_with_the_manifest_digest_is_refused() {
        let guid = Guid([1, 2, 3, 4]);
        let manifest_with = |sha1: [u8; 20]| Manifest {
            feature_level: 18,
            app_name: String::new(),
            build_version: String::new(),
            launch_exe: String::new(),
            launch_command: String::new(),
            chunks: Vec::new(),
            files: vec![ManifestFile {
                name: "profile.dat".into(),
                sha1,
                parts: vec![ChunkPart { guid, offset: 2, size: 4 }],
                symlink_target: String::new(),
            }],
        };
        let windows = HashMap::from([(guid, b"xxSAVEyy".to_vec())]);

        let good = assemble(&manifest_with(epic_download::sha1_of(b"SAVE")), &windows).unwrap();
        assert_eq!(good, vec![("profile.dat".to_string(), b"SAVE".to_vec())]);
        assert!(matches!(
            assemble(&manifest_with(epic_download::sha1_of(b"other")), &windows),
            Err(EpicDownloadError::Integrity(_))
        ));
        let mut short = manifest_with([0; 20]);
        short.files[0].parts[0].size = 99;
        assert!(matches!(assemble(&short, &windows), Err(EpicDownloadError::Format(_))));
    }

    #[test]
    fn refuses_a_manifest_path_that_leaves_the_save_folder() {
        let save_dir = scratch("unsafe").join("save");
        let files = vec![("../../escape.txt".to_string(), b"x".to_vec())];
        assert!(write_files(&save_dir, &files).is_err());
        assert!(!save_dir.parent().unwrap().parent().unwrap().join("escape.txt").exists());
        fs::remove_dir_all(save_dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn resolves_an_epic_save_template_inside_the_prefix() {
        let prefix = Path::new("/data/wine-prefixes/orivo-epic-whisky");
        let install = prefix.join("drive_c/Games/Boga");
        let id = "c75346c753d1473c9819b5d800705de5";

        // Matches Epic's real lowercase catalog template for Death Stranding.
        let found = resolve_save_folder(
            "{appdata}/../locallow/KojimaProductions/DeathStranding/{EpicID}/",
            prefix,
            &install,
            id,
        )
        .unwrap();
        assert_eq!(
            found,
            prefix.join(format!(
                "drive_c/users/crossover/AppData/LocalLow/KojimaProductions/DeathStranding/{id}"
            ))
        );
        assert_eq!(
            resolve_save_folder("{UserSavedGames}\\Some Game", prefix, &install, id).unwrap(),
            prefix.join("drive_c/users/crossover/Saved Games/Some Game")
        );
        assert_eq!(
            resolve_save_folder("{InstallDir}/Saves", prefix, &install, id).unwrap(),
            install.join("Saves")
        );
    }

    #[test]
    fn refuses_a_template_that_would_leave_the_prefix_or_is_not_understood() {
        let prefix = Path::new("/data/wine-prefixes/orivo-epic-whisky");
        let install = prefix.join("drive_c/Games/Boga");
        let id = "abc123";
        for template in [
            "{AppData}/../../../../../../../../etc",
            "{AppData}/..",
            "{appdata}/../locallow",
            "/etc/passwd",
            "C:/Windows",
            "{Unknown}/Saves",
            "Saves/{AppData}",
            "{AppData}/{Mystery}",
            "{AppData}/Studio/{EpicID",
            "",
        ] {
            assert_eq!(resolve_save_folder(template, prefix, &install, id), None, "{template}");
        }
        assert_eq!(resolve_save_folder("{AppData}/Studio", prefix, &install, "../x"), None);
        assert_eq!(resolve_save_folder("{AppData}/Studio", prefix, &install, ""), None);
    }

    #[test]
    fn computes_epic_chunk_group_and_utc_manifest_stamps() {
        // Real GUID -> group pairs observed in Epic Games Launcher cloud saves.
        assert_eq!(data_group(Guid([0x167EC7BC, 0x4F96BCF0, 0x9D149D96, 0xC8A99A81])), 92);
        assert_eq!(data_group(Guid([0x40ADF347, 0x43C1E6FB, 0x866621A2, 0x87358788])), 97);
        assert_eq!(data_group(Guid([0xED59E9A5, 0x40B67AC3, 0x4F89FA93, 0xE48A2ED4])), 0);

        assert_eq!(format_utc_stamp(UNIX_EPOCH), "1970.01.01-00.00.00");
        assert_eq!(
            format_utc_stamp(UNIX_EPOCH + Duration::from_secs(1_709_251_199)),
            "2024.02.29-23.59.59"
        );
        assert_eq!(
            format_utc_stamp(UNIX_EPOCH + Duration::from_secs(1_709_251_200)),
            "2024.03.01-00.00.00"
        );
    }

    #[test]
    fn encodes_and_uploads_chunks_before_manifest_and_round_trips_through_restore() {
        let root = scratch("upload-roundtrip");
        let source_dir = root.join("local");
        let files = sample();
        for (name, data) in &files {
            let path = source_dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, data).unwrap();
        }
        // OS junk files must never enter the cloud save.
        fs::write(source_dir.join(".DS_Store"), b"ignore me").unwrap();

        let empty_fetcher = MemoryFetcher {
            files: HashMap::new(),
            requested: Mutex::new(Vec::new()),
        };
        let uploader = MemoryUploader {
            prefix: "savesync/acct/Boga".into(),
            uploaded: Mutex::new(Vec::new()),
            fail_on_substr: None,
        };

        let outcome = tauri::async_runtime::block_on(upload_with_window(
            &CloudListing::default(),
            APP,
            "ns:item:Boga:acct",
            "2026.12.15-18.30.00",
            128,
            &empty_fetcher,
            &uploader,
            &source_dir,
        ))
        .unwrap();

        let uploaded = uploader.uploaded.lock().unwrap().clone();
        assert_eq!(
            outcome,
            UploadOutcome::Uploaded {
                files: 3,
                chunks: (450usize).div_ceil(128),
            }
        );
        // The manifest MUST be the very last object written.
        assert!(uploaded.last().unwrap().0.ends_with("/manifests/2026.12.15-18.30.00.manifest"));
        for (key, _) in &uploaded[..uploaded.len() - 1] {
            assert!(key.contains("/ChunksV4/"), "chunk before manifest: {key}");
        }

        // Feed the uploaded cloud straight back into `restore` on a clean folder.
        let mut listing = CloudListing::default();
        let mut store = HashMap::new();
        for (key, bytes) in uploaded {
            listing.files.insert(key.clone(), format!("https://s3.example/{key}"));
            store.insert(key, bytes);
        }
        let fetcher = MemoryFetcher {
            files: store,
            requested: Mutex::new(Vec::new()),
        };
        let restored_dir = root.join("restored");
        let restored = tauri::async_runtime::block_on(restore(&listing, APP, &fetcher, &restored_dir)).unwrap();
        assert_eq!(restored, RestoreOutcome::Restored { files: 3 });
        for (name, data) in &files {
            assert_eq!(&fs::read(restored_dir.join(name)).unwrap(), data, "{name}");
        }
        assert!(!restored_dir.join(".DS_Store").exists());

        // Uploading again when nothing changed does zero PUTs.
        let second_uploader = MemoryUploader {
            prefix: "savesync/acct/Boga".into(),
            uploaded: Mutex::new(Vec::new()),
            fail_on_substr: None,
        };
        let second = tauri::async_runtime::block_on(upload_with_window(
            &listing,
            APP,
            "ns:item:Boga:acct",
            "2026.12.15-18.35.00",
            128,
            &fetcher,
            &second_uploader,
            &source_dir,
        ))
        .unwrap();
        assert_eq!(second, UploadOutcome::AlreadyUpToDate);
        assert!(second_uploader.uploaded.lock().unwrap().is_empty());

        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failed_chunk_upload_never_uploads_the_manifest() {
        let root = scratch("upload-fail");
        let source_dir = root.join("local");
        fs::create_dir_all(&source_dir).unwrap();
        fs::write(source_dir.join("save.dat"), vec![42u8; 300]).unwrap();

        let fetcher = MemoryFetcher {
            files: HashMap::new(),
            requested: Mutex::new(Vec::new()),
        };
        let uploader = MemoryUploader {
            prefix: "savesync/acct/Boga".into(),
            uploaded: Mutex::new(Vec::new()),
            fail_on_substr: Some("/ChunksV4/".into()),
        };
        let result = tauri::async_runtime::block_on(upload_with_window(
            &CloudListing::default(),
            APP,
            "ns:item:Boga:acct",
            "2026.12.15-18.30.00",
            128,
            &fetcher,
            &uploader,
            &source_dir,
        ));
        assert!(result.is_err());
        assert!(
            uploader
                .uploaded
                .lock()
                .unwrap()
                .iter()
                .all(|(key, _)| !key.ends_with(".manifest")),
            "manifest must never be uploaded if a chunk failed"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn write_links_require_https_and_match_prefixed_or_relative_keys() {
        let body = br#"{"files": {
            "savesync/acct/Boga/manifests/2026.12.15-18.30.00.manifest": {"writeLink": "https://s3.example/m"},
            "ChunksV4/01/abc.chunk": {"writeLink": "https://s3.example/c"},
            "ChunksV4/02/insecure.chunk": {"writeLink": "http://s3.example/bad"}
        }}"#;
        let links = WriteLinks::parse(body).unwrap();
        assert_eq!(
            links.resolve("manifests/2026.12.15-18.30.00.manifest"),
            Some("https://s3.example/m")
        );
        assert_eq!(links.resolve("ChunksV4/01/abc.chunk"), Some("https://s3.example/c"));
        assert_eq!(links.resolve("ChunksV4/02/insecure.chunk"), None);
    }

    #[test]
    fn snapshot_detects_when_a_session_modified_or_added_a_save() {
        let root = scratch("snapshot");
        let dir = root.join("save");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("slot0.dat"), b"abc").unwrap();
        let before = snapshot_save_folder(&dir);
        assert!(!before.is_empty());
        assert_eq!(before, snapshot_save_folder(&dir));

        fs::write(dir.join("slot1.dat"), b"defg").unwrap();
        let after = snapshot_save_folder(&dir);
        assert_ne!(before, after);
        fs::remove_dir_all(&root).unwrap();
    }
}
