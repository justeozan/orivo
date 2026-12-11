# Desktop emulators: Switch, Dolphin, Custom emulator

Three built-in plugins under Settings › Plugins, on Windows, macOS and Linux
(not on a phone, not in the App Store edition). The logic is in
[`src-tauri/src/emulators.rs`](../../src-tauri/src/emulators.rs) (pure, tested),
the window side in [`emulator_commands.rs`](../../src-tauri/src/emulator_commands.rs),
the panels in [`src/emulators-panel.ts`](../../src/emulators-panel.ts) and a
game's row in [`src/game-emulator.ts`](../../src/game-emulator.ts).

**Orivo ships no emulator, game, key or firmware.** It downloads an emulator
from its own publisher when the player asks, and starts it with the game file
the player imported.

## What Play does

A card stays a `Direct` record; the choice lives in `emulators.json` beside
the catalog and is read at Play. An older Orivo starts the same card as before.

| The card is | Play starts |
| --- | --- |
| a Switch file (`nsp xci nca nro nso nup`) | the emulator its repack ships, up to 3 folders above the file (Fritchii, Lichii, Eden, Citron, Sudachi, Suyu, yuzu, Ryujinx, in that order); else the Switch plugin's default |
| an emulator (`lichii.exe`, `sudachi.exe`, …) with exactly one Switch file in its folder or `games/` | that emulator, booting that file |
| a GameCube/Wii file (`rvz wbfs gcz ciso wia gcm wad dol tgc`, and `iso elf` once Dolphin is set) | Dolphin |
| anything, with a choice on its page | that emulator |

Fritchii comes before Lichii because Fritchii's package carries a 120 KB
`lichii.exe` that only starts `fritchii.exe`.

Arguments, by family: yuzu forks `-f -g <file>`, Ryujinx `--fullscreen <file>`,
Dolphin `-b -e <file>` (`-b` closes Dolphin with the game). A custom emulator
takes its own template: words split on spaces, `"…"` keeps spaces, `{rom}` is
the file (appended when absent). No shell ever reads it, and the program is
only ever one picked in the native file dialog.

## Installs

| Emulator | Source | File |
| --- | --- | --- |
| Lichii | `api.github.com/repos/zortos293/Lichii/releases/latest` | `lichii-windows-x86_64.zip`, `lichii-macos-arm64.zip`, `lichii-linux-*.AppImage` |
| Fritchii | `api.github.com/repos/Frizti/Fritchii/releases/latest` | `*-Windows-x64.zip`, `*-Linux-x86_64.AppImage` (no Mac build) |
| Dolphin | `dolphin-emu.org/update/latest/beta` (its release feed) | `Windows x64` 7z, macOS dmg, Linux AppImage; only `dl.dolphin-emu.org` URLs are followed |

They unpack into Orivo's local data folder (`emulators/<id>`) with the
system's own tools: `tar.exe` on Windows (bsdtar, reads zip and 7z), `ditto`
and `hdiutil` on macOS. No new crate. Nothing downloaded is run until a game is
played.

Lichii and Fritchii ask first, in a native Yes/No dialog: they emulate a
console still on sale and Fritchii carries additional GPL §7 terms. Dolphin
installs in one press. Find (folder icon) points Orivo at a copy already on
disk; Remove forgets it, and deletes it only if Orivo installed it.

Windows' Dolphin needs the Visual C++ 2022 redistributable; Lichii's and
Fritchii's zips carry their own `vc_redist.x64.exe`. Orivo runs neither.
