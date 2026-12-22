//! Save-game backup: wires the `ugl-saves` engine to the library, the
//! keychain, launches (pre-launch sync check) and the tracker (back up after
//! playing).
//!
//! Every backup goes to this PC's local history (rollback, and the safety net
//! taken before any restore) and to every enabled storage backend.
//!
//! Sync model: `save_state` records the save state this PC last had in
//! common with the backups. Before a launch, the newest backup across all
//! backends is compared with it and with the files on disk:
//! * backups unchanged → nothing to do (local changes are uploaded after playing)
//! * backups changed, local unchanged → restore the newer backup automatically
//! * both changed → ask the user (conflict dialog)

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use ugl_core::library::{Library, SaveBackendRow, SavePrefs, SaveTarget, SyncBase, setting_keys};
use ugl_core::util::unix_now;
use ugl_core::{Error, PlatformId, Result};
use ugl_saves::backend::{self, LocalFolder};
use ugl_saves::crypto::RepoKey;
use ugl_saves::manifest::{Lookup, MatchKind};
use ugl_saves::resolve::{Location, ResolveInput, resolve};
use ugl_saves::snapshot::{self, LocalState, Reason, SnapshotMeta};
use ugl_saves::sync_folders::{self, SyncFolder};
use ugl_saves::{BackendConfig, ManifestGame, ManifestIndex, ManifestStatus, Repo, Store};

pub const EVENT_SAVES_CHANGED: &str = "saves://changed";
pub const EVENT_SAVES_CONFLICT: &str = "saves://conflict";
pub const EVENT_MANIFEST: &str = "saves://manifest";

/// Backend id used for this PC's local history in the UI.
pub const HISTORY_ID: i64 = 0;
const REMOTE_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize)]
pub struct BackendView {
    pub id: i64,
    pub name: String,
    pub kind: &'static str,
    pub location: String,
    pub encrypted: bool,
    pub enabled: bool,
    pub last_ok: Option<i64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavesOverview {
    pub manifest: ManifestStatus,
    pub manifest_refreshing: bool,
    pub backends: Vec<BackendView>,
    pub sync_folders: Vec<SyncFolder>,
    pub history_dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameSaves {
    pub game_id: i64,
    pub manifest_name: Option<String>,
    pub matched_by: Option<MatchKind>,
    pub manifest_ready: bool,
    pub locations: Vec<Location>,
    pub warnings: Vec<String>,
    pub files: usize,
    pub bytes: u64,
    pub prefs: SavePrefs,
    pub base: Option<SyncBase>,
    /// The launched copy's install folder is unknown, so `<base>` paths can't be resolved.
    pub install_known: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotView {
    pub backend_id: i64,
    pub backend_name: String,
    pub id: String,
    pub created_at: i64,
    pub machine: String,
    pub reason: Reason,
    pub files: usize,
    pub size: u64,
    pub archive_size: u64,
    pub tree_hash: String,
}

impl SnapshotView {
    fn new(backend_id: i64, backend_name: &str, m: &SnapshotMeta) -> Self {
        Self {
            backend_id,
            backend_name: backend_name.to_string(),
            id: m.id.clone(),
            created_at: m.created_at,
            machine: m.machine.clone(),
            reason: m.reason,
            files: m.files.len(),
            size: m.size,
            archive_size: m.archive_size,
            tree_hash: m.tree_hash.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotList {
    pub items: Vec<SnapshotView>,
    /// Tree hash of the files on disk now (to mark the matching backup).
    pub local_tree: Option<String>,
    pub errors: Vec<BackendError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendError {
    pub backend_id: i64,
    pub name: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackupReport {
    pub snapshot_id: Option<String>,
    /// Why nothing was backed up (no files, unchanged).
    pub skipped: Option<String>,
    pub uploaded: usize,
    pub errors: Vec<BackendError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RestoreReport {
    pub files: usize,
    pub bytes: u64,
    pub skipped: Vec<String>,
    /// Id of the safety backup taken first (in this PC's history).
    pub safety_snapshot: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SaveConflict {
    pub source_id: i64,
    pub game_id: i64,
    pub title: String,
    pub local_modified: Option<i64>,
    pub local_files: usize,
    pub local_size: u64,
    pub cloud: SnapshotView,
}

/// The user's answer to a conflict.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SaveChoice {
    /// Restore the newer backup, then launch.
    Cloud,
    /// Keep the files on this PC (and upload them), then launch.
    Local,
    /// Launch without checking.
    Skip,
}

/// What a new backend needs; secrets are moved to the keychain.
#[derive(Debug, Clone, Deserialize)]
pub struct NewBackend {
    pub name: String,
    pub config: BackendConfig,
    pub secret: Option<String>,
    pub passphrase: Option<String>,
}

struct GameCtx {
    target: SaveTarget,
    manifest: Option<ManifestGame>,
    matched_by: Option<MatchKind>,
    input: ResolveInput,
    /// Folder name in the repositories (manifest name, so other PCs agree).
    key: String,
    /// Older folder name to also look in (title, before a manifest match).
    alt_key: Option<String>,
}

/// Released when dropped.
struct Busy {
    set: Arc<Mutex<HashSet<i64>>>,
    id: i64,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.set.lock().expect("busy lock").remove(&self.id);
    }
}

pub struct SavesService {
    library: Arc<Library>,
    http: reqwest::Client,
    manifest: Arc<ManifestIndex>,
    manifest_refreshing: AtomicBool,
    history_dir: PathBuf,
    history: tokio::sync::OnceCell<Arc<Repo>>,
    steam_root: Option<PathBuf>,
    repos: tokio::sync::Mutex<HashMap<i64, Arc<Repo>>>,
    busy: Arc<Mutex<HashSet<i64>>>,
    /// A conflict found while the window was closed (tray launch); handed to
    /// the UI when it loads.
    pending: Mutex<Option<SaveConflict>>,
}

fn store_of(platform: PlatformId) -> Store {
    match platform {
        PlatformId::Steam => Store::Steam,
        PlatformId::Epic => Store::Epic,
        PlatformId::Xbox => Store::Microsoft,
        PlatformId::Gog => Store::Gog,
        PlatformId::Ubisoft => Store::Uplay,
        _ => Store::Other,
    }
}

fn random_ref(kind: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("saves:{kind}:{nanos:x}")
}

impl SavesService {
    pub fn new(library: Arc<Library>, data_dir: &std::path::Path, cache_dir: &std::path::Path) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("UniLauncher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build()
            .unwrap_or_default();
        Arc::new(Self {
            library,
            http,
            manifest: Arc::new(ManifestIndex::open(cache_dir)),
            manifest_refreshing: AtomicBool::new(false),
            history_dir: data_dir.join("save-history"),
            history: tokio::sync::OnceCell::new(),
            steam_root: ugl_steam::find_steam_root(),
            repos: tokio::sync::Mutex::new(HashMap::new()),
            busy: Arc::new(Mutex::new(HashSet::new())),
            pending: Mutex::new(None),
        })
    }

    /// Background startup work: refresh the manifest when it is a week old.
    pub fn start(self: &Arc<Self>, app: &AppHandle) {
        let (me, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            // Let the library scan and artwork have the network first.
            tokio::time::sleep(Duration::from_secs(20)).await;
            if me.manifest.is_stale(unix_now()) {
                me.refresh_manifest(&app).await;
            }
        });
    }

    pub async fn refresh_manifest(&self, app: &AppHandle) {
        if self.manifest_refreshing.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = app.emit(EVENT_MANIFEST, ());
        match self.manifest.refresh(&self.http, unix_now()).await {
            Ok(changed) => tracing::info!(changed, "save manifest checked"),
            Err(e) => tracing::warn!("save manifest refresh failed: {e}"),
        }
        self.manifest_refreshing.store(false, Ordering::Release);
        let _ = app.emit(EVENT_MANIFEST, ());
    }

    fn lock(&self, game_id: i64) -> Result<Busy> {
        if !self.busy.lock().expect("busy lock").insert(game_id) {
            return Err(Error::Unsupported("a backup or restore of this game is already running".into()));
        }
        Ok(Busy { set: Arc::clone(&self.busy), id: game_id })
    }

    async fn history(&self) -> Result<Arc<Repo>> {
        self.history
            .get_or_try_init(|| async {
                let store: Arc<dyn ugl_saves::CloudStorageProvider> =
                    Arc::new(LocalFolder::new(self.history_dir.clone()));
                let repo = match Repo::probe(store.as_ref()).await? {
                    Some(info) => Repo::open(store, &info, None)?,
                    None => Repo::init(store, None, unix_now()).await?.0,
                };
                Ok::<_, Error>(Arc::new(repo))
            })
            .await
            .cloned()
    }

    async fn keychain_get(&self, key: Option<String>) -> Result<Option<String>> {
        let Some(key) = key else { return Ok(None) };
        let secrets = self.library.secrets();
        tokio::task::spawn_blocking(move || secrets.get(&key)).await.map_err(|e| Error::Task(e.to_string()))?
    }

    async fn keychain_set(&self, key: String, value: String) -> Result<()> {
        let secrets = self.library.secrets();
        tokio::task::spawn_blocking(move || secrets.set(&key, &value)).await.map_err(|e| Error::Task(e.to_string()))?
    }

    async fn keychain_delete(&self, key: Option<String>) {
        let Some(key) = key else { return };
        let secrets = self.library.secrets();
        let _ = tokio::task::spawn_blocking(move || secrets.delete(&key)).await;
    }

    /// The repository of a configured backend (cached).
    async fn repo(&self, row: &SaveBackendRow) -> Result<Arc<Repo>> {
        if let Some(r) = self.repos.lock().await.get(&row.id) {
            return Ok(Arc::clone(r));
        }
        let config: BackendConfig = serde_json::from_str(&row.config_json)?;
        let secret = self.keychain_get(row.secret_ref.clone()).await?;
        let key = match self.keychain_get(row.key_ref.clone()).await? {
            Some(k) => Some(RepoKey::from_base64(&k)?),
            None => None,
        };
        let store = backend::connect(&config, secret, self.http.clone())?;
        let info = tokio::time::timeout(REMOTE_TIMEOUT, Repo::probe(store.as_ref()))
            .await
            .map_err(|_| Error::Http(format!("{} did not respond", row.name)))??;
        let repo = match info {
            Some(info) => Repo::open(store, &info, key)?,
            // The folder was emptied or moved; start over if we can.
            None if !row.encrypted => Repo::init(store, None, unix_now()).await?.0,
            None => {
                return Err(Error::NotFound(
                    "the encrypted backups at this location are gone; remove and re-add the location".into(),
                ));
            }
        };
        let repo = Arc::new(repo);
        self.repos.lock().await.insert(row.id, Arc::clone(&repo));
        Ok(repo)
    }

    async fn enabled_backends(&self) -> Result<Vec<SaveBackendRow>> {
        Ok(self.library.save_backends().await?.into_iter().filter(|b| b.enabled).collect())
    }

    async fn report(&self, id: i64, result: &Result<()>) {
        let err = result.as_ref().err().map(ToString::to_string);
        if let Err(e) = self.library.save_backend_report(id, err).await {
            tracing::warn!("could not record backend status: {e}");
        }
    }

    async fn context(&self, game_id: i64) -> Result<GameCtx> {
        let target =
            self.library.save_target(game_id).await?.ok_or_else(|| Error::NotFound(format!("game {game_id}")))?;
        let mut lookup = Lookup { name: target.prefs.manifest_name.clone(), ..Default::default() };
        for s in &target.sources {
            if s.platform == PlatformId::Steam
                && let Ok(id) = s.platform_game_id.parse()
            {
                lookup.steam_ids.push(id);
            }
        }
        lookup.titles.push(target.title.clone());
        lookup.titles.extend(target.sources.iter().map(|s| s.title.clone()));
        let index = Arc::clone(&self.manifest);
        let found = tokio::task::spawn_blocking(move || index.lookup(&lookup))
            .await
            .map_err(|e| Error::Task(e.to_string()))??;
        let (manifest, matched_by) = match found {
            Some((g, how)) => (Some(g), Some(how)),
            None => (None, None),
        };
        // The copy whose install folder `<base>` refers to: installed first.
        let primary = target.sources.iter().find(|s| s.installed && s.install_dir.is_some()).or(target.sources.first());
        let store = primary.map(|s| store_of(s.platform)).unwrap_or(Store::Other);
        let input = ResolveInput {
            install_dir: primary
                .and_then(|s| s.install_dir.clone())
                .filter(|_| primary.is_some_and(|s| s.installed))
                .map(PathBuf::from),
            store,
            steam_root: (store == Store::Steam).then(|| self.steam_root.clone()).flatten(),
            custom_paths: target.prefs.custom_paths.iter().map(PathBuf::from).collect(),
        };
        let key = manifest.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| target.title.clone());
        let alt_key = (ugl_saves::slug(&key) != ugl_saves::slug(&target.title)).then(|| target.title.clone());
        Ok(GameCtx { target, manifest, matched_by, input, key, alt_key })
    }

    async fn resolve_files(ctx: &GameCtx) -> Result<ugl_saves::SaveSet> {
        let (manifest, input) = (ctx.manifest.clone(), ctx.input.clone());
        tokio::task::spawn_blocking(move || resolve(manifest.as_ref(), &input))
            .await
            .map_err(|e| Error::Task(e.to_string()))
    }

    async fn scan(files: Vec<ugl_saves::SaveFile>) -> Result<LocalState> {
        tokio::task::spawn_blocking(move || snapshot::scan(&files)).await.map_err(|e| Error::Task(e.to_string()))?
    }

    async fn keep(&self) -> usize {
        self.library.setting::<u32>(setting_keys::SAVES_KEEP, 10).await.clamp(1, 100) as usize
    }

    // ---------- overview & backends ----------

    pub async fn overview(&self) -> Result<SavesOverview> {
        let rows = self.library.save_backends().await?;
        let backends = rows.iter().filter_map(|r| view_of(r).ok()).collect();
        let index = Arc::clone(&self.manifest);
        let manifest = tokio::task::spawn_blocking(move || index.status()).await.unwrap_or_default();
        let sync_folders = tokio::task::spawn_blocking(sync_folders::detect).await.unwrap_or_default();
        Ok(SavesOverview {
            manifest,
            manifest_refreshing: self.manifest_refreshing.load(Ordering::Acquire),
            backends,
            sync_folders,
            history_dir: self.history_dir.display().to_string(),
        })
    }

    pub async fn add_backend(&self, new: NewBackend) -> Result<BackendView> {
        let name = new.name.trim().to_string();
        if name.is_empty() || name.len() > 80 {
            return Err(Error::parse("name", "1–80 characters"));
        }
        let secret = new.secret.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let passphrase = new.passphrase.filter(|p| !p.is_empty());
        if let Some(p) = &passphrase
            && p.chars().count() < 8
        {
            return Err(Error::parse("passphrase", "use at least 8 characters"));
        }
        if new.config.needs_secret() && secret.is_none() {
            return Err(Error::parse("password / secret key", "required"));
        }
        let store = backend::connect(&new.config, secret.clone(), self.http.clone())?;
        let existing = tokio::time::timeout(REMOTE_TIMEOUT, Repo::probe(store.as_ref()))
            .await
            .map_err(|_| Error::Http("the storage did not respond".into()))??;
        let key = match (existing, passphrase.as_deref()) {
            (Some(info), Some(p)) if info.encrypted() => Some(Repo::unlock(&info, p).await?),
            (Some(info), None) if info.encrypted() => {
                return Err(Error::Secret(
                    "this location holds encrypted backups; enter the passphrase you chose on your other PC".into(),
                ));
            }
            (Some(_), Some(_)) => {
                return Err(Error::Unsupported(
                    "this location already holds unencrypted backups; leave the passphrase empty to use it".into(),
                ));
            }
            (Some(_), None) => None,
            // New repository; writing repo.json also proves we can write here.
            (None, p) => Repo::init(Arc::clone(&store), p, unix_now()).await?.1,
        };
        let encrypted = key.is_some();
        let secret_ref = match secret {
            Some(s) => {
                let r = random_ref("secret");
                self.keychain_set(r.clone(), s).await?;
                Some(r)
            }
            None => None,
        };
        let key_ref = match key {
            Some(k) => {
                let r = random_ref("key");
                self.keychain_set(r.clone(), k.to_base64()).await?;
                Some(r)
            }
            None => None,
        };
        let config_json = serde_json::to_string(&new.config)?;
        let id = self.library.save_backend_insert(name, config_json, secret_ref, key_ref, encrypted).await?;
        let row = self.library.save_backend(id).await?.ok_or_else(|| Error::NotFound("new backend".into()))?;
        view_of(&row)
    }

    /// Removes the configuration and its keychain entries; the backups stay
    /// where they are.
    pub async fn remove_backend(&self, id: i64) -> Result<()> {
        if let Some(row) = self.library.save_backend_delete(id).await? {
            self.keychain_delete(row.secret_ref).await;
            self.keychain_delete(row.key_ref).await;
        }
        self.repos.lock().await.remove(&id);
        Ok(())
    }

    pub async fn set_backend_enabled(&self, id: i64, enabled: bool) -> Result<()> {
        self.library.save_backend_set_enabled(id, enabled).await
    }

    pub async fn test_backend(&self, id: i64) -> Result<()> {
        let row = self.library.save_backend(id).await?.ok_or_else(|| Error::NotFound(format!("backend {id}")))?;
        self.repos.lock().await.remove(&id);
        let result = async {
            let repo = self.repo(&row).await?;
            tokio::time::timeout(REMOTE_TIMEOUT, repo.list("connection-test"))
                .await
                .map_err(|_| Error::Http("timed out".into()))?
                .map(|_| ())
        }
        .await;
        self.report(id, &result).await;
        result
    }

    // ---------- per game ----------

    pub async fn game(&self, game_id: i64) -> Result<GameSaves> {
        let ctx = self.context(game_id).await?;
        let set = Self::resolve_files(&ctx).await?;
        let base = self.library.save_base(game_id).await?;
        Ok(GameSaves {
            game_id,
            manifest_name: ctx.manifest.as_ref().map(|m| m.name.clone()),
            matched_by: ctx.matched_by,
            manifest_ready: self.manifest.status().games > 0,
            files: set.files.len(),
            bytes: set.locations.iter().map(|l| l.bytes).sum(),
            locations: set.locations,
            warnings: set.warnings,
            install_known: ctx.input.install_dir.is_some(),
            prefs: ctx.target.prefs,
            base,
        })
    }

    pub async fn set_prefs(&self, game_id: i64, prefs: SavePrefs) -> Result<()> {
        self.library.save_prefs_set(game_id, prefs).await
    }

    pub fn search_manifest(&self, query: &str) -> Result<Vec<String>> {
        self.manifest.search(query, 20)
    }

    /// Back up now. `Reason::Auto` skips unchanged saves.
    pub async fn backup(&self, game_id: i64, reason: Reason) -> Result<BackupReport> {
        let _busy = self.lock(game_id)?;
        let ctx = self.context(game_id).await?;
        self.backup_locked(&ctx, reason).await
    }

    async fn backup_locked(&self, ctx: &GameCtx, reason: Reason) -> Result<BackupReport> {
        let game_id = ctx.target.game_id;
        let skipped =
            |why: &str| BackupReport { snapshot_id: None, skipped: Some(why.into()), uploaded: 0, errors: vec![] };
        let set = Self::resolve_files(ctx).await?;
        if set.files.is_empty() {
            return Ok(skipped("no save files found"));
        }
        let files = set.files;
        let (state, archive) = tokio::task::spawn_blocking(move || snapshot::build(&files))
            .await
            .map_err(|e| Error::Task(e.to_string()))??;
        if state.is_empty() {
            return Ok(skipped("no save files found"));
        }
        let base = self.library.save_base(game_id).await?;
        let history = self.history().await?;
        if reason == Reason::Auto {
            let unchanged_since_sync = base.as_ref().is_some_and(|b| b.tree_hash == state.tree_hash);
            let latest_local = history.latest(&ctx.key).await.ok().flatten();
            if unchanged_since_sync && latest_local.is_some_and(|l| l.tree_hash == state.tree_hash) {
                return Ok(skipped("saves unchanged since the last backup"));
            }
        }
        let now = time::OffsetDateTime::now_utc();
        let meta = SnapshotMeta {
            format: snapshot::FORMAT,
            id: snapshot::new_id(now),
            game: ctx.target.title.clone(),
            created_at: now.unix_timestamp(),
            machine: ugl_saves::machine_name(),
            reason,
            tree_hash: state.tree_hash.clone(),
            files: state.files.clone(),
            size: state.size,
            archive_size: archive.len() as u64,
        };
        let keep = self.keep().await;
        history.put(&ctx.key, &meta, archive.clone()).await?;
        if let Err(e) = history.prune(&ctx.key, keep).await {
            tracing::warn!("pruning local save history: {e}");
        }

        let mut report =
            BackupReport { snapshot_id: Some(meta.id.clone()), skipped: None, uploaded: 0, errors: vec![] };
        for row in self.enabled_backends().await? {
            let result = async {
                let repo = self.repo(&row).await?;
                tokio::time::timeout(Duration::from_secs(600), repo.put(&ctx.key, &meta, archive.clone()))
                    .await
                    .map_err(|_| Error::Http("upload timed out".into()))??;
                if let Err(e) = repo.prune(&ctx.key, keep).await {
                    tracing::warn!(backend = %row.name, "pruning backups: {e}");
                }
                Ok(())
            }
            .await;
            self.report(row.id, &result).await;
            match result {
                Ok(()) => report.uploaded += 1,
                Err(e) => report.errors.push(BackendError {
                    backend_id: row.id,
                    name: row.name.clone(),
                    error: e.to_string(),
                }),
            }
        }
        // Only a state every backend has is "in sync"; otherwise the next
        // pre-launch check could mistake the older remote copy for news.
        if report.errors.is_empty() {
            self.library.save_base_set(game_id, meta.id.clone(), meta.tree_hash.clone()).await?;
        }
        tracing::info!(game = %ctx.target.title, files = meta.files.len(), uploaded = report.uploaded, "saves backed up");
        Ok(report)
    }

    async fn repo_by_id(&self, backend_id: i64) -> Result<(Arc<Repo>, String)> {
        if backend_id == HISTORY_ID {
            return Ok((self.history().await?, "This PC".into()));
        }
        let row = self
            .library
            .save_backend(backend_id)
            .await?
            .ok_or_else(|| Error::NotFound(format!("backend {backend_id}")))?;
        Ok((self.repo(&row).await?, row.name))
    }

    pub async fn snapshots(&self, game_id: i64) -> Result<SnapshotList> {
        let ctx = self.context(game_id).await?;
        let set = Self::resolve_files(&ctx).await?;
        let local = if set.files.is_empty() { None } else { Self::scan(set.files).await.ok() };
        let mut list = SnapshotList { items: Vec::new(), local_tree: local.map(|l| l.tree_hash), errors: Vec::new() };
        let mut sources = vec![(HISTORY_ID, "This PC".to_string(), self.history().await)];
        for row in self.enabled_backends().await? {
            let repo = self.repo(&row).await;
            sources.push((row.id, row.name, repo));
        }
        for (id, name, repo) in sources {
            let result = async {
                let repo = repo?;
                let mut metas = tokio::time::timeout(REMOTE_TIMEOUT, repo.list(&ctx.key))
                    .await
                    .map_err(|_| Error::Http("timed out".into()))??;
                if let Some(alt) = &ctx.alt_key {
                    metas.extend(repo.list(alt).await.unwrap_or_default());
                }
                Ok::<_, Error>(metas)
            }
            .await;
            match result {
                Ok(metas) => list.items.extend(metas.iter().map(|m| SnapshotView::new(id, &name, m))),
                Err(e) => list.errors.push(BackendError { backend_id: id, name, error: e.to_string() }),
            }
        }
        list.items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| a.backend_id.cmp(&b.backend_id)));
        Ok(list)
    }

    pub async fn delete_snapshot(&self, game_id: i64, backend_id: i64, snapshot_id: &str) -> Result<()> {
        let ctx = self.context(game_id).await?;
        let (repo, _) = self.repo_by_id(backend_id).await?;
        repo.delete(&ctx.key, snapshot_id).await?;
        if let Some(alt) = &ctx.alt_key {
            repo.delete(alt, snapshot_id).await?;
        }
        Ok(())
    }

    /// Restore a backup. The current files are first backed up to this PC's
    /// history. If the restored version is older than the newest backup, it
    /// is uploaded again so it becomes the newest everywhere (an intentional
    /// rollback must not be undone by the next sync).
    pub async fn restore(&self, game_id: i64, backend_id: i64, snapshot_id: &str) -> Result<RestoreReport> {
        let _busy = self.lock(game_id)?;
        let ctx = self.context(game_id).await?;
        let (repo, _) = self.repo_by_id(backend_id).await?;
        let report = self.restore_locked(&ctx, &repo, snapshot_id).await?;
        let newest = self.newest_remote(&ctx).await;
        let restored_tree = self.library.save_base(game_id).await?.map(|b| b.tree_hash);
        if let Some((_, newest)) = newest
            && Some(&newest.tree_hash) != restored_tree.as_ref()
            && let Err(e) = self.backup_locked(&ctx, Reason::Manual).await
        {
            tracing::warn!("uploading the restored saves failed: {e}");
        }
        Ok(report)
    }

    async fn restore_locked(&self, ctx: &GameCtx, repo: &Repo, snapshot_id: &str) -> Result<RestoreReport> {
        let fetched = match repo.fetch(&ctx.key, snapshot_id).await {
            Err(Error::NotFound(_)) if ctx.alt_key.is_some() => {
                repo.fetch(ctx.alt_key.as_deref().expect("checked"), snapshot_id).await
            }
            other => other,
        };
        let (meta, archive) = fetched?;

        // Safety net: keep what is on disk now, unless it is the same save.
        let set = Self::resolve_files(ctx).await?;
        let mut safety_snapshot = None;
        if !set.files.is_empty() {
            let files = set.files.clone();
            let (state, current) = tokio::task::spawn_blocking(move || snapshot::build(&files))
                .await
                .map_err(|e| Error::Task(e.to_string()))??;
            if !state.is_empty() && state.tree_hash != meta.tree_hash {
                let now = time::OffsetDateTime::now_utc();
                let safety = SnapshotMeta {
                    format: snapshot::FORMAT,
                    id: snapshot::new_id(now),
                    game: ctx.target.title.clone(),
                    created_at: now.unix_timestamp(),
                    machine: ugl_saves::machine_name(),
                    reason: Reason::PreRestore,
                    tree_hash: state.tree_hash,
                    files: state.files,
                    size: state.size,
                    archive_size: current.len() as u64,
                };
                self.history().await?.put(&ctx.key, &safety, current).await?;
                safety_snapshot = Some(safety.id);
            }
        }

        let roots = ctx.input.roots();
        let meta2 = meta.clone();
        let restored = tokio::task::spawn_blocking(move || snapshot::restore(&archive, &meta2, |p| roots.locate(p)))
            .await
            .map_err(|e| Error::Task(e.to_string()))??;
        self.library.save_base_set(ctx.target.game_id, meta.id.clone(), meta.tree_hash.clone()).await?;
        tracing::info!(game = %ctx.target.title, files = restored.files, snapshot = %meta.id, "saves restored");
        Ok(RestoreReport { files: restored.files, bytes: restored.bytes, skipped: restored.skipped, safety_snapshot })
    }

    /// The newest backup of this game across all enabled backends.
    async fn newest_remote(&self, ctx: &GameCtx) -> Option<(SaveBackendRow, SnapshotMeta)> {
        let mut best: Option<(SaveBackendRow, SnapshotMeta)> = None;
        for row in self.enabled_backends().await.ok()? {
            let result = async {
                let repo = self.repo(&row).await?;
                tokio::time::timeout(REMOTE_TIMEOUT, repo.latest(&ctx.key))
                    .await
                    .map_err(|_| Error::Http("timed out".into()))?
            }
            .await;
            match result {
                Ok(Some(meta)) if best.as_ref().is_none_or(|(_, b)| meta.id > b.id) => best = Some((row, meta)),
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(backend = %row.name, "save sync check: {e}");
                    self.report(row.id, &Err(e)).await;
                }
            }
        }
        best
    }

    // ---------- hooks ----------

    async fn auto_enabled(&self, ctx: &GameCtx) -> bool {
        ctx.target.prefs.auto_sync && self.library.setting(setting_keys::SAVES_AUTO, true).await
    }

    /// Before launching `source_id`: pull newer saves, or report a conflict.
    pub async fn before_launch(&self, app: &AppHandle, source_id: i64) -> Result<Option<SaveConflict>> {
        let Some(game_id) = self.library.source_game_id(source_id).await? else { return Ok(None) };
        if self.enabled_backends().await?.is_empty() {
            return Ok(None);
        }
        let Ok(_busy) = self.lock(game_id) else {
            tracing::info!(game_id, "save sync busy; launching without the check");
            return Ok(None);
        };
        let ctx = self.context(game_id).await?;
        let installed = ctx.target.sources.iter().any(|s| s.source_id == source_id && s.installed);
        if !installed
            || !self.auto_enabled(&ctx).await
            || (ctx.manifest.is_none() && ctx.target.prefs.custom_paths.is_empty())
        {
            return Ok(None);
        }
        let Some((row, remote)) = self.newest_remote(&ctx).await else { return Ok(None) };
        let set = Self::resolve_files(&ctx).await?;
        let local = Self::scan(set.files).await?;
        let base = self.library.save_base(game_id).await?;

        match decide(base.as_ref().map(|b| b.tree_hash.as_str()), &local.tree_hash, local.is_empty(), &remote.tree_hash)
        {
            Decision::InSync => {
                if base.as_ref().is_none_or(|b| b.tree_hash != remote.tree_hash) {
                    self.library.save_base_set(game_id, remote.id.clone(), remote.tree_hash.clone()).await?;
                }
                Ok(None)
            }
            Decision::Nothing => Ok(None),
            Decision::Pull => {
                tracing::info!(game = %ctx.target.title, from = %row.name, "restoring newer saves before launch");
                let repo = self.repo(&row).await?;
                self.restore_locked(&ctx, &repo, &remote.id).await?;
                let _ = app.emit(EVENT_SAVES_CHANGED, game_id);
                Ok(None)
            }
            Decision::Conflict => Ok(Some(SaveConflict {
                source_id,
                game_id,
                title: ctx.target.title.clone(),
                local_modified: local.modified,
                local_files: local.files.len(),
                local_size: local.size,
                cloud: SnapshotView::new(row.id, &row.name, &remote),
            })),
        }
    }

    /// Apply the user's answer to a conflict (before the launch continues).
    pub async fn resolve_conflict(self: &Arc<Self>, app: &AppHandle, source_id: i64, choice: SaveChoice) -> Result<()> {
        let Some(game_id) = self.library.source_game_id(source_id).await? else { return Ok(()) };
        match choice {
            SaveChoice::Skip => Ok(()),
            SaveChoice::Cloud => {
                let _busy = self.lock(game_id)?;
                let ctx = self.context(game_id).await?;
                let (row, remote) =
                    self.newest_remote(&ctx).await.ok_or_else(|| Error::NotFound("the newer backup".into()))?;
                let repo = self.repo(&row).await?;
                self.restore_locked(&ctx, &repo, &remote.id).await?;
                let _ = app.emit(EVENT_SAVES_CHANGED, game_id);
                Ok(())
            }
            SaveChoice::Local => {
                // Upload this PC's saves in the background so they become the newest.
                let (me, app) = (Arc::clone(self), app.clone());
                tauri::async_runtime::spawn(async move {
                    match me.backup(game_id, Reason::Manual).await {
                        Ok(_) => {
                            let _ = app.emit(EVENT_SAVES_CHANGED, game_id);
                        }
                        Err(e) => tracing::warn!("uploading kept saves failed: {e}"),
                    }
                });
                Ok(())
            }
        }
    }

    /// A play session ended: back up if anything changed.
    pub fn after_session(self: &Arc<Self>, app: &AppHandle, source_id: i64) {
        let (me, app) = (Arc::clone(self), app.clone());
        tauri::async_runtime::spawn(async move {
            let run = async {
                let Some(game_id) = me.library.source_game_id(source_id).await? else { return Ok(()) };
                let ctx = me.context(game_id).await?;
                if !me.auto_enabled(&ctx).await {
                    return Ok(());
                }
                // Give the game a moment to finish writing on exit.
                tokio::time::sleep(Duration::from_secs(5)).await;
                let report = me.backup(game_id, Reason::Auto).await?;
                if report.snapshot_id.is_some() {
                    let _ = app.emit(EVENT_SAVES_CHANGED, game_id);
                }
                for e in &report.errors {
                    tracing::warn!(backend = %e.name, "save upload failed: {}", e.error);
                }
                Ok::<_, Error>(())
            };
            if let Err(e) = run.await {
                tracing::warn!(source_id, "automatic save backup failed: {e}");
            }
        });
    }

    pub fn overview_history_dir(&self) -> String {
        self.history_dir.display().to_string()
    }

    pub fn set_pending(&self, conflict: Option<SaveConflict>) {
        *self.pending.lock().expect("pending lock") = conflict;
    }

    pub fn take_pending(&self) -> Option<SaveConflict> {
        self.pending.lock().expect("pending lock").take()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// This PC already has the newest backup.
    InSync,
    /// The backups have nothing new for this PC (local changes upload after playing).
    Nothing,
    /// Only the backups changed: restore the newest one.
    Pull,
    /// Both changed since the last sync: ask.
    Conflict,
}

/// The pre-launch sync rule. `base` is the state this PC last had in common
/// with the backups; `None` means this PC never synced this game.
fn decide(base: Option<&str>, local: &str, local_empty: bool, remote: &str) -> Decision {
    if local == remote {
        return Decision::InSync;
    }
    let remote_changed = base != Some(remote);
    let local_changed = match base {
        Some(b) => b != local,
        None => !local_empty,
    };
    match (local_changed, remote_changed) {
        (_, false) => Decision::Nothing,
        (false, true) => Decision::Pull,
        (true, true) => Decision::Conflict,
    }
}

fn view_of(row: &SaveBackendRow) -> Result<BackendView> {
    let config: BackendConfig = serde_json::from_str(&row.config_json)?;
    Ok(BackendView {
        id: row.id,
        name: row.name.clone(),
        kind: config.kind(),
        location: config.location(),
        encrypted: row.encrypted,
        enabled: row.enabled,
        last_ok: row.last_ok,
        last_error: row.last_error.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Decision, decide};

    #[test]
    fn pre_launch_sync_rules() {
        // identical files: nothing to do whatever the history
        assert_eq!(decide(Some("a"), "b", false, "b"), Decision::InSync);
        // another PC uploaded, this PC unchanged: pull
        assert_eq!(decide(Some("a"), "a", false, "b"), Decision::Pull);
        // only this PC changed: it uploads after playing
        assert_eq!(decide(Some("a"), "c", false, "a"), Decision::Nothing);
        // both changed: ask
        assert_eq!(decide(Some("a"), "c", false, "b"), Decision::Conflict);
        // fresh PC without saves: pull
        assert_eq!(decide(None, "empty", true, "b"), Decision::Pull);
        // fresh PC that already has (different) saves: ask
        assert_eq!(decide(None, "c", false, "b"), Decision::Conflict);
    }
}
