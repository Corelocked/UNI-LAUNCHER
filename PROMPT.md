You are a senior Rust systems and desktop application engineer. I want to design and build a high-performance, native, cross-platform (Windows-first) **Unified Game Launcher** written in **Rust** that acts as a bridge and single hub for my games, accounts, chats, free game alerts, playtime analytics, cloud saves, Discord presence, custom themes, and controller/Big Picture navigation.

---

### 1. Supported Platforms & Connectors
Design a modular plugin/connector architecture (`PlatformConnector` trait) supporting:
1. **Steam**
2. **Riot Games** (Riot Client — Valorant, League of Legends, TFT, etc.)
3. **Epic Games**
4. **Xbox Launcher** (Microsoft Store / PC Game Pass / UWP & GamingServices)
5. **Minecraft** (Official Launcher — Java & Bedrock profiles)
6. **CurseForge** (Modpacks & CurseForge-managed games)
7. **One Client** (Custom/extensible client connector with local discovery & launch hooks)

**Important Engineering Constraint:** Be honest and realistic about platform API boundaries, OAuth restrictions, Terms of Service (e.g., no Discord self-botting), and anti-cheat safety (e.g., Riot Vanguard). Never use hacks that risk account bans or store plaintext credentials. Use official APIs, OAuth/device flows, IPC protocols, and local manifest/registry/filesystem scanning where appropriate, storing all tokens securely in the OS keychain (`keyring`).

---

### 2. Core Features

#### A. Unified Game Library & Account Linking
- **Account Linking:** Connect accounts for each supported platform so both **installed** and **owned (uninstalled)** games appear in one unified library.
- **Origin Platform Icons:** Every game card, list row, detail page, and launch button must display a clear **platform badge/icon** showing where the game comes from.
- **Deduplication:** If the same game exists on multiple platforms, allow grouping/linking with a source selector showing each platform icon.
- **Essential Launcher UX:**
  - Instant fuzzy search, filters (installed, platform, genre, favorites, hidden, custom collections/tags), and sorting (recently played, most played, A–Z, release date).
  - Rich game metadata & artwork (box art, hero banners, logos) fetched asynchronously and cached locally in optimized format (WebP/resized thumbnails).
  - Launch delegation to native clients (with custom CLI launch args, pre/post-launch hooks, and direct exe overrides), plus install/uninstall/open-install-folder actions.
  - Manual/custom game & non-store executable support.
  - System tray integration, minimize-to-tray on game launch, and quick-launch recent games from tray.

#### B. Unified / Combined Chat, Friends Hub & Discord Integration
- **Combined Friends List:** Aggregate online/in-game/away/offline presence across connected platforms, showing each friend's platform icon and current game.
- **Combined Chat Interface:** Unified inbox and conversation threads with clear platform indicators, desktop notifications, unread badges, and local SQLite message caching.
- **Graceful Capability Handling:** Implement a `ChatBridge` trait with explicit capability flags (`FullChat`, `PresenceOnly`, `DeepLinkOnly`, `Unsupported`). Integrate real protocols/APIs where feasible (e.g., Steam, Riot, Xbox) and clearly surface native-client deep links where a platform does not expose a chat API—do not fake live integrations.
- **Discord Integration (ToS-Compliant):**
  - **Rich Presence (Local IPC / Discord RPC):** Automatically broadcast the currently running game (including non-Steam, Minecraft/CurseForge modpacks, Riot, Epic, Xbox, and One Client games) with elapsed session timer, game artwork, and platform label, with privacy toggles (hide game / stealth mode).
  - **Discord Social / Activity Hooks:** Support official Discord OAuth2 / RPC / webhook or local client deep-link features where permitted (e.g., quick-join/invite status, optional Discord notification forwarding), strictly avoiding unauthorized self-bot tokens.

#### C. Free Games Tracker
- Dedicated **Free Games** section showing currently free-to-claim games, limited-time 100% discounts, and free weekends across Steam, Epic Games, Xbox/Game Pass perks, and PC storefronts.
- Display platform icon, expiration countdown timer, "Already in Library" indicator (cross-referenced against my unified library), and 1-click claim/open links.
- Background scheduled refresh with optional native desktop notifications for new drops.

#### D. Playtime & Gaming Statistics
- **Accurate Local Process Tracker:** Lightweight OS-level process/child-process tracker that detects game launches (including wrapped/launcher-spawned processes like Riot Client, Java/Minecraft, CurseForge instances, and UWP Xbox apps) and tracks active playtime with idle/AFK detection.
- **Historical Sync & Reconciliation:** Import existing playtime from platforms that expose it (e.g., Steam, Xbox) and reconcile with locally tracked sessions without double-counting.
- **Analytics Dashboard:** Total playtime, per-game and per-platform breakdowns, daily/weekly/monthly activity heatmaps, streaks, recent session logs, and JSON/CSV export.

#### E. Universal Cloud Save Backup & Sync
- **Automatic Save Path Discovery:** Detect game save directories and registry keys using an extensible manifest database (compatible with PCGamingWiki / Ludusavi-style save path rules) plus manual custom save-path overrides per game.
- **Pre-Launch / Post-Exit Sync:** Automatically snapshot and sync saves on game exit (and check for newer cloud versions before launch) without breaking native Steam Cloud or Epic Cloud saves.
- **Safe Versioning & Conflict Resolution:** Incremental compressed snapshots (`zstd`), version history rollback, checksum verification, and a clean UI prompt when local vs. cloud conflicts occur.
- **Pluggable Storage Backends (`CloudStorageProvider` trait):** Support user-owned backends such as S3/Cloudflare R2, WebDAV/Nextcloud, Google Drive, OneDrive, or local/NAS folder sync, with optional client-side end-to-end encryption.

#### F. Custom Themes & Visual Personalization
- **Theme Engine:** Built-in presets (Dark, OLED Black, Light, Glass/Mica) plus full user-customizable themes defined via portable JSON/TOML theme packs (color tokens, typography, border radius, card aspect ratio, background artwork/blur opacity, optional custom CSS overrides if using web-based UI).
- **Live Preview & Sharing:** Hot-reload theme switching without restarting the app, plus import/export of `.theme` bundles.
- **Layout Controls:** Switchable grid/list/hero views, density presets, and per-collection visual customization.

#### G. Controller Support & Big Picture Mode
- **Native Gamepad Input:** Low-latency controller support (Xbox, DualSense, Switch Pro, generic XInput/DirectInput via `gilrs` or equivalent) with dynamic button-glyph switching (Xbox vs. PlayStation vs. Nintendo icons).
- **10-Foot Big Picture UI:** Dedicated couch/TV full-screen mode toggled via UI button, hotkey, or controller Guide/Home combo, featuring spatial D-pad/stick focus navigation, smooth hardware-accelerated animations, quick-access radial/overlay menu, and audio feedback cues.
- **Seamless Handoff:** Automatically pause launcher controller input while a game is focused so inputs never bleed into the background UI, and resume cleanly when the game exits.

---

### 3. Architecture & Optimization Requirements
Keep the launcher **fast, lightweight, and optimized**:
- **Workspace Structure:** Organize as a Rust Cargo workspace:
  - `crates/core` (domain models, traits, SQLite persistence via `sqlx` or `rusqlite`, config, OS keyring)
  - `crates/connectors/*` (isolated crate per platform: `steam`, `riot`, `epic`, `xbox`, `minecraft`, `curseforge`, `one_client`)
  - `crates/tracker` (low-overhead process & playtime monitor)
  - `crates/chat` (unified chat & presence aggregator)
  - `crates/discord` (Discord Rich Presence IPC & ToS-safe integrations)
  - `crates/freebies` (free games API/feed aggregator)
  - `crates/cloud_saves` (save path manifest resolver, `zstd` snapshot engine, encryption, storage backends)
  - `crates/input` (controller/gamepad polling, focus state, glyph detection)
  - `app` (GUI layer + theme engine + Desktop & Big Picture views — recommend and justify either **Tauri v2** with Rust backend + minimal virtualized frontend OR pure Rust GUI like **Iced**/**GPUI**, weighing custom theme flexibility, Big Picture animations, and idle RAM)
- **Performance Targets:**
  - Near-0% CPU usage when idle or minimized to tray (suspend controller polling & UI animations when minimized or while a game is running).
  - Low idle RAM footprint; avoid heavy background polling (use event-driven updates, backoff, ETags, and filesystem mtime checks).
  - Virtualized library grid/list capable of smoothly scrolling 1,000+ games at 60+ FPS in both Desktop and Big Picture modes.
  - Fully async non-blocking I/O (`tokio`) so UI never freezes during scans, cloud save uploads, artwork caching, or API syncs.

---

### 4. How We Should Work (Step-by-Step)
Do **not** dump partial placeholder code immediately. Start with **Phase 1**:
1. **Feasibility & Capability Matrix:** Provide an honest table covering all 7 platforms + Discord across *Account Auth*, *Owned Library Sync*, *Installed Game Detection*, *Launching*, *Chat/Presence*, *Playtime Sync*, *Cloud Saves*, and *Free Games*—marking what is officially supported, locally detectable, or restricted.
2. **Tech Stack & Architecture Blueprint:** Recommend the GUI framework (specifically factoring in custom theming, Big Picture 60 FPS navigation, and low RAM), SQLite schema, core Rust traits (`PlatformConnector`, `ChatBridge`, `CloudStorageProvider`, `GameTracker`), and Cargo workspace layout.
3. **Phased Implementation Roadmap:** Break development into clean, runnable milestones:
   - **M1:** Cargo workspace, local game discovery across platforms, unified library with platform icons & launching
   - **M2:** Account linking, artwork caching, theme engine & custom layouts
   - **M3:** Process tracker, playtime analytics dashboard & Discord Rich Presence
   - **M4:** Cloud save discovery, versioned snapshots & pluggable sync backends
   - **M5:** Free games tracker & unified chat/friends hub
   - **M6:** Controller input layer, Big Picture Mode & final performance profiling

Wait for my approval on Phase 1 before writing the scaffold and implementation code.
