//! Orivo's Whisky / D3DMetal runner: a real WebAssembly plugin written against
//! the published `orivo-plugin@1` contract and loaded by the host under the
//! same sandbox as any third-party runner.
//!
//! It knows one thing — which Windows `.exe` files in a granted folder look
//! like launchable games rather than installers, uninstallers, or crash
//! handlers — and it is deliberately unable to know anything else. It calls
//! `host-files.list-directory` on the single `games` grant and never calls
//! `read-file`, so saves, configuration files, and credentials in that folder
//! are unreachable by construction.
//!
//! The host owns everything that touches macOS: validating Whisky's `wine64`
//! binary, isolating a private Orivo Wine prefix (never mutating Whisky's
//! `BottleVM.plist` or container bottles), advertising AVX for Rosetta 2, and
//! keeping DXVK out of D3DMetal launches. Orivo never ships Whisky, Wine, or
//! Apple's Game Porting Toolkit.

wit_bindgen::generate!({
    world: "runner-plugin",
    path: "../../wit",
});

use exports::orivo::plugin::{
    plugin_core::{Guest as CoreGuest, Health, Identity},
    runner::{
        Guest as RunnerGuest, LaunchIntent, ProfileValidation, RunnerGamePage, RunnerProfile,
    },
};
use orivo::plugin::{
    host_files::{self, DirectoryEntry},
    host_journal::{self, JournalLevel},
    types::{
        ExtensionKind, ExternalReference, GameCandidate, PageInfo, PageRequest, PluginError,
        PluginErrorCode,
    },
};

const PLUGIN_ID: &str = "com.orivo.whisky";
/// Must equal `package/manifest.json`'s `version` and `Cargo.toml`'s: the
/// registry's pre-install gate asks the component who it is and refuses a
/// package that disagrees with its own manifest.
const PLUGIN_VERSION: &str = "1.0.0";
/// Matches `runner_commands::DEFAULT_DIRECTORY_SLOT` so adding a folder needs
/// no per-plugin knowledge in the host.
const GAMES_GRANT: &str = "games";

const GAME_SUFFIX: &str = ".exe";
const PLATFORM: &str = "Windows";

/// Namespace no plain filename can enter: the host never lists a name
/// containing `:`, so a hex-encoded reference can never collide with a plain
/// name and remains within `plugin_manifest::valid_opaque_id`'s grammar.
const REFERENCE_PREFIX: &str = "x:";
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Hex spends two digits per byte inside the 256-byte external reference cap.
const MAX_NAME_BYTES: usize = (256 - REFERENCE_PREFIX.len()) / 2;
const MAX_PAGE_GAMES: usize = 100;

/// Lower-case filename prefixes of Windows helpers, installers, uninstallers,
/// redistributables, and crash reporters that commonly sit beside a game `.exe`
/// and should never appear as library cards.
const IGNORED_STEM_PREFIXES: [&str; 12] = [
    "unins",
    "uninstall",
    "setup",
    "install",
    "vcredist",
    "dxsetup",
    "ueprereqsetup",
    "ue4prereqsetup",
    "dotnetfx",
    "crashreportclient",
    "unitycrashhandler",
    "easyanticheat_setup",
];

const IGNORED_STEM_EXACT: [&str; 4] = ["redist", "vc_redist", "ndp", "directx"];

struct Whisky;

impl CoreGuest for Whisky {
    fn get_identity() -> Identity {
        Identity {
            id: PLUGIN_ID.into(),
            version: PLUGIN_VERSION.into(),
            extensions: vec![ExtensionKind::Runner],
        }
    }

    fn health_check() -> Result<Health, PluginError> {
        // Health runs under the probe budget with no grants between install
        // and configuration. Whether Whisky's `wine64` binary exists on macOS
        // is a host question about the configured profile.
        Ok(Health {
            ready: true,
            message: None,
        })
    }
}

impl RunnerGuest for Whisky {
    fn validate_profile(profile: RunnerProfile) -> Result<ProfileValidation, PluginError> {
        if profile.id.trim().is_empty() || profile.display_name.trim().is_empty() {
            return Ok(ProfileValidation {
                valid: false,
                message: Some("This Whisky profile needs a name.".into()),
            });
        }
        Ok(ProfileValidation {
            valid: true,
            message: None,
        })
    }

    fn discover_page(
        profile_id: String,
        request: PageRequest,
    ) -> Result<RunnerGamePage, PluginError> {
        if profile_id.trim().is_empty() {
            return Err(error(
                PluginErrorCode::InvalidInput,
                "Orivo asked about a Whisky profile with no name.",
            ));
        }
        let entries = host_files::list_directory(GAMES_GRANT)?;
        let start = match request.cursor.as_deref() {
            None => 0,
            Some(cursor) => parse_cursor(cursor)?,
        };
        let limit = (request.limit.max(1) as usize).min(MAX_PAGE_GAMES);

        let mut games = Vec::new();
        let mut next_cursor = None;
        let mut skipped = 0_usize;
        let mut unaddressable = 0_usize;

        for (index, entry) in entries.iter().enumerate().skip(start) {
            let Some(suffix_len) = game_suffix(entry) else {
                skipped += 1;
                continue;
            };
            if entry.name.len() > MAX_NAME_BYTES {
                unaddressable += 1;
                continue;
            }
            if games.len() == limit {
                next_cursor = Some(index.to_string());
                break;
            }
            games.push(candidate(&entry.name, suffix_len));
        }

        host_journal::log(
            JournalLevel::Info,
            &format!(
                "{} Windows game(s) on this page; skipped {skipped} non-game entries and \
                 {unaddressable} name(s) Orivo cannot refer to",
                games.len()
            ),
        );

        Ok(RunnerGamePage {
            page: PageInfo {
                complete: next_cursor.is_none(),
                next_cursor,
            },
            games,
        })
    }

    fn prepare_launch(
        profile_id: String,
        game_reference: String,
    ) -> Result<LaunchIntent, PluginError> {
        if profile_id.trim().is_empty() {
            return Err(error(
                PluginErrorCode::InvalidInput,
                "Orivo asked to launch a Whisky game without a profile.",
            ));
        }
        let offerable = decode_name(&game_reference).is_some_and(|name| {
            name.len() <= MAX_NAME_BYTES
                && listable_name(&name)
                && recognised_game_executable(&name).is_some()
        });
        if !offerable {
            return Err(error(
                PluginErrorCode::InvalidInput,
                "That is not a Windows game executable this Whisky runner offered.",
            ));
        }
        Ok(LaunchIntent {
            runner_id: PLUGIN_ID.into(),
            profile_id,
            game_reference,
            mode: "default".into(),
        })
    }
}

fn candidate(name: &str, suffix_len: usize) -> GameCandidate {
    let stem = &name[..name.len() - suffix_len];
    GameCandidate {
        reference: ExternalReference {
            provider_id: PLUGIN_ID.into(),
            external_id: encode_name(name),
        },
        title: readable_title(name, stem),
        sort_title: None,
        platform: Some(PLATFORM.to_string()),
        installed: true,
    }
}

fn game_suffix(entry: &DirectoryEntry) -> Option<usize> {
    if entry.directory || !listable_name(&entry.name) {
        return None;
    }
    recognised_game_executable(&entry.name)
}

fn listable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn recognised_game_executable(name: &str) -> Option<usize> {
    let start = name.len().checked_sub(GAME_SUFFIX.len())?;
    if start == 0 || !name.as_bytes()[start..].eq_ignore_ascii_case(GAME_SUFFIX.as_bytes()) {
        return None;
    }
    let stem = name[..start].trim();
    if stem.is_empty() {
        return None;
    }
    let lower = stem.to_ascii_lowercase();
    if IGNORED_STEM_EXACT.iter().any(|exact| lower == *exact)
        || IGNORED_STEM_PREFIXES
            .iter()
            .any(|prefix| lower.starts_with(prefix))
    {
        return None;
    }
    Some(GAME_SUFFIX.len())
}

fn encode_name(name: &str) -> String {
    let mut encoded = String::with_capacity(REFERENCE_PREFIX.len() + name.len() * 2);
    encoded.push_str(REFERENCE_PREFIX);
    for byte in name.as_bytes() {
        encoded.push(HEX_DIGITS[usize::from(byte >> 4)] as char);
        encoded.push(HEX_DIGITS[usize::from(byte & 0x0f)] as char);
    }
    encoded
}

fn decode_name(reference: &str) -> Option<String> {
    let digits = reference.strip_prefix(REFERENCE_PREFIX)?.as_bytes();
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(digits.len() / 2);
    for pair in digits.chunks(2) {
        let high = lower_hex_digit(pair[0])?;
        let low = lower_hex_digit(pair[1])?;
        bytes.push((high << 4) | low);
    }
    String::from_utf8(bytes).ok()
}

fn parse_cursor(cursor: &str) -> Result<usize, PluginError> {
    cursor.parse::<usize>().map_err(|_| {
        error(
            PluginErrorCode::InvalidInput,
            "This runner did not issue that page cursor.",
        )
    })
}

fn readable_title(name: &str, stem: &str) -> String {
    let mut title = String::with_capacity(stem.len());
    let mut depth = 0_usize;
    for character in stem.chars() {
        match character {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            '_' if depth == 0 => title.push(' '),
            _ if depth == 0 => title.push(character),
            _ => {}
        }
    }
    let collapsed = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['-', '_', '.', ' '])
        .to_string();
    [collapsed.as_str(), stem.trim(), name.trim()]
        .into_iter()
        .find(|candidate| !candidate.is_empty())
        .unwrap_or(name)
        .to_owned()
}

fn lower_hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn error(code: PluginErrorCode, message: &str) -> PluginError {
    PluginError {
        code,
        message: message.into(),
        retryable: false,
    }
}

export!(Whisky);
