# Releasing Orivo

Orivo ships as a self-updating desktop app. A release is one GitHub Release that
carries the installers for every platform **plus** an updater manifest
(`latest.json`) that installed copies poll on startup.

Every PR merged into `main` cuts a release. Four workflows do it:

| Workflow | File | Trigger | What it does |
| --- | --- | --- | --- |
| CI | `.github/workflows/ci.yml` | push to `main`, every PR | `web` (`typecheck` + Vitest), `e2e` (Playwright on macOS), `rust` (`cargo check` + tests on Linux / macOS / Windows), `plugin-artifact`, `android` (`cargo check`), and `perf` (non-blocking) |
| Auto tag | `.github/workflows/auto-tag.yml` | a PR merged into `main` | starts Tag release with a patch bump (`release:minor` / `release:major` label: bigger; `release:skip`: none). Docs- or Markdown-only PRs do not start it |
| Tag release | `.github/workflows/tag.yml` | Auto tag, or manual (`workflow_dispatch`) | works out the next version (or takes the one given), bumps it everywhere, commits to `main`, pushes `v<version>`, starts the release |
| Release | `.github/workflows/release.yml` | push of a `v*` tag, or manual | stages, verifies, then publishes the bundles, signatures and `latest.json` |

---

## 1. One-time setup: repository secrets

The repository secrets below live under **Settings → Secrets and variables →
Actions → Repository secrets**. The first two are required for desktop updater
signatures: without them the build still succeeds, but no `.sig` files and no
`latest.json` are produced, so the in-app updater silently stops working. The
Sentry secrets are optional.

| Secret | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | The **entire contents** of the minisign private key file `~/.orivo/orivo-updater.key`, including the `untrusted comment:` first line and the trailing newline. |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | An **empty string**. The key was generated without a password, so the secret exists but has no value. |
| `VITE_SENTRY_DSN` | Optional. The Sentry DSN from Sentry › Settings › Projects › _project_ › Client Keys (DSN). Vite inlines it at build time, so it has to exist before the build, not after. The Rust side reads the same variable at compile time to report panics. |
| `SENTRY_AUTH_TOKEN` | Optional. A Sentry auth token with `project:releases` and `org:read` (Settings › Auth Tokens). With it the desktop release uploads source maps for `orivo@<version>`; without it nothing changes and stack traces stay minified. |
| `ANDROID_UPLOAD_KEYSTORE_BASE64`, `ANDROID_UPLOAD_KEYSTORE_PASSWORD`, `ANDROID_UPLOAD_KEY_ALIAS` | The Google Play upload key, base64 of the keystore, its password and its alias. Required by the Android job: Play refuses a bundle it did not sign. See [`google-play.md`](platforms/google-play.md). |

The Android job also reads two repository **variables** (not secrets): `GOOGLE_PLAY_WORKLOAD_IDENTITY_PROVIDER` and `GOOGLE_PLAY_SERVICE_ACCOUNT`, which let it reach Google Play without any stored key ([`google-play.md`](platforms/google-play.md) › "The release job").

With the GitHub CLI:

```sh
gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.orivo/orivo-updater.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --body ""
gh secret set VITE_SENTRY_DSN --body "https://…@…ingest.de.sentry.io/…"
gh secret set SENTRY_AUTH_TOKEN --body "sntrys_…"
```

Leave `VITE_SENTRY_DSN` unset and every official build behaves exactly like a
build from source: the Sentry SDK never initialises, no network call is made,
and the in-app feedback button beside the profile picture stays hidden.

`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` still has to be created even though it is
empty: the Tauri bundler prompts interactively for a password when the variable
is unset, which hangs the CI job.

### Where the private key lives

- Private key: `~/.orivo/orivo-updater.key` — outside every checkout, so it
  survives a workspace being archived.
- Public key: `~/.orivo/orivo-updater.key.pub`, and the same value is baked into
  `src-tauri/tauri.conf.json` under `plugins.updater.pubkey`:

  ```
  dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEI0NzlBNjdCQjI4OUJBOTgKUldTWXVvbXllNlo1dEhXcC9ZL2ZUQzV4L1g5MWNyUHFJbDA1dkttWXh5clpxcmJhbk1FVG5rZkgK
  ```

`.context/orivo-updater.key` is also read as a fallback, but `.context/` is
per-workspace and gitignored: the key was originally kept only there and went
missing the moment that workspace was archived, which breaks every local
`tauri build` with *"A public key has been found, but no private key"*.
`~/.orivo/` is the copy to keep.

**Put the private key in a password manager today.** It is the only thing that
lets you ship an update that already-installed copies of Orivo will accept. If
it is lost, every existing install is permanently orphaned: you would have to
generate a new key pair, ship a new `pubkey`, and ask every user to download and
reinstall the app by hand. A fresh clone never has it.

### Building locally

`bundle.createUpdaterArtifacts` is on, so any `tauri build` signs the updater
archive and fails when the key is missing. Wrap bundling commands so the key is
picked up from either location:

```sh
./scripts/with-signing-key.sh pnpm tauri build --debug --bundles app
```

`tauri dev`, `pnpm test` and anything that does not bundle need no key.

To regenerate a key pair (only if the current one leaks or is lost):

```sh
pnpm tauri signer generate -w ~/.orivo/orivo-updater.key
```

Then update `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` and reset
both secrets.

---

## 2. Cutting a release

### Before you start

- Everything you want to ship is merged into `main` and CI is green.
- Nothing else: the release notes are written by `utils/scripts/release-notes.sh`:
  the version's highlights (below), one line per PR merged since the previous
  stable tag (`- #N : <PR title>`), then the download notes. PR titles are the
  changelog, so make them read well.

### Highlights

Settings › About shows "What's new in <version>" from
`src/release-highlights.ts`, not from the release body: PR titles are long and
English, the About page is short and translated. A PR with something a player
would notice adds, in the same change:

1. a title and a line to `src/locales/highlights.ts`, English and French
   (`tu`), a few words each: *Your Switch games, in Orivo* /
   *New plugin: install, update, add a game*. `src/release-highlights.test.ts`
   fails past 40 and 56 characters;
2. an item `{ icon, tone, titleKey, lineKey }` to the `"next"` bucket at the top
   of `src/release-highlights.ts` (`tone` is a plugin category, the tile's
   colour). Four per release at most are shown; merge small ones.

A fix, a refactor or CI work adds nothing. **Tag release** runs
`node utils/scripts/release-highlights.mjs stamp <version>`, which renames `"next"` to
the new version in the bump commit and opens an empty `"next"`; with nothing
waiting it changes nothing, and About keeps showing the last release that had
highlights, under that release's version. `release-notes.sh` puts the English
ones at the top of the GitHub release. Both need Node 22.18 or newer, which
loads the TypeScript directly.

### The normal path (recommended)

Merge the PR. That is all: **Auto tag** starts **Tag release** with the bump
its labels ask for (patch when none). Two PRs merged in a row get two
consecutive versions: Tag release runs one at a time and picks the number
itself.

To release without a merge (or with an exact version):

1. Go to **Actions → Tag release → Run workflow**.
2. Pick a bump, or enter the exact version **without** the leading `v` (for
   example `0.4.0`). Pre-releases like `0.4.0-rc.1` are accepted.
3. Run it. The workflow:
   - refuses to continue if `v0.4.0` already exists locally or on `origin`;
   - rewrites the single version literal in `package.json`,
     `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` and `Cargo.lock`
     (formatting is left untouched);
   - stamps the waiting highlights with the version (see Highlights above);
   - commits `chore(release): v0.4.0` to `main`;
   - pushes the annotated tag `v0.4.0`;
   - starts **Release** at that tag.
4. Watch **Actions → Release**. Four builds run in parallel (macOS arm64, macOS
   x86_64, Linux, Windows); a cold cache takes roughly 20-30 minutes.
5. The release starts as a draft while the four builds upload their assets. It
   becomes public only after the workflow confirms every installer, every
   updater target and the public `latest.json` feed.

> The tag workflow starts the release workflow explicitly instead of relying on
> the tag push. GitHub deliberately does not start workflow runs for events
> created with the built-in `GITHUB_TOKEN`, and `workflow_dispatch` is one of
> the two events exempted from that rule.

### The manual path

Pushing a tag from your machine triggers **Release** directly:

```sh
git switch main && git pull
# bump the version in package.json, src-tauri/Cargo.toml,
# src-tauri/tauri.conf.json and Cargo.lock — all four must match
git commit -am "chore(release): v0.4.0"
git push origin main
git tag -a v0.4.0 -m "Orivo v0.4.0"
git push origin v0.4.0
```

You can also run **Release** by hand from the Actions tab. Leave the `version`
input empty to reuse the version already in `package.json`, or set it to
retarget the run at `v<version>`.

### What gets published

| Platform | Installers | Updater artifact |
| --- | --- | --- |
| macOS (Apple Silicon + Intel, built separately) | `.dmg` | `.app.tar.gz` + `.sig` |
| Windows | NSIS `.exe`, `.msi` | NSIS `.exe` + `.sig` |
| Linux | `.AppImage`, `.deb`, `.rpm` | `.AppImage.tar.gz` + `.sig` |
| Android (arm64) | `Orivo_<version>_android.apk` (signed by Google Play), `.aab` | — |
| iPhone & iPad, sideload edition | `Orivo_<version>_ios-sideload.ipa` (unsigned) + `.json` | — |

Plus one `latest.json` shared by the four desktop builds.

The macOS `.app` is a directory, so GitHub cannot attach it as a standalone
file. The `.dmg` is the user-facing macOS installer; the `.app.tar.gz` is the
signed updater archive, not a manual download.

The Android `.apk` is a sideload download and is deliberately absent from
`latest.json`: Orivo does not update itself on Android, and Android installs
updates by comparing signatures, not by asking a manifest. That makes the
signing key the app's identity — the same key must sign every version or a
device refuses the update as a different app — and since Orivo is on Google
Play, that key is Play's. The job sends the bundle to Google Play and attaches
the universal APK Play generates and signs from it, so an install from GitHub
and an install from Play update each other
([`google-play.md`](platforms/google-play.md)). The bundle itself is signed with the
upload key; losing that one means asking Play support for a new one, not
losing the app. The `.aab` is not installable directly.

The `_ios-sideload.ipa` is the App Store app under another identifier, for
AltStore, SideStore or Sideloadly to sign with the player's own Apple ID; the
`.json` beside it is what orivo.evey.run's AltStore source is built from. Its
job is not a release gate yet. See [`ios-sideload.md`](platforms/ios-sideload.md).

`src-tauri/gen/android` is committed, unlike `gen/apple`, because the release
build needs it and because the signing configuration lives in its
`app/build.gradle.kts`. The files Tauri itself generates are still excluded by
its own nested `.gitignore`; the release job runs `tauri android init` to
restore them, which only ever creates files that are missing.

---

## 3. How the updater works

The app is configured (in `src-tauri/tauri.conf.json`) to poll a single
endpoint:

```
https://github.com/justeozan/orivo/releases/latest/download/latest.json
```

That URL is a GitHub redirect to the asset named `latest.json` on the newest
**published stable** release. The workflow first keeps a release as a draft,
then verifies it, and only then publishes it. Four things have to hold:

1. `includeUpdaterJson: true` on `tauri-apps/tauri-action`, so `latest.json` is
   generated and uploaded as a release asset. Each matrix job merges its own
   platform into the existing file, so the final manifest lists
   `darwin-aarch64`, `darwin-x86_64`, `linux-x86_64` and `windows-x86_64`.
2. `releaseDraft: true` while the matrix builds. A draft is intentionally
   invisible to `/releases/latest/download/`; `publish-release` removes that
   flag only after all verification passes.
3. Stable releases are marked as latest. Pre-releases such as `0.4.0-rc.1`
   are published but deliberately excluded from the stable updater feed.
4. Every updater URL points to an uploaded release asset and has a signature.

`updaterJsonPreferNsis: true` makes the Windows entry point at the NSIS
installer rather than the MSI, which matches the `currentUser` / `passive`
install mode configured for the bundle (no admin prompt on update).

The bundler signs every updater artifact with the minisign private key and
writes a detached `.sig` next to it; the app verifies that signature against the
embedded `pubkey` before installing anything. A build without
`TAURI_SIGNING_PRIVATE_KEY` produces no `.sig` and no `latest.json`.

The `verify-updater-manifest` job checks the staged release before it becomes
public. It fails the run if any of these is true:

- `latest.json` is not attached to the release;
- the release was made public before verification;
- the manifest's `version` does not match the tag (an install already on that
  version would never be offered the update);
- any of `darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, `windows-x86_64` is
  missing from `platforms` — one build failed, produced no signature, or a
  concurrent matrix job overwrote the shared manifest.
- a user-facing `.dmg`, `.exe`, `.msi`, `.AppImage`, `.deb` or `.rpm` asset is
  absent, or an updater entry points to a missing asset.

Only `publish-release` can then make the release public. For a stable release,
it also fetches the public endpoint and checks its version before completing.

The release job also refuses to start a build whose tag disagrees with the
version in `package.json` and `src-tauri/tauri.conf.json`, which is the same
mistake caught 30 minutes earlier.

Note: the in-app updater covers macOS, Windows and the AppImage. People who
installed from the `.deb` or `.rpm` update through their package manager or by
downloading the new package — that is a Tauri limitation, not a configuration
gap.

---

## 4. Code signing

The macOS download is signed with a *Developer ID Application* certificate and
notarized by Apple; Windows is not signed yet. This is independent of the
updater signature above: minisign proves the update came from us, the OS wants a
certificate from a paid program.

### macOS

Outside the Mac App Store, Developer ID is what lets Orivo stay unsandboxed: it
starts Moonlight with a host and a game on its command line
(`moonlight stream`), which a sandboxed app cannot do — the system drops the
arguments of any app a sandboxed process launches. The Mac App Store edition (`--features app-store`, see `docs/platforms/app-store.md`)
is the sandboxed one: it omits downloadable plugins, local runners and Quiky.

`release.yml` signs and notarizes in the `Prepare macOS signing and
notarization` step, from five repository secrets, and stops the macOS build if
any is missing:

| Secret | What it holds |
| --- | --- |
| `APPLE_CERTIFICATE` | base64 of a `.p12` holding the Developer ID Application certificate and its private key |
| `APPLE_CERTIFICATE_PASSWORD` | the password the `.p12` was exported with |
| `APPLE_API_KEY` | the App Store Connect API key ID used to notarize |
| `APPLE_API_ISSUER` | that key's issuer ID |
| `APPLE_API_PRIVATE_KEY` | the key's `.p8` file, as text |

Only the Account Holder can create a Developer ID certificate: App Store
Connect API keys are refused with *"This operation can only be performed by the
Account Holder"*. Create it at developer.apple.com › Certificates › + ›
*Developer ID Application* (G2 Sub-CA), from a CSR whose private key you keep,
then bundle both:

```sh
openssl x509 -inform der -in developerID_application.cer -out devid.pem
openssl pkcs12 -export -inkey devid.key -in devid.pem -out devid.p12
base64 -i devid.p12 | gh secret set APPLE_CERTIFICATE
```

That is macOS's own `openssl` (LibreSSL). With OpenSSL 3, add `-legacy` to the
`pkcs12` line: `security import` cannot read OpenSSL 3's default encryption.

The app is signed with the hardened runtime and `src-tauri/Entitlements.plist`,
which grants `allow-jit` and `allow-unsigned-executable-memory` and nothing else:
wasmtime compiles every plugin to machine code, and without them the hardened
runtime kills Orivo (SIGKILL) the first time a plugin runs. Notarization does
not catch that, so the job checks the signed entitlements itself, then what a
downloaded copy will go through — `codesign --verify`, `spctl --assess` and
`xcrun stapler validate` on the bundled app. There is no dry run: a manual
*Release* dispatch is a real release and publishes like a tag.
To check a release by hand:

```sh
spctl --assess --type execute --verbose=2 /Applications/Orivo.app
# /Applications/Orivo.app: accepted
# source=Notarized Developer ID
```

Copies installed before the first signed release keep working and update
themselves as before; the updater checks its own minisign signature, not
Apple's.

### Windows

SmartScreen shows *"Windows protected your PC"* on the installer. Users click
**More info → Run anyway**. The warning fades on its own as the installer
accumulates downloads, but only per binary — every new release starts over
until the app is signed.

### Linux

No warning. The AppImage may need `chmod +x Orivo_*.AppImage`.

### Testing the Windows and Linux builds on a Mac

You do not need a VM or GitHub Actions to sanity-check the other targets from an
Apple Silicon Mac. Two helper scripts wrap the whole flow:

```sh
./utils/scripts/run-windows-wine.sh
./utils/scripts/run-linux-docker.sh
```

- **Windows (`run-windows-wine.sh`)** cross-compiles the `x86_64-pc-windows-msvc`
  binary with `cargo-xwin`, then launches it under **Wine Staging**
  (`brew install --cask wine-staging`). The script auto-installs the remaining
  toolchain the first time: `cargo-xwin`, plus a complete LLVM toolchain
  (`brew install llvm lld`) that provides the `clang-cl`, `llvm-lib`, `llvm-rc`
  and `lld-link` that cc-rs and the MSVC cross-link step need (rustup's
  `llvm-tools-preview` alone lacks `llvm-lib`/`llvm-rc`). On the first run the
  script also provisions the **WebView2 Evergreen runtime** into the Wine prefix
  (official Standalone Installer, since winetricks dropped its `webview2` verb),
  and runs the browser with `--disable-gpu` software compositing to dodge a
  sporadic Wine `ole32` crash. WebView2 under Wine is still experimental — the
  run exercises the real Windows code paths below the UI, but treat the window
  as a smoke test, not the visual source of truth.
- **Linux (`run-linux-docker.sh`)** builds the Linux arm64 binary in a Docker
  container (`utils/scripts/orivo-linux-test.Dockerfile`, including
  `libwebkit2gtk-4.1`/`gtk3`) and displays it through **XQuartz**
  (`brew install --cask xquartz`). The first container build compiles the whole
  workspace and takes ~15–20 min; subsequent runs reuse the image so only the
  changed crate rebuilds.

These only test the target's native behaviour — signing, installers, and the
WebView2/WebKit analogues are exercised by real CI on native runners. Wine
builds also skip the Windows/MSI signing step, so they are never release
artifacts.

### The path to signed builds

Nothing in the workflow has to be restructured; signing is turned on with
secrets and a few config keys.

**macOS** — done, see above.

**Windows** — either Azure Trusted Signing (cheapest credible option, no
hardware token) or an OV/EV code-signing certificate from a CA. Configure it
under `bundle.windows` in `src-tauri/tauri.conf.json` (`signCommand`, or the
`trustedSigning` block) and add the corresponding secrets to the same `env:`
block.

Until then, SmartScreen will warn on every new Windows release; the
workaround (**More info → Run anyway**) is in the Windows section above.

---

## 5. Troubleshooting

**`verify-updater-manifest` fails with "latest.json is missing".**
The signing secrets are missing or misnamed, or
`bundle.createUpdaterArtifacts` was turned off in `src-tauri/tauri.conf.json`.
Without a signing key the bundler skips updater artifacts entirely, and
`tauri-action` then has no manifest to upload.

**`verify-updater-manifest` fails with "missing platform entries".**
Either that platform's build failed (check the matrix job), or two jobs finished
within seconds of each other and one read `latest.json` before the other had
uploaded it. Re-running the whole **Release** workflow for the same tag fixes
it: `tauri-action` reuses the existing release and merges the platforms back in.

**A build fails immediately with "Tag vX.Y.Z does not match the app version".**
The tag was pushed by hand without bumping all four version files. Delete the
tag (`git push origin :refs/tags/vX.Y.Z`), then use the **Tag release**
workflow, which bumps them together.

**Installed apps never see the update.**
Open `https://github.com/justeozan/orivo/releases/latest/download/latest.json`
in a browser. A 404 means there is no published stable release with a
`latest.json` asset. A 404 while the new workflow is still building is expected:
the release remains a draft until all platforms have been verified. A stale
version in the JSON means an older run is still the latest stable release.

**`pnpm install --frozen-lockfile` fails.**
`pnpm-lock.yaml` is out of sync with `package.json`. Run `pnpm install` locally
and commit the lockfile.

**The tag workflow says "Tag v0.4.0 already exists".**
Versions are never reused. Pick the next version, or, if the tag was pushed by
mistake and nothing was published, delete both the tag and its release
(`git push origin :refs/tags/v0.4.0` and `gh release delete v0.4.0`) before
retrying.

**The tag workflow cannot push to `main`.**
Branch protection is rejecting the `github-actions[bot]` push. Either allow the
Actions bot to bypass the rule, or cut the release with the manual path above.

**A Rust build fails only on one platform.**
The matrix keeps going (`fail-fast: false`), so the other bundles still publish.
Fix the platform, then re-run the failed job — `tauri-action` reuses the
existing release for that tag instead of creating a second one.
