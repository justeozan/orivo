//! The Whisky / D3DMetal runner plugin, on the real host path.
//!
//! `plugins/whisky/` is an official WebAssembly runner component
//! (`com.orivo.whisky`) loaded through the exact same sandbox and installer as
//! any third-party runner. These tests install the committed artefact through
//! `plugin_installer`, configure a `RunnerProfile` via `ThirdPartyRunnerService`,
//! prove the guest never reads any file (`bytes_read == 0`), and verify that the
//! host prepares a D3DMetal-isolated launch (`WINEPREFIX` inside Orivo's
//! managed root, `ROSETTA_ADVERTISE_AVX=1`, no `WINEDLLOVERRIDES`, blocked in
//! `--features app-store`).

use crate::catalog::{Catalog, RunnerProfileStatus};
use crate::plugin_manifest::{
    ArtifactKind, HostCompatibility, PackageEntry, PackageInspection, PackageSignatureStatus,
    PluginCapability, PluginExtension, PluginManifest, validate_plugin_package,
};
use crate::plugin_runtime::{
    EpochMode, PluginGrants, PluginLimits, PluginRequest, PluginResponse, PluginRuntime,
};
use crate::plugin_update::PackageChannel;
use crate::runner_commands::ThirdPartyRunnerService;
use crate::runner_host::{
    CatalogStore, RunnerHostError, RunnerImportLimits, RunnerImportOutcome,
    prepare_runner_launch_with_prefix_root, unix_millis,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

pub(crate) const COMPONENT: &[u8] = include_bytes!("../../plugins/whisky/package/component.wasm");
pub(crate) const MANIFEST_JSON: &str = include_str!("../../plugins/whisky/package/manifest.json");
pub(crate) const PLUGIN_ID: &str = "com.orivo.whisky";
pub(crate) const GAMES_SLOT: &str = "games";
const PROFILE_ID: &str = "runner-whisky-1";

const LIBRARY: &[(&str, &str)] = &[
    ("DeathStranding.exe", "DeathStranding"),
    ("Hades_II.exe", "Hades II"),
    ("Celeste [v1.4].exe", "Celeste"),
];

const NOT_GAMES: &[(&str, &[u8])] = &[
    ("unins000.exe", b"uninstaller"),
    ("vcredist_x64.exe", b"redist"),
    ("DXSETUP.exe", b"directx"),
    ("UEPrereqSetup_x64.exe", b"prereq"),
    ("CrashReportClient.exe", b"crash"),
    ("UnityCrashHandler64.exe", b"crash"),
    ("._DeathStranding.exe", b"appledouble"),
    (".hidden.exe", b"hidden"),
    ("steam_api64.dll", b"dll"),
    ("savegame.sav", b"private-save"),
    ("config.ini", b"secret=1"),
];

struct Harness {
    root: PathBuf,
    plugin_root: PathBuf,
    managed_root: PathBuf,
    games: PathBuf,
    wine_binary: PathBuf,
    catalog_path: PathBuf,
    service: Arc<ThirdPartyRunnerService>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Harness {
    fn new(tag: &str) -> Self {
        Self::with_library(tag, LIBRARY, RunnerImportLimits::default())
    }

    fn with_library(tag: &str, library: &[(&str, &str)], limits: RunnerImportLimits) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "orivo-whisky-plugin-{tag}-{}-{}-{}",
            std::process::id(),
            unix_millis(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let games = root.join("games");
        fs::create_dir_all(&games).unwrap();
        for (name, _) in library {
            fs::write(games.join(name), b"MZ-not-a-real-game").unwrap();
        }
        for (name, content) in NOT_GAMES {
            fs::write(games.join(name), content).unwrap();
        }
        // Directory named like an executable must never be imported.
        fs::create_dir_all(games.join("Folder.exe")).unwrap();

        let plugin_root = root.join("plugins");
        let managed_root = root.join("app-data");
        fs::create_dir_all(&managed_root).unwrap();
        let wine_binary = fake_whisky_wine(&root);
        let catalog_path = root.join("catalog.json");
        let harness = Self {
            service: Self::service(
                &plugin_root,
                &managed_root,
                &catalog_path,
                Catalog::default(),
                limits,
            ),
            root,
            plugin_root,
            managed_root,
            games,
            wine_binary,
            catalog_path,
        };
        harness.install();
        harness
    }

    fn service(
        plugin_root: &Path,
        managed_root: &Path,
        catalog_path: &Path,
        catalog: Catalog,
        limits: RunnerImportLimits,
    ) -> Arc<ThirdPartyRunnerService> {
        let store = CatalogStore::new(
            Arc::new(RwLock::new(catalog)),
            catalog_path.to_path_buf(),
            Arc::new(Mutex::new(())),
        );
        Arc::new(
            ThirdPartyRunnerService::new(
                store,
                plugin_root.to_path_buf(),
                HostCompatibility::v1(env!("CARGO_PKG_VERSION")),
            )
            .with_managed_root(managed_root.to_path_buf())
            .with_runtime(
                PluginRuntime::with_limits(PluginLimits::default(), EpochMode::Threaded).unwrap(),
            )
            .with_import_limits(limits),
        )
    }

    fn install(&self) {
        let installer = crate::plugin_installer::PluginInstallerService::new(
            self.plugin_root.clone(),
            env!("CARGO_PKG_VERSION"),
        );
        let files = crate::plugin_installer::read_package(&package_archive()).unwrap();
        crate::plugin_installer::install_verified(
            &installer,
            PLUGIN_ID,
            manifest().version.as_str(),
            PackageChannel::Development,
            &files,
            false,
        )
        .expect("the shipped Whisky package must install");
    }

    fn configure(&self) {
        let profile = self
            .service
            .create_profile_with_id(PROFILE_ID, PLUGIN_ID, "Whisky", &self.wine_binary)
            .unwrap();
        assert_eq!(
            profile.status,
            RunnerProfileStatus::Valid,
            "{:?}",
            profile.status_message
        );
        self.service
            .grant_directory(PROFILE_ID, Some(GAMES_SLOT), &self.games)
            .unwrap();
    }

    fn import(&self) -> RunnerImportOutcome {
        let cancelled = AtomicBool::new(false);
        self.service
            .import_now(PROFILE_ID, &cancelled, |_| {})
            .unwrap()
    }

    fn catalog(&self) -> Catalog {
        Catalog::load(&self.catalog_path).unwrap()
    }

    fn card(&self, title: &str) -> crate::catalog::Game {
        self.catalog()
            .games
            .iter()
            .find(|game| game.title == title)
            .cloned()
            .unwrap_or_else(|| panic!("no card titled {title:?}"))
    }
}

fn manifest() -> PluginManifest {
    serde_json::from_str(MANIFEST_JSON).expect("the shipped Whisky manifest must parse")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut digest = Sha256::new();
    digest.update(bytes);
    format!("{:x}", digest.finalize())
}

fn package_archive() -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let files: [(&str, Vec<u8>); 2] = [
        ("manifest.json", MANIFEST_JSON.as_bytes().to_vec()),
        ("component.wasm", COMPONENT.to_vec()),
    ];
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, contents) in &files {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        builder
            .append_data(&mut header, path, contents.as_slice())
            .unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn fake_whisky_wine(root: &Path) -> PathBuf {
    let bin = root.join("whisky/bin");
    fs::create_dir_all(&bin).unwrap();
    let wine = bin.join("wine64");
    fs::write(
        &wine,
        "#!/bin/sh\nif [ \"${1:-}\" = \"-u\" ]; then\n  mkdir -p \"$WINEPREFIX\"\n  : > \"$WINEPREFIX/user.reg\"\n  exit 0\nfi\necho 'wine-7.7'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt, symlink};
        fs::set_permissions(&wine, fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&wine, bin.join("wineboot")).unwrap();
    }
    wine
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
fn shipped_whisky_manifest_and_component_digest_match() {
    let manifest = manifest();
    assert_eq!(manifest.id, PLUGIN_ID);
    assert_eq!(manifest.extensions, vec![PluginExtension::Runner]);
    assert_eq!(
        manifest.capabilities,
        vec![PluginCapability::RunnerPrepare, PluginCapability::FilesRead]
    );
    assert!(manifest.network_domains.is_empty());

    let component = manifest
        .artifacts
        .iter()
        .find(|artifact| artifact.kind == ArtifactKind::Component)
        .expect("manifest must declare component.wasm");
    assert_eq!(component.sha256, sha256_hex(COMPONENT));
    assert_eq!(component.byte_size, COMPONENT.len() as u64);

    let inspection = PackageInspection {
        entries: vec![
            PackageEntry {
                path: "manifest.json".into(),
                byte_size: MANIFEST_JSON.len() as u64,
            },
            PackageEntry {
                path: "component.wasm".into(),
                byte_size: COMPONENT.len() as u64,
            },
        ],
        signature: PackageSignatureStatus::Development,
    };
    let validated = validate_plugin_package(manifest, &inspection)
        .unwrap_or_else(|errors| panic!("{:?}", errors.0));
    assert_eq!(validated.manifest.id(), PLUGIN_ID);
}

#[test]
fn whisky_plugin_imports_windows_games_and_never_reads_file_bytes() {
    let harness = Harness::new("import");
    harness.configure();
    let outcome = harness.import();
    assert_eq!(outcome.progress.imported, LIBRARY.len());
    assert!(outcome.complete);

    let mut titles: Vec<String> = harness
        .catalog()
        .games
        .into_iter()
        .map(|game| game.title)
        .collect();
    titles.sort();
    assert_eq!(titles, vec!["Celeste", "DeathStranding", "Hades II"]);

    // Run discovery straight through PluginRuntime to verify bytes_read == 0.
    let runtime = PluginRuntime::with_limits(PluginLimits::default(), EpochMode::Threaded).unwrap();
    let prepared = runtime
        .prepare_component(COMPONENT, &sha256_hex(COMPONENT))
        .unwrap();
    let validated = manifest().validate().unwrap();
    let grant = crate::plugin_manifest::CapabilityGrant {
        plugin_id: PLUGIN_ID.into(),
        capability: PluginCapability::FilesRead,
        scope: crate::plugin_manifest::CapabilityScope::DirectoryGrants(
            [GAMES_SLOT.to_string()].into_iter().collect(),
        ),
    };
    let directories: BTreeMap<String, PathBuf> = [(GAMES_SLOT.to_string(), harness.games.clone())]
        .into_iter()
        .collect();
    let grants = PluginGrants::resolve(&validated, &[grant], &directories).unwrap();

    let invocation = runtime
        .submit(
            &prepared,
            PLUGIN_ID,
            &grants,
            PluginRequest::DiscoverPage {
                profile_id: PROFILE_ID.into(),
                cursor: None,
                limit: 10,
            },
        )
        .unwrap()
        .wait_for(Duration::from_secs(10))
        .expect("discovery must finish")
        .expect("discovery must succeed");
    assert_eq!(invocation.cost.bytes_read, 0);
    assert!(matches!(
        invocation.response,
        PluginResponse::DiscoveryPage(_)
    ));
}

#[test]
fn whisky_plugin_rejects_excluded_helpers_and_non_exe_in_prepare_launch() {
    let validated = manifest().validate().unwrap();
    let grant = crate::plugin_manifest::CapabilityGrant {
        plugin_id: PLUGIN_ID.into(),
        capability: PluginCapability::RunnerPrepare,
        scope: crate::plugin_manifest::CapabilityScope::RunnerProfiles(
            [PROFILE_ID.to_string()].into_iter().collect(),
        ),
    };
    let grants = PluginGrants::resolve(&validated, &[grant], &BTreeMap::new()).unwrap();

    for rejected in [
        "unins000.exe",
        "vcredist_x64.exe",
        "savegame.sav",
        "._DeathStranding.exe",
    ] {
        // Fresh runtime per rejected input so the 3-failure circuit breaker
        // does not short-circuit the 4th case.
        let runtime =
            PluginRuntime::with_limits(PluginLimits::default(), EpochMode::Threaded).unwrap();
        let prepared = runtime
            .prepare_component(COMPONENT, &sha256_hex(COMPONENT))
            .unwrap();
        let result = runtime
            .submit(
                &prepared,
                PLUGIN_ID,
                &grants,
                PluginRequest::PrepareLaunch {
                    profile_id: PROFILE_ID.into(),
                    game_reference: reference(rejected),
                },
            )
            .unwrap()
            .wait_for(Duration::from_secs(10))
            .expect("prepare_launch must finish");
        assert!(
            result.is_err(),
            "prepare_launch must refuse {rejected:?}, got {result:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn whisky_plugin_launch_isolates_private_prefix_and_d3dmetal_environment() {
    let harness = Harness::new("launch");
    harness.configure();
    harness.import();

    let card = harness.card("DeathStranding");
    let game_ref = match &card.launch_target {
        crate::catalog::LaunchTarget::Runner {
            runner_id,
            profile_id,
            game_ref,
        } => {
            assert_eq!(runner_id, PLUGIN_ID);
            assert_eq!(profile_id, PROFILE_ID);
            game_ref.clone()
        }
        other => panic!("expected runner launch target, got {other:?}"),
    };

    let package = harness.service.package(PLUGIN_ID).unwrap();
    let catalog = harness.catalog();
    let prefix_root = harness.managed_root.join("wine-prefixes");

    // Without a host-managed prefix root, Whisky must refuse rather than fall
    // back to ~/.wine or Whisky's own container.
    assert_eq!(
        prepare_runner_launch_with_prefix_root(
            &package,
            &catalog,
            PROFILE_ID,
            &game_ref,
            None,
            &AtomicBool::new(false),
        )
        .unwrap_err(),
        RunnerHostError::ApplicationUnavailable
    );

    let result = prepare_runner_launch_with_prefix_root(
        &package,
        &catalog,
        PROFILE_ID,
        &game_ref,
        Some(&prefix_root),
        &AtomicBool::new(false),
    );

    #[cfg(feature = "app-store")]
    {
        assert_eq!(result.unwrap_err(), RunnerHostError::ApplicationUnavailable);
    }

    #[cfg(not(feature = "app-store"))]
    {
        let prepared = result.expect("Whisky plugin launch must prepare cleanly");
        assert_eq!(prepared.title(), "DeathStranding");
        let command = prepared.command();
        assert_eq!(
            command.get_program(),
            fs::canonicalize(&harness.wine_binary).unwrap().as_os_str()
        );
        assert_eq!(
            command.get_current_dir(),
            Some(fs::canonicalize(&harness.games).unwrap().as_path())
        );
        let args: Vec<&OsStr> = command.get_args().collect();
        assert_eq!(
            args,
            vec![
                fs::canonicalize(harness.games.join("DeathStranding.exe"))
                    .unwrap()
                    .as_os_str()
            ]
        );
        let envs: BTreeMap<_, _> = command
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned)))
            .collect();
        let expected_prefix = fs::canonicalize(prefix_root.join(PROFILE_ID)).unwrap();
        assert_eq!(
            envs.get(OsStr::new("WINEPREFIX")),
            Some(&Some(expected_prefix.into_os_string()))
        );
        assert_eq!(
            envs.get(OsStr::new("ROSETTA_ADVERTISE_AVX")),
            Some(&Some(OsStr::new("1").to_owned()))
        );
        assert_eq!(envs.get(OsStr::new("WINEDLLOVERRIDES")), Some(&None));
    }
}

#[test]
fn whisky_plugin_cards_survive_plugin_uninstall_and_profile_deletion_cleans_up() {
    let harness = Harness::new("uninstall");
    harness.configure();
    harness.import();

    // Uninstalling the plugin revokes its grants and removes its package,
    // keeping the imported cards and profile intact in the catalog.
    let mut catalog = harness.catalog();
    catalog.revoke_plugin_grants(PLUGIN_ID, unix_millis()).unwrap();
    catalog.save_atomically(&harness.catalog_path).unwrap();
    fs::remove_dir_all(harness.plugin_root.join(PLUGIN_ID)).unwrap();

    let after_uninstall = harness.catalog();
    assert_eq!(after_uninstall.games.len(), LIBRARY.len());
    assert!(after_uninstall.validate().is_ok());

    // Explicitly deleting the profile removes the profile and its games cleanly.
    harness.service.delete_profile(PROFILE_ID).unwrap();
    let after_delete = harness.catalog();
    assert!(after_delete.games.is_empty());
    assert!(after_delete.validate().is_ok());
}

#[cfg(unix)]
#[test]
fn whisky_app_bundle_resolves_allowlisted_bundle_id_and_rejects_others() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = std::env::temp_dir().join(format!(
        "orivo-whisky-bundle-resolve-{}-{}",
        std::process::id(),
        unix_millis(),
    ));
    let home = root.join("home");
    let wine_root = home.join("Library/Application Support/com.franke.Whisky/Libraries/Wine");
    let bin_dir = wine_root.join("bin");
    let unix_dir = wine_root.join("lib/wine/x86_64-unix");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&unix_dir).unwrap();

    let real_wine = unix_dir.join("wine");
    fs::write(&real_wine, "#!/bin/sh\necho 'wine-11.19'\n").unwrap();
    fs::set_permissions(&real_wine, fs::Permissions::from_mode(0o755)).unwrap();
    symlink("../lib/wine/x86_64-unix/wine", bin_dir.join("wine64")).unwrap();

    let whisky_app = root.join("Whisky.app");
    fs::create_dir_all(whisky_app.join("Contents")).unwrap();
    fs::write(
        whisky_app.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.franke.Whisky</string></dict></plist>"#,
    )
    .unwrap();

    let resolved = crate::runner_host::resolve_whisky_bundle_wine_in(&whisky_app, &home)
        .expect("allowlisted Whisky.app must resolve to Wine binary");
    assert_eq!(resolved, fs::canonicalize(&real_wine).unwrap());

    let foreign_app = root.join("Other.app");
    fs::create_dir_all(foreign_app.join("Contents")).unwrap();
    fs::write(
        foreign_app.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.Other</string></dict></plist>"#,
    )
    .unwrap();

    assert_eq!(
        crate::runner_host::resolve_whisky_bundle_wine_in(&foreign_app, &home),
        Err(RunnerHostError::ApplicationUnavailable)
    );
    fs::remove_dir_all(&root).unwrap();
}
