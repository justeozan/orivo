//! The shipped Whisky runner plugin, exercised through the published
//! `orivo-plugin-sdk` validator and simulator.

use orivo_plugin_sdk::manifest_check::{validate_manifest_file, validate_package_dir};
use orivo_plugin_sdk::simulate::{self, SimulatedGrant, SimulatedRequest};
use std::{fs, path::Path, path::PathBuf, time::Duration};

const COMPONENT: &[u8] = include_bytes!("../../../plugins/whisky/package/component.wasm");
const MANIFEST_JSON: &str = include_str!("../../../plugins/whisky/package/manifest.json");
const PLUGIN_ID: &str = "com.orivo.whisky";
const GAMES_GRANT: &str = "games";
const PROFILE_ID: &str = "runner-whisky-1";

const SHIPPED_MANIFEST: &str = "../../plugins/whisky/package/manifest.json";

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "orivo-whisky-sdk-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn package_copy(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    fs::write(dir.join("manifest.json"), MANIFEST_JSON).unwrap();
    fs::write(dir.join("component.wasm"), COMPONENT).unwrap();
    fs::write(dir.join("signature.ed25519"), b"development").unwrap();
    dir
}

fn library(tag: &str) -> PathBuf {
    let dir = scratch(tag);
    for name in [
        "DeathStranding.exe",
        "Hades_II.exe",
        "unins000.exe",
        "vcredist_x64.exe",
        "savegame.sav",
    ] {
        fs::write(dir.join(name), b"not a Windows binary").unwrap();
    }
    dir
}

fn reference(name: &str) -> String {
    let digits: String = name
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("x:{digits}")
}

#[test]
fn the_committed_whisky_manifest_passes_the_validator_in_place() {
    let report = validate_manifest_file(Path::new(SHIPPED_MANIFEST))
        .unwrap_or_else(|errors| panic!("{errors:?}"));
    assert_eq!(report.manifest.id(), PLUGIN_ID);
}

#[test]
fn the_shipped_whisky_package_validates_as_a_development_channel_package() {
    let dir = package_copy("validate");
    let report = validate_package_dir(&dir).unwrap_or_else(|errors| panic!("{errors:?}"));
    assert_eq!(report.manifest.id(), PLUGIN_ID);
    assert!(
        report.hash_mismatches.is_empty(),
        "run plugins/whisky/build.sh and update the manifest: {:?}",
        report.hash_mismatches
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_contract_check_accepts_the_whisky_plugin() {
    let dir = package_copy("check");
    let report = simulate::check_contract(&dir).unwrap_or_else(|errors| panic!("{errors:?}"));
    assert!(
        report
            .contract
            .required_capabilities
            .contains(&orivo_lib::plugin_manifest::PluginCapability::FilesRead)
    );
    let health = report
        .health
        .unwrap_or_else(|error| panic!("verify_runner refused the Whisky package: {error}"))
        .expect("ContractAndHealth must run the health check");
    assert!(health.ready);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_simulator_discovers_windows_games_and_skips_helpers() {
    let dir = package_copy("discover");
    let games = library("discover-games");
    let report = simulate::simulate(
        &dir,
        &[SimulatedGrant {
            name: GAMES_GRANT.into(),
            path: games.clone(),
        }],
        SimulatedRequest::DiscoverPage {
            profile_id: PROFILE_ID.into(),
            cursor: None,
            limit: 10,
        },
        Duration::from_secs(10),
    )
    .unwrap_or_else(|errors| panic!("{errors:?}"));

    match report.outcome {
        Ok(orivo_lib::plugin_runtime::PluginResponse::DiscoveryPage(page)) => {
            let mut titles = page
                .games
                .iter()
                .map(|game| game.title.as_str())
                .collect::<Vec<_>>();
            titles.sort();
            assert_eq!(titles, vec!["DeathStranding", "Hades II"]);
            assert!(page.complete);
        }
        other => panic!("expected a discovery page, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&games);
}

#[test]
fn the_simulator_prepares_a_whisky_launch_intent() {
    let dir = package_copy("prepare");
    let report = simulate::simulate(
        &dir,
        &[],
        SimulatedRequest::PrepareLaunch {
            profile_id: PROFILE_ID.into(),
            game_reference: reference("DeathStranding.exe"),
        },
        Duration::from_secs(10),
    )
    .unwrap_or_else(|errors| panic!("{errors:?}"));

    match report.outcome {
        Ok(orivo_lib::plugin_runtime::PluginResponse::LaunchIntent(intent)) => {
            assert_eq!(intent.runner_id(), PLUGIN_ID);
            assert_eq!(intent.profile_id(), PROFILE_ID);
            assert_eq!(intent.game_reference(), reference("DeathStranding.exe"));
        }
        other => panic!("expected a launch intent, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&dir);
}
