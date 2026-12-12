//! DLSS 5 Neural Rendering on Apple Silicon, powered by dlss5-metal.
//!
//! [dlss5-metal](https://github.com/Laurent00TT/dlss5-metal) (Apache-2.0) ports
//! NVIDIA's DLSS 5 small neural rendering network (`NeuralRendering-Small`,
//! extracted locally from NVIDIA's RTX Remix 1.6.1 `nvngx_dlssnr.dll`) to
//! Metal / MLX and applies it to any macOS game window — including Windows
//! games running through Whisky / CrossOver / D3DMetal — via a click-through
//! ScreenCaptureKit overlay (`NROverlay.app`).
//!
//! Orivo ships no NVIDIA binaries or model weights. The player's local
//! checkout downloads `nvngx_dlssnr.dll`, extracts the weights, and compiles
//! `NROverlay.app` on the machine. This module holds the pure, testable parts:
//! prerequisite checks, argument construction, hardware defaults, and target
//! process resolution. Process and Tauri plumbing live in `dlss5_commands.rs`.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

/// Upstream repository cloned when the player sets up DLSS 5 from Orivo.
pub const REPOSITORY_URL: &str = "https://github.com/Laurent00TT/dlss5-metal.git";
/// Setup script relative to a `dlss5-metal` checkout.
pub const SETUP_SCRIPT: &str = "scripts/setup.sh";
/// Build script relative to a `dlss5-metal` checkout.
pub const BUILD_SCRIPT: &str = "scripts/build_overlay.sh";
/// Extracted small neural rendering model directory relative to a checkout.
pub const MODEL_RELATIVE_PATH: &str = "models/NeuralRendering-Small.dlssmodel";
/// Built overlay bundle relative to a checkout.
pub const OVERLAY_APP_RELATIVE_PATH: &str = "build/NROverlay.app";
/// Built overlay executable relative to a checkout.
pub const OVERLAY_BIN_RELATIVE_PATH: &str = "build/NROverlay.app/Contents/MacOS/NROverlay";
/// Homebrew's prefix on Apple silicon. Finder-launched apps do not inherit a
/// shell PATH, so tools are probed here explicitly.
const HOMEBREW_BIN: &str = "/opt/homebrew/bin";
/// Minimum macOS major version required for Metal 4.1 FP8 (E4M3) pack/unpack.
const MIN_MACOS_MAJOR: u32 = 27;
/// Minimum Xcode version expected by `dlss5-metal`'s setup script.
const MIN_XCODE: (u32, u32) = (27, 2);

// ---------------------------------------------------------------------------
// Configuration & CLI arguments
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Dlss5Style {
    #[default]
    Standard,
    Natural,
    Cinematic,
}

impl Dlss5Style {
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Natural => "natural",
            Self::Cinematic => "cinematic",
        }
    }
}

/// Allowed effect strengths understood by `NROverlay --strength`.
pub const ALLOWED_STRENGTHS: &[&str] = &["0.5", "0.75", "1", "1.5"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dlss5Config {
    /// Neural network internal height in pixels (`0` = native, or `360..=4320`).
    #[serde(default = "default_internal_height")]
    pub internal_height: u32,
    #[serde(default)]
    pub style: Dlss5Style,
    /// One of `"0.5"`, `"0.75"`, `"1"`, `"1.5"`.
    #[serde(default = "default_strength")]
    pub strength: String,
    /// When true, uses `NROverlay --approximate` (sparse local affine transfer)
    /// for higher frame rates on Macs without M5 Neural Accelerators.
    #[serde(default)]
    pub approximate: bool,
    /// Refresh rate (Hz) of the sparse neural pass when `approximate` is true.
    #[serde(default = "default_nr_rate")]
    pub nr_rate: u32,
    /// Keep faces and nearby skin close to the original game colours.
    #[serde(default = "default_true")]
    pub face_protection: bool,
    /// Protect static HUD regions from neural rewriting (`--hud`).
    #[serde(default)]
    pub hud_protection: bool,
}

fn default_internal_height() -> u32 {
    720
}

fn default_strength() -> String {
    "1".into()
}

fn default_nr_rate() -> u32 {
    6
}

fn default_true() -> bool {
    true
}

impl Default for Dlss5Config {
    fn default() -> Self {
        Self::default_for_hardware(false)
    }
}

impl Dlss5Config {
    /// Pick a sensible default resolution for the current Mac: 1440p on M5+
    /// GPUs with Neural Accelerators, 720p on M1–M4 where the network runs on
    /// simdgroup-matrix kernels.
    pub fn default_for_hardware(has_neural_accelerators: bool) -> Self {
        Self {
            internal_height: if has_neural_accelerators { 1440 } else { 720 },
            style: Dlss5Style::Standard,
            strength: "1".into(),
            approximate: false,
            nr_rate: 6,
            face_protection: true,
            hud_protection: false,
        }
    }

    /// Clamp every field to the exact bounds `NROverlay` accepts so a stale
    /// settings file or UI value never makes launch fail.
    pub fn normalised(&self) -> Self {
        let internal_height = if self.internal_height == 0 {
            0
        } else {
            self.internal_height.clamp(360, 4320)
        };
        let strength = if ALLOWED_STRENGTHS.contains(&self.strength.as_str()) {
            self.strength.clone()
        } else {
            "1".into()
        };
        let nr_rate = self.nr_rate.clamp(1, 30);
        Self {
            internal_height,
            style: self.style,
            strength,
            approximate: self.approximate,
            nr_rate,
            face_protection: self.face_protection,
            hud_protection: self.hud_protection,
        }
    }
}

/// How `NROverlay` locates a game's window via ScreenCaptureKit.
///
/// Native macOS `.app` bundles match by `CFBundleIdentifier` or app name via
/// `--app` alone. Windows games running under Whisky / Wine appear to
/// ScreenCaptureKit with owning application `wine` (or `wine64-preloader`) and
/// the game's name in the window title, so we pass both `--app wine` and
/// `--title <title>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayTarget {
    pub app: String,
    pub title: Option<String>,
}

impl OverlayTarget {
    pub fn display_label(&self) -> String {
        match self.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(title) => format!("{} ({})", self.app, title),
            None => self.app.clone(),
        }
    }
}

/// Build the argv passed after `NROverlay` (or `open -n NROverlay.app --args`).
pub fn build_overlay_args(
    target: &OverlayTarget,
    model_path: &Path,
    log_path: &Path,
    config: &Dlss5Config,
) -> Vec<String> {
    let cfg = config.normalised();
    let mut args = vec!["--app".into(), target.app.trim().to_owned()];
    if let Some(title) = target
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        args.push("--title".into());
        args.push(title.to_owned());
    }
    args.extend([
        "--model".into(),
        model_path.to_string_lossy().into_owned(),
        "--log".into(),
        log_path.to_string_lossy().into_owned(),
        "--internal-height".into(),
        cfg.internal_height.to_string(),
        "--style".into(),
        cfg.style.as_arg().into(),
        "--strength".into(),
        cfg.strength,
    ]);
    if !cfg.face_protection {
        args.push("--no-faces".into());
    }
    if cfg.hud_protection {
        args.push("--hud".into());
    }
    if cfg.approximate {
        args.push("--approximate".into());
        args.push("--nr-rate".into());
        args.push(cfg.nr_rate.to_string());
        // NROverlay ignores `--internal-height` in approximate mode unless
        // `--scale` is explicitly given (otherwise it runs at native 1.0).
        if cfg.internal_height > 0 {
            let scale = ((cfg.internal_height as f32) / 1920.0).clamp(0.25, 1.0);
            args.push("--scale".into());
            args.push(format!("{scale:.2}"));
        }
    }
    args
}

// ---------------------------------------------------------------------------
// Target process inference
// ---------------------------------------------------------------------------

/// Derive the ScreenCaptureKit window target `NROverlay` matches against.
///
/// For Wine / Whisky Windows builds on macOS, ScreenCaptureKit reports the
/// owning application as `wine` (or `wine64-preloader`) rather than the `.exe`
/// filename, with the game name in the window title, so we return
/// `OverlayTarget { app: "wine", title: Some(title) }`. For native macOS
/// `.app` bundles we match by `CFBundleIdentifier` (or bundle stem).
pub fn infer_overlay_target(
    executable_path: Option<&Path>,
    wine_executable_path: Option<&Path>,
    epic_app_name: Option<&str>,
    wine_prefix_root: Option<&Path>,
    title: &str,
) -> Option<OverlayTarget> {
    let trimmed_title = title.trim();
    let title_opt = (!trimmed_title.is_empty()).then(|| trimmed_title.to_owned());

    if wine_executable_path.is_some() {
        return Some(OverlayTarget {
            app: "wine".into(),
            title: title_opt,
        });
    }

    if let Some(path) = executable_path {
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Some(OverlayTarget {
                app: "wine".into(),
                title: title_opt,
            });
        }
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        {
            if let Some(bundle_id) = bundle_identifier(path) {
                return Some(OverlayTarget {
                    app: bundle_id,
                    title: None,
                });
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && !stem.trim().is_empty()
            {
                return Some(OverlayTarget {
                    app: stem.trim().to_owned(),
                    title: None,
                });
            }
        }
        if let Some(name) = filename_string(path) {
            return Some(OverlayTarget {
                app: name,
                title: None,
            });
        }
    }

    if let (Some(app_name), Some(prefix_root)) = (epic_app_name, wine_prefix_root)
        && find_epic_whisky_executable(prefix_root, app_name, title).is_some()
    {
        return Some(OverlayTarget {
            app: "wine".into(),
            title: title_opt,
        });
    }

    if epic_app_name.is_some() {
        return Some(OverlayTarget {
            app: "wine".into(),
            title: title_opt,
        });
    }

    title_opt.map(|app| OverlayTarget { app, title: None })
}

fn filename_string(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
}

fn bundle_identifier(bundle: &Path) -> Option<String> {
    let info = plist::Value::from_file(bundle.join("Contents/Info.plist")).ok()?;
    info.as_dictionary()?
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// Look inside Orivo's `orivo-epic-whisky/drive_c/Games/<app_name>` directory
/// for the game's primary `.exe` (skipping uninstallers, redistributables and
/// crash handlers).
pub fn find_epic_whisky_executable(
    wine_prefix_root: &Path,
    epic_app_name: &str,
    title: &str,
) -> Option<String> {
    let dir = wine_prefix_root
        .join("orivo-epic-whisky")
        .join("drive_c")
        .join("Games")
        .join(epic_app_name);
    find_primary_exe_in_dir(&dir, title)
}

/// Pick the best top-level `.exe` in a Windows game directory.
pub fn find_primary_exe_in_dir(dir: &Path, title: &str) -> Option<String> {
    let entries = fs::read_dir(dir).ok()?;
    let title_compact: String = title
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();

    let mut candidates: Vec<(i32, u64, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("exe") {
            continue;
        }
        let Some(name) = filename_string(&path) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.contains("unins")
            || lower.contains("crash")
            || lower.contains("redist")
            || lower.contains("vcredist")
            || lower.contains("dxsetup")
            || lower.contains("cleanup")
            || lower.contains("updater")
        {
            continue;
        }
        let stem_compact: String = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let mut score = 0;
        if !title_compact.is_empty() && stem_compact == title_compact {
            score += 100;
        } else if !title_compact.is_empty()
            && (stem_compact.contains(&title_compact) || title_compact.contains(&stem_compact))
        {
            score += 50;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        candidates.push((score, size, name));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, _, name)| name)
}

// ---------------------------------------------------------------------------
// Hardware detection & prerequisite checks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    Ok,
    Missing,
    Outdated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub state: CheckState,
    pub found: Option<String>,
}

/// Abstract system queries so `doctor` is unit-tested without running real
/// tools or requiring a checkout on disk.
pub trait Probe {
    fn is_apple_silicon(&self) -> bool;
    fn chip_name(&self) -> Option<String>;
    fn xcode_version(&self) -> Option<(u32, u32)>;
    fn has_metal_toolchain(&self) -> bool;
    fn has_tool(&self, name: &str) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn is_file(&self, path: &Path) -> bool;
}

pub struct SystemProbe;

impl Probe for SystemProbe {
    fn is_apple_silicon(&self) -> bool {
        cfg!(all(target_os = "macos", target_arch = "aarch64"))
    }

    fn chip_name(&self) -> Option<String> {
        let output = Command::new("/usr/sbin/sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn xcode_version(&self) -> Option<(u32, u32)> {
        let output = Command::new("/usr/bin/xcodebuild")
            .arg("-version")
            .stdin(Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        parse_xcode_version(&String::from_utf8_lossy(&output.stdout))
    }

    fn has_metal_toolchain(&self) -> bool {
        Command::new("/usr/bin/xcrun")
            .args(["--find", "metal"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn has_tool(&self, name: &str) -> bool {
        if Path::new(HOMEBREW_BIN).join(name).is_file() {
            return true;
        }
        if Path::new("/usr/local/bin").join(name).is_file() {
            return true;
        }
        if Path::new("/usr/bin").join(name).is_file() {
            return true;
        }
        Command::new("/usr/bin/which")
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }
}

/// Whether the Apple Silicon chip includes GPU Neural Accelerators (M5+).
pub fn chip_has_neural_accelerators(chip_name: Option<&str>) -> bool {
    let Some(name) = chip_name else {
        return false;
    };
    // Look for "M<digit>" tokens such as "Apple M5 Max" or "Apple M6 Pro".
    for token in name.split_whitespace() {
        if let Some(rest) = token.strip_prefix('M')
            && let Some(num) = rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().ok()
        {
            return num >= 5;
        }
    }
    false
}

pub fn parse_xcode_version(output: &str) -> Option<(u32, u32)> {
    let line = output.lines().find(|l| l.starts_with("Xcode "))?;
    let ver = line.strip_prefix("Xcode ")?.trim();
    let mut parts = ver.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor))
}

pub fn parse_macos_major(version: &str) -> Option<u32> {
    version.trim().split('.').next()?.parse().ok()
}

pub fn is_checkout(probe: &dyn Probe, folder: &Path) -> bool {
    probe.is_file(&folder.join(SETUP_SCRIPT)) && probe.is_file(&folder.join(BUILD_SCRIPT))
}

pub fn has_model(probe: &dyn Probe, checkout: &Path) -> bool {
    probe.is_dir(&checkout.join(MODEL_RELATIVE_PATH))
        || probe.is_file(&checkout.join(MODEL_RELATIVE_PATH))
}

pub fn has_overlay(probe: &dyn Probe, checkout: &Path) -> bool {
    probe.is_file(&checkout.join(OVERLAY_BIN_RELATIVE_PATH))
}

/// Run the full prerequisite & installation checklist.
pub fn doctor(probe: &dyn Probe, macos_version: Option<&str>, checkout: Option<&Path>) -> Vec<Check> {
    let mut checks = Vec::with_capacity(7);

    let chip = probe.chip_name();
    checks.push(Check {
        id: "apple-silicon",
        state: if probe.is_apple_silicon() {
            CheckState::Ok
        } else {
            CheckState::Missing
        },
        found: chip,
    });

    let os_check = match macos_version.and_then(parse_macos_major) {
        Some(major) if major >= MIN_MACOS_MAJOR => Check {
            id: "macos",
            state: CheckState::Ok,
            found: macos_version.map(str::to_owned),
        },
        Some(_) => Check {
            id: "macos",
            state: CheckState::Outdated,
            found: macos_version.map(str::to_owned),
        },
        None => Check {
            id: "macos",
            state: CheckState::Missing,
            found: None,
        },
    };
    checks.push(os_check);

    let xcode_check = match (probe.xcode_version(), probe.has_metal_toolchain()) {
        (Some(ver), true) if ver >= MIN_XCODE => Check {
            id: "xcode",
            state: CheckState::Ok,
            found: Some(format!("{}.{}", ver.0, ver.1)),
        },
        (Some(ver), false) => Check {
            id: "xcode",
            state: CheckState::Outdated,
            found: Some(format!("{}.{} (no Metal toolchain)", ver.0, ver.1)),
        },
        (Some(ver), true) => Check {
            id: "xcode",
            state: CheckState::Outdated,
            found: Some(format!("{}.{}", ver.0, ver.1)),
        },
        (None, _) => Check {
            id: "xcode",
            state: CheckState::Missing,
            found: None,
        },
    };
    checks.push(xcode_check);

    let missing_tools: Vec<&str> = ["cmake", "ninja", "uv"]
        .into_iter()
        .filter(|tool| !probe.has_tool(tool))
        .collect();
    checks.push(Check {
        id: "build-tools",
        state: if missing_tools.is_empty() {
            CheckState::Ok
        } else {
            CheckState::Missing
        },
        found: if missing_tools.is_empty() {
            Some("cmake, ninja, uv".into())
        } else {
            Some(missing_tools.join(", "))
        },
    });

    let checkout_ok = checkout.is_some_and(|dir| is_checkout(probe, dir));
    checks.push(Check {
        id: "checkout",
        state: if checkout_ok {
            CheckState::Ok
        } else {
            CheckState::Missing
        },
        found: checkout
            .filter(|_| checkout_ok)
            .and_then(|dir| dir.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
    });

    let model_ok = checkout.is_some_and(|dir| has_model(probe, dir));
    checks.push(Check {
        id: "model",
        state: if model_ok {
            CheckState::Ok
        } else {
            CheckState::Missing
        },
        found: model_ok.then(|| "NeuralRendering-Small".into()),
    });

    let overlay_ok = checkout.is_some_and(|dir| has_overlay(probe, dir));
    checks.push(Check {
        id: "overlay",
        state: if overlay_ok {
            CheckState::Ok
        } else {
            CheckState::Missing
        },
        found: overlay_ok.then(|| "NROverlay.app".into()),
    });

    checks
}

/// Ready to run on a game as soon as Apple Silicon, the model, and NROverlay
/// are present. (Build tools are only needed to rebuild.)
pub fn is_ready(checks: &[Check]) -> bool {
    let ok = |id: &str| {
        checks
            .iter()
            .find(|c| c.id == id)
            .is_some_and(|c| c.state == CheckState::Ok)
    };
    ok("apple-silicon") && ok("model") && ok("overlay")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::PathBuf;

    struct FakeProbe {
        apple_silicon: bool,
        chip: Option<String>,
        xcode: Option<(u32, u32)>,
        metal: bool,
        tools: HashSet<String>,
        dirs: HashSet<PathBuf>,
        files: HashSet<PathBuf>,
    }

    impl FakeProbe {
        fn ready(checkout: &Path) -> Self {
            let mut dirs = HashSet::new();
            let mut files = HashSet::new();
            files.insert(checkout.join(SETUP_SCRIPT));
            files.insert(checkout.join(BUILD_SCRIPT));
            dirs.insert(checkout.join(MODEL_RELATIVE_PATH));
            files.insert(checkout.join(OVERLAY_BIN_RELATIVE_PATH));
            Self {
                apple_silicon: true,
                chip: Some("Apple M4 Pro".into()),
                xcode: Some((27, 2)),
                metal: true,
                tools: ["cmake", "ninja", "uv"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                dirs,
                files,
            }
        }
    }

    impl Probe for FakeProbe {
        fn is_apple_silicon(&self) -> bool {
            self.apple_silicon
        }
        fn chip_name(&self) -> Option<String> {
            self.chip.clone()
        }
        fn xcode_version(&self) -> Option<(u32, u32)> {
            self.xcode
        }
        fn has_metal_toolchain(&self) -> bool {
            self.metal
        }
        fn has_tool(&self, name: &str) -> bool {
            self.tools.contains(name)
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.contains(path)
        }
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(path)
        }
    }

    #[test]
    fn hardware_defaults_pick_720p_on_m4_and_1440p_on_m5() {
        assert!(!chip_has_neural_accelerators(Some("Apple M4 Pro")));
        assert!(!chip_has_neural_accelerators(Some("Apple M3 Max")));
        assert!(chip_has_neural_accelerators(Some("Apple M5 Ultra")));
        assert!(chip_has_neural_accelerators(Some("Apple M6")));

        assert_eq!(Dlss5Config::default_for_hardware(false).internal_height, 720);
        assert_eq!(Dlss5Config::default_for_hardware(true).internal_height, 1440);
    }

    #[test]
    fn build_overlay_args_serialises_all_flags_and_clamps_values() {
        let cfg = Dlss5Config {
            internal_height: 100, // clamped to 360
            style: Dlss5Style::Cinematic,
            strength: "9.9".into(), // reset to "1"
            approximate: true,
            nr_rate: 99, // clamped to 30
            face_protection: false,
            hud_protection: true,
        };
        let target = OverlayTarget {
            app: "wine".into(),
            title: Some("Death Stranding".into()),
        };
        let args = build_overlay_args(
            &target,
            Path::new("/tmp/NeuralRendering-Small.dlssmodel"),
            Path::new("/tmp/live.log"),
            &cfg,
        );
        assert_eq!(
            args,
            vec![
                "--app",
                "wine",
                "--title",
                "Death Stranding",
                "--model",
                "/tmp/NeuralRendering-Small.dlssmodel",
                "--log",
                "/tmp/live.log",
                "--internal-height",
                "360",
                "--style",
                "cinematic",
                "--strength",
                "1",
                "--no-faces",
                "--hud",
                "--approximate",
                "--nr-rate",
                "30",
                "--scale",
                "0.25",
            ]
        );
    }

    #[test]
    fn infer_overlay_target_matches_whisky_wine_windows_by_app_and_title() {
        let target = infer_overlay_target(
            None,
            Some(Path::new("/prefix/drive_c/Games/Boga/DeathStranding.exe")),
            Some("Boga"),
            None,
            "Death Stranding",
        );
        assert_eq!(
            target,
            Some(OverlayTarget {
                app: "wine".into(),
                title: Some("Death Stranding".into()),
            })
        );

        let epic_target = infer_overlay_target(None, None, Some("Boga"), None, "Death Stranding");
        assert_eq!(
            epic_target,
            Some(OverlayTarget {
                app: "wine".into(),
                title: Some("Death Stranding".into()),
            })
        );
    }

    #[test]
    fn doctor_reports_ready_when_checkout_model_and_overlay_exist() {
        let checkout = Path::new("/tmp/dlss5-metal");
        let probe = FakeProbe::ready(checkout);
        let checks = doctor(&probe, Some("27.2.1"), Some(checkout));
        assert!(checks.iter().all(|c| c.state == CheckState::Ok));
        assert!(is_ready(&checks));
    }

    #[test]
    fn doctor_flags_missing_model_and_overlay_as_not_ready() {
        let checkout = Path::new("/tmp/dlss5-metal");
        let mut probe = FakeProbe::ready(checkout);
        probe.dirs.clear();
        probe.files.remove(&checkout.join(OVERLAY_BIN_RELATIVE_PATH));
        let checks = doctor(&probe, Some("27.2.1"), Some(checkout));
        assert!(!is_ready(&checks));
        assert_eq!(
            checks.iter().find(|c| c.id == "model").unwrap().state,
            CheckState::Missing
        );
        assert_eq!(
            checks.iter().find(|c| c.id == "overlay").unwrap().state,
            CheckState::Missing
        );
    }

    #[test]
    fn find_primary_exe_prefers_game_title_over_crash_handlers() {
        let root = std::env::temp_dir().join(format!(
            "orivo-dlss5-exe-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("CrashReportClient.exe"), vec![0u8; 4096]).unwrap();
        fs::write(root.join("unins000.exe"), vec![0u8; 8192]).unwrap();
        fs::write(root.join("DeathStranding.exe"), vec![0u8; 2048]).unwrap();
        let found = find_primary_exe_in_dir(&root, "Death Stranding");
        assert_eq!(found.as_deref(), Some("DeathStranding.exe"));
        let _ = fs::remove_dir_all(&root);
    }
}
