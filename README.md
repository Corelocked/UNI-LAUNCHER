<div align="center">

<img src="app/src-tauri/icons/128x128@2x.png" width="128" alt="Uni Launcher icon" />

# Uni Launcher

**One library for all your PC games.** Steam, Epic Games, GOG, EA app, Ubisoft Connect, Battle.net, Amazon Games, HoYoPlay, Wuthering Waves, Arknights: Endfield, Infinity Nikki, itch.io, Riot, Xbox, Minecraft, CurseForge, Modrinth App, Prism Launcher, MultiMC, ATLauncher, GDLauncher, FTB App, Technic and Polyfrost OneClient in a single fast, native app, with playtime stats, Discord Rich Presence, save backups, themes and free-game alerts.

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
- **Game updates:** Honkai: Star Rail and Genshin Impact update right inside Uni Launcher, with progress, pause and resume (an unofficial feature that asks before each update). Steam downloads show live progress here; Steam itself still has to start them.
- **Skip the store's launcher:** GOG, itch.io, Amazon and Epic games that can run on their own start directly. Turn it off in **Settings → General**, or per game under **Launch options** (the store's cloud saves, achievements and overlay don't run on a direct start).
- **Tray icon** with recent games and quick launch. Set the Windows startup mode, global shortcut and opening page in **Settings → General**. If another app has claimed the shortcut, choose **Retry** after releasing it.
- **Searchable settings.** Press Ctrl+F inside Settings to find a section. **Library** controls the Home shelf, default filters, sorting and All games layout. **Controller** controls Big Picture button prompts, vibration, repeat speed and whether the window stays open while playing. **Store & alerts** controls pricing region, background refresh, Epic giveaways and desktop notifications.
- **Preferred copies.** Star a copy under **Play using** in game details to make it the default across Home, Library, Quick launch and the tray. Installed copies take priority.
- **Updates & Storage.** Open **Storage** for Steam downloads, per-drive free space and folder sizes. Recently detected sorts by the time Uni observed an install or reinstall.
- **Play Next.** Queue and reorder games from their details, switch Home shelves, mark progress and filter for local co-op. Save filter combinations from the library filter menu.
- **Import titles.** Choose **Library → Add → Import titles** and paste one title per line for a store. Mark access as owned or subscription. Matching store scans fill in launch details.
- **Big Picture mode.** Use the gamepad button in the title bar. The whole launcher works with a controller:
  - **Home:** the D-pad or left stick browses your games, A plays, Y favorites, X switches copies, and Start/Menu opens the game's full details (install, uninstall, saves, artwork, collections, launch options).
  - **Pages:** LB/RB switch between Home, Library, Activity, Storage and Store. On a page, the D-pad moves between controls, A presses them, B goes back, and LT/RT scroll a screen at a time.
  - **Text and dropdowns:** text fields open an on-screen keyboard (X deletes, Y adds a space, Start finishes). Dropdowns open a list you pick from.
  - **Confirmations** appear inside the window. LB/RB switch tabs in Settings.
  - **Keyboard:** arrow keys, Enter and Escape work too.
  - **File pickers:** choosing a file (custom artwork from disk, an executable to add) still opens the standard Windows dialog, which needs a mouse or keyboard. For Add game and launch options, you can type the path with the on-screen keyboard instead.
- **Library migration.** Export and restore a `.unilib` file in **Settings → Library**. It includes collections, preferred copies, progress, smart filters, custom artwork and completed sessions. Restore merges by store ID and rescans local installs. Relink manual executables and accounts on the destination PC. Game saves have their own backups.

### Taskbar
- **A new taskbar and Start menu come with the installer.** It asks once whether to set them up; who already has Uni Launcher is asked after the update. **Settings → Taskbar** has a switch for it: off, you have the Windows taskbar back and only the launcher, also after a restart.
- **In the bar:** your apps, a pill for music and messages, Spotify (needs Premium), who is in your Discord call, AI limits, GitHub activity and the batteries of wireless devices.
- **Downloads and torrents** that go on with the browser closed, and **floating videos** from windows behind others.
- **Windows settings:** display, sound, network, storage, security, app updates, wallpapers, and borderless or scaled games.
- The taskbar is [Smooth](https://github.com/Corelocked/smooth), which keeps itself up to date. If you already have it, Uni Launcher takes it over with all its settings; from then on it shows as a part of Uni Launcher and not as an app of its own, and uninstalling Uni Launcher offers to remove it too. Its [README](https://github.com/Corelocked/smooth#readme) describes everything it does. Needs Windows 11.

### Artwork
- Landscape key art, covers and logos fetched automatically and cached as optimized WebP.
- Minecraft modpacks use the pack's own art. Plain versions use the same art as OneClient (read from OneClient's local cache).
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
- **Steam wishlist.** Set a regional price target in the Store catalog. Desktop alerts run on Store refresh while Uni Launcher is running. After changing regions, save targets in the new currency.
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
| GOG | ✅ Registry (Galaxy & offline installers) | ✅ Galaxy's local database (read-only) | ✅ Directly, or via GOG Galaxy | Owned games need Galaxy installed |
| EA app | ✅ Install manifests | — | ✅ Game executable | EA games hand off to the EA app themselves |
| Ubisoft Connect | ✅ Registry | — | ✅ via Ubisoft Connect | |
| Battle.net | ✅ Registry | — | ✅ via Battle.net | Unknown products open the Battle.net app |
| Amazon Games | ✅ Local database (read-only) | — | ✅ via Amazon Games, or directly | Direct only when the game needs no Amazon sign-in |
| HoYoPlay (global & China) | ✅ Local launcher data (read-only) | — | ✅ Game executable | Genshin Impact, Honkai: Star Rail, Zenless Zone Zero, Honkai Impact 3rd and more; update alerts from HoYoPlay's version list; in-app updates for Star Rail and Genshin; Windows asks for admin as with HoYoPlay |
| Kuro Games | ✅ Registry & launcher files | — | ✅ Game executable | Wuthering Waves (global, China) and Punishing: Gray Raven; Windows asks for admin |
| Gryphline / Hypergryph | ✅ Launcher folders | — | ⚠️ Opens the launcher on the game | Arknights: Endfield; the game only starts from its own launcher |
| Infold Games | ✅ Registry & launcher files | — | ⚠️ Opens the Infold launcher | Infinity Nikki (global, China) |
| itch.io | ✅ Local database (read-only) | ✅ Local database (read-only) | ✅ via the itch app, or directly | Playtime and covers from itch; its sandbox setting is respected |
| Riot Games | ✅ Local files | — | ✅ via Riot Client | Never touches Vanguard or game files |
| Xbox / Microsoft Store | ✅ Installed packages | — | ✅ | |
| Minecraft (Java & Bedrock) | ✅ | — | ✅ | |
| CurseForge | ✅ Modpack instances | — | ✅ | |
| Polyfrost OneClient | ✅ Downloaded instances | — | ✅ | Instances not downloaded yet are hidden |
| Modrinth App | ✅ Local database (read-only) | — | ✅ | Older app versions only open the app |
| Prism Launcher / MultiMC | ✅ Instance folders | — | ✅ | MultiMC is looked for in the usual folders |
| ATLauncher | ✅ Instance folders | — | ✅ | |
| FTB App | ✅ Instance folders | — | ✅ via the FTB App | |
| GDLauncher | ✅ Instance folders | — | ⚠️ Opens GDLauncher | No supported way to start one instance |
| Technic | ✅ Installed packs | — | ⚠️ Opens the Technic Launcher | No supported way to start one pack |

**Ground rules this app follows:**
- No credentials are ever stored in plain text: API keys and tokens live in the Windows Credential Manager (via [`keyring`](https://crates.io/crates/keyring)).
- No scraping of signed-in pages and no automation of other apps' UIs. Integrations use official APIs, local install records, and documented URL schemes.
- Anything unofficial (e.g. Epic ownership sync, Epic's free-games feed) is clearly labeled and **off until you turn it on**. In-app game updates ask before every update, download only from the game's official servers and verify every file.
- Nothing that could interfere with anti-cheat. Games are always started through their own launcher or executable.
- No telemetry. The app only talks to the services you use (store APIs, artwork sources, your backup storage).

## Install

1. Download `Uni Launcher_<version>_x64-setup.exe` from the [Releases](../../releases) page.
2. Run it. It installs for your user only (no admin rights needed) and adds a Start menu entry.

> **Windows SmartScreen** may warn about an unrecognized app because the installer isn't code-signed yet. Click **More info → Run anyway**.

**Updates are automatic:** when a new version is released, the launcher shows an **Update** button in the title bar (or use **Settings → General → Check for updates**). Updates are verified against the project's signing key before they install.

Requires Windows 10 or 11 (64-bit); the taskbar needs Windows 11. The installer sets up Microsoft Edge WebView2 if it's missing (it's built into Windows 11).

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

Both first fetch the Smooth setup file named in `app/src-tauri/taskbar/smooth.json` and check its hash. To ship a newer one, change the version, address, size and hash there.

The installer is written to `target/release/bundle/nsis/`.

To build a release locally with updater files, set the signing key first (PowerShell: `$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content ~/.tauri/uni-launcher.key -Raw`); without it, `tauri build` still makes the installer but stops before signing the update files.

Run the tests and lints from the repository root:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cd app && npx tsc --noEmit
```

Tests that need the network are marked `#[ignore]`; run them with `cargo test -- --ignored`.

To check the production UI, run `npx playwright install chromium` once in `app`, then run `npm run test:ui`. The browser tests use a sample library and simulate desktop commands, so they leave your games and Windows settings untouched.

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
  connectors/         steam, epic, gog, ea, ubisoft, battlenet, amazon, hoyoplay, kuro, gryphline, infold, itch, riot, xbox, minecraft, curseforge, oneclient, minecraft-clients
  artwork/            Artwork fetching, resizing and WebP cache
  store/              Steam/Epic store lists and free-game promotions
  updater/            In-app game updates: HoYoPlay builds, verification, resume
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

- Registry-based save games
- Update status for launchers that record it locally besides Steam
- macOS and Linux builds

## Disclaimer

Uni Launcher is an independent project and is not affiliated with or endorsed by Valve, Epic Games, GOG, Electronic Arts, Ubisoft, Blizzard Entertainment, Amazon, HoYoverse/Cognosphere/miHoYo, Kuro Games, Hypergryph/Gryphline, Infold/Papergames, itch.io, Riot Games, Microsoft, Mojang, Overwolf/CurseForge, Polyfrost, Modrinth, Prism Launcher, MultiMC, ATLauncher, GDLauncher, Feed The Beast, Technic or Discord. All game names, artwork and trademarks belong to their respective owners.

## License

Licensed under either of [MIT](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE), at your option.

The installer also carries Smooth, a separate program under [GPL-3.0](app/src-tauri/taskbar/LICENSE-Smooth.txt). Its source code is at [Corelocked/smooth](https://github.com/Corelocked/smooth).
