<div align="center">

<img src="app/src-tauri/icons/128x128@2x.png" width="128" alt="Uni Launcher icon" />

# Uni Launcher

**One library for all your PC games.** Steam, Epic Games, Riot, Xbox, Minecraft, CurseForge and Polyfrost OneClient in a single fast, native app, with playtime stats, Discord Rich Presence, save backups, themes and free-game alerts.

Built with Rust and [Tauri 2](https://tauri.app) · Windows first

</div>

<!-- Screenshots: add images to docs/ and link them here, e.g. ![Home](docs/home.png) -->

## Features

### Unified library
- **Every launcher in one place.** Installed games are found automatically from each launcher's own install records; no sign-in needed.
- **Owned games too.** Link your Steam account (Web API key) to see games you own but haven't installed. Epic ownership is available as an opt-in (see [Platform support](#platform-support)).
- **Stays up to date by itself.** Install folders are watched, so installs, uninstalls and updates appear within seconds. Linked accounts re-sync in the background, so new purchases and claimed free games show up on their own.
- **Same game on several stores?** Copies are grouped into one entry with a source picker; merge or split entries by hand when needed.
- **Search, favorites, collections, hidden games**, filters by launcher, and list / covers / tiles layouts.
- **Launch, install, uninstall, open folder**, custom launch arguments, executable overrides, and non-store games you add yourself.
- **Steam updates:** see when a game has an update waiting or downloading (with progress), and jump to Steam's Downloads page.
- **Tray icon** with recent games; minimize to tray when a game starts.

### Artwork
- Landscape key art, covers and logos fetched automatically and cached as optimized WebP.
- Minecraft versions use the same art as OneClient (read from OneClient's local cache).
- **Custom artwork:** replace any game's landscape, cover or logo with your own image. Recommended sizes are shown in the editor:

  | Slot | Recommended | Minimum | Used for |
  |---|---|---|---|
  | Landscape | 3200 × 1800 (16:9) | 1920 × 1080 | Tiles, the Home background, banners |
  | Cover | 600 × 900 (2:3) | 400 × 600 | The Covers layout |
  | Logo | 1280 × 400, transparent | 640 × 200 | The title on Home |

- Optional [SteamGridDB](https://www.steamgriddb.com) API key for games no store provides art for.

### Activity
- Automatic **playtime tracking** for every launcher (detects the running game; idle time is excluded).
- **Activity page:** most-played spotlight, all-time and per-period totals, streaks, a year heatmap, top games, time per launcher and a session list. Export sessions as CSV or JSON.
- **Discord Rich Presence** through Discord's official local connection, using your own Discord application ID. Per-game opt-out and a stealth toggle.

### Store
- **Free to keep:** games currently free on Steam (and on the Epic Games Store, opt-in), with countdowns and a desktop notification when a new one appears.
- **Steam specials, new releases, top sellers and coming soon**, with prices for your region (or pick another region/currency).
- Store pages open in the Steam or Epic launcher when installed (where you're signed in), otherwise in your browser. Uni Launcher never handles payments or store logins.

### Save backups
- Finds save files for thousands of games using the community [Ludusavi manifest](https://github.com/mtkennerly/ludusavi-manifest) (from PCGamingWiki).
- Backs up after you play and checks before you launch, with conflict detection between PCs.
- Snapshots stored in a local or synced folder (OneDrive, Dropbox…), on WebDAV, or in S3-compatible storage, with optional end-to-end encryption (Argon2id + XChaCha20-Poly1305).

### Themes
- Dark, OLED, light and glass themes, plus your own: colors, fonts, corner radius, card shape, background image, Windows Mica/Acrylic effects and custom CSS. Themes are plain `.theme` files you can share.

## Platform support

| Launcher | Installed games | Owned games | Launch | Notes |
|---|---|---|---|---|
| Steam | ✅ Local files | ✅ Official Web API (your key) | ✅ | Update status and progress |
| Epic Games | ✅ Local files | ⚠️ Opt-in, unofficial | ✅ | Off by default |
| Riot Games | ✅ Local files | — | ✅ via Riot Client | Never touches Vanguard or game files |
| Xbox / Microsoft Store | ✅ Installed packages | — | ✅ | |
| Minecraft (Java & Bedrock) | ✅ | — | ✅ | |
| CurseForge | ✅ Modpack instances | — | ✅ | |
| Polyfrost OneClient | ✅ Downloaded instances | — | ✅ | Instances not downloaded yet are hidden |

**Ground rules this app follows:**
- No credentials are ever stored in plain text: API keys and tokens live in the Windows Credential Manager (via [`keyring`](https://crates.io/crates/keyring)).
- No scraping of signed-in pages and no automation of other apps' UIs. Integrations use official APIs, local install records, and documented URL schemes.
- Anything unofficial (e.g. Epic ownership sync, Epic's free-games feed) is clearly labeled and **off until you turn it on**.
- Nothing that could interfere with anti-cheat. Games are always started through their own launcher or executable.
- No telemetry. The app only talks to the services you use (store APIs, artwork sources, your backup storage).

## Install

1. Download `Uni Launcher_<version>_x64-setup.exe` from the [Releases](../../releases) page.
2. Run it. It installs for your user only (no admin rights needed) and adds a Start menu entry.

> **Windows SmartScreen** may warn about an unrecognized app because the installer isn't code-signed yet. Click **More info → Run anyway**.

**Updates are automatic:** when a new version is released, the launcher shows an **Update** button in the title bar (or use **Settings → Library → Check for updates**). Updates are verified against the project's signing key before they install.

Requires Windows 10 or 11 (64-bit). The installer sets up Microsoft Edge WebView2 if it's missing (it's built into Windows 11).

**First steps:** your installed games appear right away. To see owned-but-not-installed Steam games, open **Accounts** (the person icon) and link Steam with a [Steam Web API key](https://steamcommunity.com/dev/apikey).

## Build from source

**Prerequisites**
- [Rust](https://rustup.rs) 1.89 or newer
- [Node.js](https://nodejs.org) 20 or newer
- Windows: [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) ("Desktop development with C++") and WebView2 (preinstalled on Windows 11)

```sh
cd app
npm install
npx tauri dev     # run in development with hot reload
npx tauri build   # release build + installer
```

The installer is written to `target/release/bundle/nsis/`.

To build a release locally with updater files, set the signing key first (PowerShell: `$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content ~/.tauri/uni-launcher.key -Raw`); without it, `tauri build` still makes the installer but stops before signing the update files.

Run the tests and lints from the repository root:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cd app && npx tsc --noEmit
```

Tests that need the network are marked `#[ignore]`; run them with `cargo test -- --ignored`.

## Releasing a new version

Installed copies update from this repository's GitHub releases. Each release carries a `latest.json` and installer files signed with the maintainer's updater key; the app checks the signature against the public key in `app/src-tauri/tauri.conf.json` and refuses anything else.

**One-time setup**
1. Generate a signing key (keep the private key safe and **never commit it**; losing it means existing installs can't receive updates):
   ```sh
   cd app
   npx tauri signer generate -w ~/.tauri/uni-launcher.key
   ```
2. Put the contents of `uni-launcher.key.pub` in `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`, and set `plugins.updater.endpoints` to
   `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`.
3. In the GitHub repository, add two **Actions secrets**: `TAURI_SIGNING_PRIVATE_KEY` (the contents of `uni-launcher.key`) and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (its password, or empty).

**Each release**
1. Bump the version in `app/src-tauri/tauri.conf.json` (and, to keep them in step, `Cargo.toml` and `app/package.json`).
2. Commit, then tag and push: `git tag v0.2.0 && git push origin main --tags`.
3. The **Release** workflow builds the installer and updater files into a draft release. Add notes (they're shown in the in-app update dialog) and **publish** it. Installed launchers pick it up within a few hours, or immediately via *Check for updates*.

## Project layout

```
app/                  Tauri app
  src/                UI (SolidJS + TypeScript)
  src-tauri/          App shell: commands, background services, tray, themes
crates/
  core/               Library model, SQLite database, connector traits, launching
  connectors/         steam, epic, riot, xbox, minecraft, curseforge, oneclient
  artwork/            Artwork fetching, resizing and WebP cache
  store/              Steam/Epic store lists and free-game promotions
  tracker/            Running-game detection and idle time
  discord/            Discord Rich Presence over local IPC
  saves/              Save-game backup: manifest, snapshots, encryption, storage backends
```

Adding a launcher means implementing the `PlatformConnector` trait in `crates/core/src/connector.rs` (and optionally `AccountConnector` for owned-game sync).

## Where your data lives

| What | Where |
|---|---|
| Library database, settings, custom artwork, themes | `%APPDATA%\ugl\Unified Game Launcher\data` |
| Artwork and store cache (safe to delete) | `%LOCALAPPDATA%\ugl\Unified Game Launcher\cache` |
| API keys, tokens, backup passwords | Windows Credential Manager (`dev.ugl.launcher`) |

## Roadmap

- Controller navigation and a Big Picture (TV) mode
- Registry-based save games
- Update status for launchers that record it locally besides Steam
- macOS and Linux builds

## Disclaimer

Uni Launcher is an independent project and is not affiliated with or endorsed by Valve, Epic Games, Riot Games, Microsoft, Mojang, Overwolf/CurseForge, Polyfrost or Discord. All game names, artwork and trademarks belong to their respective owners.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option.
