//! What this build of Orivo can do on the device it runs on.
//!
//! The WebView cannot tell an iPad from a Mac by its user agent — iPadOS asks
//! for desktop sites by default — and it should not have to: these are facts
//! about the binary, so the binary states them.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlatformFeatures {
    /// Plugins fetched from the registry or picked from a file. Off on iOS:
    /// App Store Review Guideline 2.5.2 refuses an app that downloads code,
    /// and Cranelift could not compile a component there anyway, since iOS
    /// gives an App Store app no memory it may both write and execute.
    pub downloadable_plugins: bool,
    /// Runners that start a game on or from this device: Wine, Winlator, the
    /// console emulators, game streaming. iOS spawns no process, and none of
    /// the apps they hand a game to has a URL Orivo could open there.
    pub local_runners: bool,
    /// "Install" asks the host where the game can be got on this device, rather
    /// than asking a store's client to download it (see `store_choices`). iOS
    /// and Android, where no Steam client is there to take `steam://install`.
    pub store_choices: bool,
    /// "Install" also looks for a GOG or Epic Games game's own iPhone and iPad
    /// version on the App Store (Fortnite). iOS only: Android installs nothing
    /// from the App Store, so there such a game has nowhere to go.
    pub app_store_versions: bool,
    /// Orivo can get out of a started game's way: hide on macOS, minimise on
    /// Windows and Linux (`step_aside_for_game`). A phone switches to the
    /// game's app by itself, so there it is not a choice to offer.
    pub steps_aside: bool,
    /// Orivo checks for, downloads and installs its own new versions. Desktop
    /// only: Tauri's updater has no installer on iOS or Android, where a new
    /// version comes from the store, and an App Store app may not offer to
    /// update itself any other way.
    pub self_updates: bool,
    /// Orivo can show its own data folder in the system's file manager. A
    /// phone has no file manager an app can hand a folder to.
    pub shows_data_folder: bool,
    /// Orivo can download Windows builds of owned Epic games itself without
    /// the Epic Games Launcher: Android (for Winlator) and direct macOS (for
    /// Whisky / D3DMetal). Off on iOS and the Mac App Store edition.
    pub epic_self_download: bool,
    /// Orivo can install and launch Windows-only Steam games silently on
    /// direct macOS builds via Whisky / D3DMetal. Off on Mac App Store, iOS,
    /// Android, Windows, and Linux.
    pub steam_windows_macos: bool,
    /// The streaming app can be picked by hand in a file dialog. Desktop only:
    /// a phone has no such dialog (`pick_stream_client` refuses there).
    pub stream_client_picker: bool,
}

pub const CURRENT: PlatformFeatures = for_target(
    cfg!(target_os = "ios"),
    cfg!(mobile),
    cfg!(target_os = "macos"),
    cfg!(feature = "app-store"),
);

/// The features of an iOS build, an Android build, or a desktop one, and of
/// the Mac App Store edition (`app_store`). A function of the target so that
/// each answer can be tested on the machine that builds it.
///
/// The Mac App Store edition runs in the App Sandbox and goes through the same
/// review as iOS: no downloaded code (2.5.2), no update other than the App
/// Store's (2.4.5), and a sandboxed process cannot run Wine or a store's own
/// downloader. It still hands games to Steam and steps aside for them.
pub const fn for_target(
    ios: bool,
    mobile: bool,
    macos: bool,
    app_store: bool,
) -> PlatformFeatures {
    let store_reviewed = ios || app_store;
    PlatformFeatures {
        downloadable_plugins: !store_reviewed,
        local_runners: !store_reviewed,
        store_choices: mobile,
        app_store_versions: ios,
        steps_aside: !mobile,
        self_updates: !mobile && !app_store,
        shows_data_folder: !mobile,
        epic_self_download: (!ios && mobile) || (macos && !app_store),
        steam_windows_macos: macos && !app_store,
        stream_client_picker: !mobile,
    }
}

#[tauri::command]
pub fn get_platform_features() -> PlatformFeatures {
    CURRENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ios_build_downloads_no_code_and_runs_nothing_itself() {
        assert_eq!(
            for_target(true, true, false, false),
            PlatformFeatures {
                downloadable_plugins: false,
                local_runners: false,
                store_choices: true,
                app_store_versions: true,
                steps_aside: false,
                self_updates: false,
                shows_data_folder: false,
                epic_self_download: false,
                steam_windows_macos: false,
                stream_client_picker: false,
            }
        );
    }

    #[test]
    fn an_android_build_keeps_plugins_and_runners_and_lets_the_system_switch_apps() {
        assert_eq!(
            for_target(false, true, false, false),
            PlatformFeatures {
                downloadable_plugins: true,
                local_runners: true,
                store_choices: true,
                app_store_versions: false,
                steps_aside: false,
                self_updates: false,
                shows_data_folder: false,
                epic_self_download: true,
                steam_windows_macos: false,
                stream_client_picker: false,
            }
        );
    }

    #[test]
    fn a_macos_desktop_build_allows_epic_self_download() {
        assert_eq!(
            for_target(false, false, true, false),
            PlatformFeatures {
                downloadable_plugins: true,
                local_runners: true,
                store_choices: false,
                app_store_versions: false,
                steps_aside: true,
                self_updates: true,
                shows_data_folder: true,
                epic_self_download: true,
                steam_windows_macos: true,
                stream_client_picker: true,
            }
        );
    }

    #[test]
    fn a_non_macos_desktop_build_leaves_epic_downloads_to_the_launcher() {
        assert_eq!(
            for_target(false, false, false, false),
            PlatformFeatures {
                downloadable_plugins: true,
                local_runners: true,
                store_choices: false,
                app_store_versions: false,
                steps_aside: true,
                self_updates: true,
                shows_data_folder: true,
                epic_self_download: false,
                steam_windows_macos: false,
                stream_client_picker: true,
            }
        );
    }

    #[test]
    fn the_mac_app_store_edition_downloads_no_code_runs_nothing_and_leaves_updates_to_the_store() {
        assert_eq!(
            for_target(false, false, true, true),
            PlatformFeatures {
                downloadable_plugins: false,
                local_runners: false,
                store_choices: false,
                app_store_versions: false,
                steps_aside: true,
                self_updates: false,
                shows_data_folder: true,
                epic_self_download: false,
                steam_windows_macos: false,
                stream_client_picker: true,
            }
        );
    }

    #[test]
    fn the_webview_reads_camel_case() {
        let json = serde_json::to_value(for_target(true, true, false, false)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "downloadablePlugins": false,
                "localRunners": false,
                "storeChoices": true,
                "appStoreVersions": true,
                "stepsAside": false,
                "selfUpdates": false,
                "showsDataFolder": false,
                "epicSelfDownload": false,
                "steamWindowsMacos": false,
                "streamClientPicker": false,
            })
        );
    }
}
