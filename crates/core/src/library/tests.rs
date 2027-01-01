use super::reconcile;
use super::views::load_views;
use super::*;
use crate::account::{AccountConnector, LinkRequest, LinkedAccount, OwnedSync, Tier};
use crate::secrets::MemoryStore;
use crate::{ArtKind, LaunchSpec, PlatformId};

fn game(id: &str, title: &str) -> DiscoveredGame {
    DiscoveredGame::new(id, title, LaunchSpec::Uri { uri: format!("test://{id}") })
}

fn apply(conn: &mut Connection, platform: PlatformId, games: &[DiscoveredGame], owned: bool) {
    let tx = conn.transaction().unwrap();
    if owned {
        reconcile::owned(&tx, platform, games, unix_now()).unwrap();
    } else {
        reconcile::installed(&tx, platform, games, unix_now()).unwrap();
    }
    tx.commit().unwrap();
}

#[tokio::test]
async fn failed_launch_does_not_change_play_history() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let missing = LaunchSpec::Exec { program: dir.path().join("missing.exe"), args: vec![], cwd: None };
    let mut g = DiscoveredGame::new("1", "Missing game", missing);
    g.last_played = Some(500);
    apply(&mut conn, PlatformId::Steam, &[g], false);
    let lib = library(conn, vec![]);
    let id = lib.list().await.unwrap()[0].sources[0].id;
    assert!(lib.launch(id).await.is_err());
    assert_eq!(lib.list().await.unwrap()[0].last_played, Some(500));
}

#[tokio::test]
async fn preferred_copy_and_tray_follow_reinstalls() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut first = game("1", "Hades");
    first.last_played = Some(500);
    apply(&mut conn, PlatformId::Steam, &[first], false);
    apply(&mut conn, PlatformId::Epic, &[game("h", "Hades")], false);
    let lib = library(conn, vec![]);
    let g = lib.list().await.unwrap().remove(0);
    let epic = g.sources[1].id;
    assert!(lib.edit_game(g.id, GameEdit::Prefer { source: Some(999) }).await.is_err());
    lib.edit_game(g.id, GameEdit::Prefer { source: Some(epic) }).await.unwrap();
    assert_eq!(lib.list().await.unwrap()[0].sources[0].id, epic);
    assert_eq!(lib.recent(6).await.unwrap(), vec![(epic, "Hades".into())]);
    lib.with_db(|c| {
        apply(c, PlatformId::Epic, &[], false);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(lib.recent(6).await.unwrap()[0].0, g.sources[0].id);
    lib.with_db(|c| {
        apply(c, PlatformId::Epic, &[game("h", "Hades")], false);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(lib.list().await.unwrap()[0].sources[0].id, epic);
    lib.split_source(epic).await.unwrap();
    assert!(lib.list().await.unwrap().iter().all(|g| g.preferred_source.is_none()));
}

#[tokio::test]
async fn import_and_restore_keep_metadata_and_local_paths() {
    let lib = library(crate::db::open_in_memory().unwrap(), vec![]);
    lib.import_titles(PlatformId::Gog, "Hades\nPortal\nHades".into(), true).await.unwrap();
    let games = lib.list().await.unwrap();
    assert_eq!(games.len(), 2);
    let id = games[0].id;
    let copy = games[0].sources[0].id;
    lib.with_db(|c| {
        apply(c, PlatformId::Gog, &[game("77", "Hades")], false);
        Ok(())
    })
    .await
    .unwrap();
    let first = lib.list().await.unwrap().remove(0);
    assert_eq!(first.sources.len(), 1);
    assert_eq!(first.sources[0].id, copy);
    assert_eq!(first.sources[0].access.as_deref(), Some("subscription"));
    assert!(first.sources[0].installed_at.is_some());
    lib.edit_game(id, GameEdit::Prefer { source: Some(copy) }).await.unwrap();
    lib.edit_game(id, GameEdit::Progress { value: "finished".into() }).await.unwrap();
    for game in &games {
        lib.edit_game(game.id, GameEdit::Queue { action: "add".into() }).await.unwrap();
    }
    lib.edit_game(id, GameEdit::Queue { action: "down".into() }).await.unwrap();
    lib.session_open(copy, 1000).await.unwrap();
    lib.session_close(copy, 1000, 1300, 300, 0).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.unilib");
    let art = dir.path().join("cover.webp");
    std::fs::write(&art, b"RIFF0000WEBP").unwrap();
    lib.custom_art_set(id, ArtKind::Cover, art, (80, 90)).await.unwrap();
    let collection = lib.create_collection("Friends".into()).await.unwrap();
    lib.set_in_collection(collection, id, true).await.unwrap();
    assert_eq!(lib.backup_library(path.clone()).await.unwrap(), 2);
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut local = game("77", "Hades");
    local.install_dir = Some("D:/Games/Hades".into());
    apply(&mut conn, PlatformId::Gog, &[game("1", "Other"), local], false);
    let dest = library(conn, vec![]);
    for _ in 0..2 {
        dest.restore_library(path.clone(), dir.path().to_owned()).await.unwrap();
        let restored = dest.list().await.unwrap();
        assert_eq!(restored.len(), 3);
        let g = restored.iter().find(|g| g.title == "Hades").unwrap();
        assert_eq!(g.preferred_source, Some(g.sources[0].id));
        assert_eq!(g.sources[0].install_dir.as_deref(), Some("D:/Games/Hades"));
        assert_eq!(g.sources[0].sessions, 1);
        assert_eq!(g.collections.len(), 1);
        assert_eq!(g.queue_position, Some(1));
        assert!(g.finished_at.is_some());
        assert!(std::path::Path::new(&g.cover.as_ref().unwrap().path).exists());
    }
}

#[test]
fn groups_same_title_across_platforms() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Steam, &[game("1", "Hades™"), game("2", "Celeste")], false);
    apply(&mut conn, PlatformId::Epic, &[game("Hades", "Hades")], false);
    let views = load_views(&conn).unwrap();
    assert_eq!(views.len(), 2);
    assert_eq!(views.iter().find(|g| g.title.starts_with("Hades")).unwrap().sources.len(), 2);
}

#[test]
fn uninstalled_unowned_games_disappear_but_owned_stay() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Steam, &[game("1", "Hades"), game("2", "Celeste")], false);
    let mut celeste = game("2", "Celeste");
    celeste.playtime_secs = Some(3600);
    celeste.install = Some(LaunchSpec::Uri { uri: "steam://install/2".into() });
    apply(&mut conn, PlatformId::Steam, &[celeste, game("3", "Owned Only")], true);

    // Both uninstalled locally.
    apply(&mut conn, PlatformId::Steam, &[], false);
    let views = load_views(&conn).unwrap();
    let titles: Vec<_> = views.iter().map(|g| g.title.as_str()).collect();
    assert!(!titles.contains(&"Hades"), "not installed and not owned: hidden");
    let celeste = views.iter().find(|g| g.title == "Celeste").unwrap();
    assert!(!celeste.installed && celeste.sources[0].owned && celeste.sources[0].can_install);
    assert_eq!(celeste.playtime_secs, Some(3600));
    assert!(titles.contains(&"Owned Only"));
}

#[test]
fn local_scan_does_not_erase_api_playtime() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut owned = game("1", "Portal");
    owned.playtime_secs = Some(7200);
    owned.last_played = Some(1_700_000_000);
    apply(&mut conn, PlatformId::Steam, &[owned], true);
    apply(&mut conn, PlatformId::Steam, &[game("1", "Portal")], false);
    let g = &load_views(&conn).unwrap()[0];
    assert!(g.installed);
    assert_eq!(g.playtime_secs, Some(7200));
    assert_eq!(g.last_played, Some(1_700_000_000));
}

#[test]
fn instances_never_auto_group() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut a = game("a", "Vanilla");
    a.group_by_title = false;
    let mut b = a.clone();
    b.platform_game_id = "b".into();
    apply(&mut conn, PlatformId::Oneclient, &[a], false);
    apply(&mut conn, PlatformId::Curseforge, &[b], false);
    assert_eq!(load_views(&conn).unwrap().len(), 2);
}

#[test]
fn artwork_is_queued_once_per_origin_set() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut g = game("1", "Portal");
    g.art.cover.push(crate::ArtRef::Url { url: "https://x/c.jpg".into() });
    apply(&mut conn, PlatformId::Steam, std::slice::from_ref(&g), false);
    conn.execute("UPDATE artwork SET status = 'ok', path = 'c.webp'", []).unwrap();
    apply(&mut conn, PlatformId::Steam, std::slice::from_ref(&g), false);
    let pending: i64 =
        conn.query_row("SELECT COUNT(*) FROM artwork WHERE status = 'pending'", [], |r| r.get(0)).unwrap();
    assert_eq!(pending, 0, "unchanged origins must not requeue");
    g.art.cover[0] = crate::ArtRef::Url { url: "https://x/new.jpg".into() };
    apply(&mut conn, PlatformId::Steam, &[g], false);
    let pending: i64 =
        conn.query_row("SELECT COUNT(*) FROM artwork WHERE status = 'pending'", [], |r| r.get(0)).unwrap();
    assert_eq!(pending, 1);
}

fn library(conn: Connection, accounts: Vec<Arc<dyn AccountConnector>>) -> Library {
    Library::new(conn, Vec::new(), accounts, Arc::new(MemoryStore::default()))
}

#[tokio::test]
async fn merge_and_split_survive_rescans() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Steam, &[game("1", "DOOM (2016)")], false);
    apply(&mut conn, PlatformId::Epic, &[game("doom", "DOOM")], false);
    let lib = library(conn, Vec::new());
    let views = lib.list().await.unwrap();
    assert_eq!(views.len(), 2, "titles differ, no auto-group");
    lib.merge_games(views[0].id, views[1].id).await.unwrap();
    let views = lib.list().await.unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].sources.len(), 2);

    let epic_source = views[0].sources.iter().find(|s| s.platform == PlatformId::Epic).unwrap().id;
    lib.split_source(epic_source).await.unwrap();
    assert_eq!(lib.list().await.unwrap().len(), 2);
    lib.scan().await.unwrap(); // no connectors: must not regroup anything
    assert_eq!(lib.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn custom_art_overrides_fetched_art_and_survives_merge() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut portal = game("1", "Portal");
    portal.art.hero.push(crate::ArtRef::Url { url: "https://x/h.jpg".into() });
    apply(&mut conn, PlatformId::Steam, &[portal, game("2", "Portal Dupe")], false);
    conn.execute("UPDATE artwork SET status = 'ok', path = 'fetched.webp' WHERE kind = 'hero'", []).unwrap();
    let lib = library(conn, Vec::new());
    let views = lib.list().await.unwrap();
    let (keep, dupe) = (views[0].id, views[1].id);
    assert_eq!(views[0].hero.as_ref().unwrap().path, "fetched.webp");

    assert!(lib.custom_art_set(keep, ArtKind::Hero, "mine.webp".into(), (1920, 1080)).await.unwrap().is_none());
    let replaced = lib.custom_art_set(keep, ArtKind::Hero, "mine2.webp".into(), (3840, 2160)).await.unwrap();
    assert_eq!(replaced, Some("mine.webp".into()), "the old file is handed back for deletion");
    lib.custom_art_set(dupe, ArtKind::Cover, "dupe-cover.webp".into(), (600, 900)).await.unwrap();
    assert!(lib.custom_art_set(9999, ArtKind::Logo, "x.webp".into(), (1, 1)).await.is_err());

    lib.merge_games(keep, dupe).await.unwrap();
    let g = &lib.list().await.unwrap()[0];
    assert_eq!(g.hero.as_ref().unwrap().path, "mine2.webp");
    assert_eq!(g.cover.as_ref().unwrap().path, "dupe-cover.webp", "merged entry's pick moves over");
    assert_eq!(g.custom_art.len(), 2);

    assert_eq!(lib.custom_art_clear(keep, ArtKind::Hero).await.unwrap(), Some("mine2.webp".into()));
    let g = &lib.list().await.unwrap()[0];
    assert_eq!(g.hero.as_ref().unwrap().path, "fetched.webp", "reset falls back to fetched art");
}

#[tokio::test]
async fn collections_round_trip() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Steam, &[game("1", "Portal")], false);
    let lib = library(conn, Vec::new());
    let id = lib.create_collection("Co-op".into()).await.unwrap();
    assert!(lib.create_collection("co-op".into()).await.is_err(), "names are case-insensitive unique");
    let game_id = lib.list().await.unwrap()[0].id;
    lib.set_in_collection(id, game_id, true).await.unwrap();
    assert_eq!(lib.list().await.unwrap()[0].collections, vec![id]);
    assert_eq!(lib.collections().await.unwrap()[0].count, 1);
    lib.delete_collection(id).await.unwrap();
    assert!(lib.list().await.unwrap()[0].collections.is_empty());
}

struct FakeStore {
    tier: Tier,
}

#[async_trait::async_trait]
impl AccountConnector for FakeStore {
    fn platform(&self) -> PlatformId {
        PlatformId::Epic
    }
    fn tier(&self) -> Tier {
        self.tier
    }
    async fn link(&self, _: LinkRequest) -> Result<LinkedAccount> {
        Ok(LinkedAccount { account_id: "acc1".into(), display_name: Some("Tester".into()), secret: "refresh-1".into() })
    }
    async fn fetch_owned(&self, _: &str, secret: &str) -> Result<OwnedSync> {
        assert!(secret.starts_with("refresh-"));
        Ok(OwnedSync { games: vec![game("Fortnite", "Fortnite")], new_secret: Some("refresh-2".into()) })
    }
}

#[tokio::test]
async fn unofficial_link_requires_opt_in_and_rotates_secret() {
    let conn = crate::db::open_in_memory().unwrap();
    let lib = library(conn, vec![Arc::new(FakeStore { tier: Tier::Unofficial })]);
    let req = LinkRequest::EpicAuthCode { code: "x".into() };
    assert!(lib.link_account(PlatformId::Epic, req.clone()).await.is_err(), "opt-in required");

    lib.set_setting(&settings::keys::unofficial_enabled(PlatformId::Epic), &true).await.unwrap();
    let report = lib.link_account(PlatformId::Epic, req).await.unwrap();
    assert_eq!(report.owned, 1);
    assert!(report.error.is_none());
    let key = crate::secrets::keys::account(PlatformId::Epic, "acc1");
    assert_eq!(lib.secrets().get(&key).unwrap().as_deref(), Some("refresh-2"), "rotated token saved");

    let accounts = lib.accounts().await.unwrap();
    assert_eq!(accounts[0].owned_count, 1);
    lib.unlink_account(accounts[0].id).await.unwrap();
    assert!(lib.secrets().get(&key).unwrap().is_none());
    assert!(lib.list().await.unwrap().is_empty(), "owned-only games vanish on unlink");
}

#[tokio::test]
async fn tracked_sessions_reconcile_with_platform_totals() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut owned = game("1", "Portal");
    owned.playtime_secs = Some(3600);
    apply(&mut conn, PlatformId::Steam, &[owned], true);
    // Pin the moment Steam's total last changed.
    let t0 = 1_700_000_000;
    conn.execute("UPDATE game_sources SET playtime_reported_at = ?1", [t0]).unwrap();
    let lib = library(conn, Vec::new());
    let sid = lib.list().await.unwrap()[0].sources[0].id;

    // Ended before Steam's last update: already part of the 3600.
    lib.session_close(sid, t0 - 2000, t0 - 100, 600, 0).await.unwrap();
    // Ended after: Steam doesn't know about it yet.
    lib.session_close(sid, t0 + 100, t0 + 500, 300, 60).await.unwrap();
    let s = &lib.list().await.unwrap()[0].sources[0];
    assert_eq!(s.playtime_secs, Some(3900), "platform total + unreported local time only");
    assert_eq!((s.reported_secs, s.tracked_secs, s.sessions), (Some(3600), 900, 2));
    assert_eq!(s.last_played, Some(t0 + 500));

    // Steam catches up (total changes after the session ended): nothing is added twice.
    lib.with_db(move |c| {
        c.execute("UPDATE game_sources SET playtime_secs = 3900, playtime_reported_at = ?1", [t0 + 900])?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(lib.list().await.unwrap()[0].playtime_secs, Some(3900));
}

#[tokio::test]
async fn short_sessions_are_dropped_and_stale_ones_closed() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Steam, &[game("1", "Portal")], false);
    let lib = library(conn, Vec::new());
    let sid = lib.list().await.unwrap()[0].sources[0].id;
    lib.session_open(sid, 100).await.unwrap();
    assert!(!lib.session_close(sid, 100, 110, 10, 0).await.unwrap());
    assert!(lib.sessions(None).await.unwrap().is_empty());

    // App stopped mid-session: the last checkpoint becomes the end.
    lib.session_open(sid, 1000).await.unwrap();
    lib.session_progress(sid, 1000, 1600, 500, 100).await.unwrap();
    assert_eq!(lib.sessions_close_stale().await.unwrap(), 1);
    let s = &lib.sessions(None).await.unwrap()[0];
    assert!(!s.open);
    assert_eq!((s.ended_at, s.active_secs, s.idle_secs), (1600, 500, 100));
    // Untracked games report no playtime rather than zero.
    let g = &lib.list().await.unwrap()[0];
    assert_eq!(g.playtime_secs, Some(500));
}

#[tokio::test]
async fn track_targets_fall_back_to_install_dir() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut a = game("1", "Hades");
    a.install_dir = Some("D:/Games/Hades".into());
    let mut b = game("2", "Broad");
    b.install_dir = Some("D:/Games".into());
    let mut c = game("java", "Minecraft");
    c.install_dir = Some("C:/Users/x/.minecraft".into());
    c.process.jvm_fallback = true;
    apply(&mut conn, PlatformId::Steam, &[a, b], false);
    apply(&mut conn, PlatformId::Minecraft, &[c], false);
    let lib = library(conn, Vec::new());
    let mut targets = lib.track_targets().await.unwrap();
    targets.sort_by_key(|t| t.source_id);
    assert_eq!(targets.len(), 2, "a whole 'Games' folder is too broad to claim");
    assert_eq!(targets[0].hints.dirs, vec![std::path::PathBuf::from("D:/Games/Hades")]);
    assert!(targets[1].hints.dirs.is_empty() && targets[1].hints.jvm_fallback, "explicit hints win");
}

#[tokio::test]
async fn save_prefs_backends_and_sync_state() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut a = game("504230", "Celeste");
    a.install_dir = Some("D:/Games/Celeste".into());
    apply(&mut conn, PlatformId::Steam, &[a], false);
    let lib = library(conn, Vec::new());
    let game_id = lib.list().await.unwrap()[0].id;

    let target = lib.save_target(game_id).await.unwrap().unwrap();
    assert_eq!(target.prefs, SavePrefs::default());
    assert!(target.prefs.auto_sync, "auto sync is on by default");
    assert_eq!(target.sources[0].platform_game_id, "504230");
    assert_eq!(lib.source_game_id(target.sources[0].source_id).await.unwrap(), Some(game_id));

    let prefs =
        SavePrefs { auto_sync: false, custom_paths: vec!["D:/Saves".into()], manifest_name: Some("Celeste".into()) };
    lib.save_prefs_set(game_id, prefs.clone()).await.unwrap();
    assert_eq!(lib.save_target(game_id).await.unwrap().unwrap().prefs, prefs);

    assert!(lib.save_base(game_id).await.unwrap().is_none());
    lib.save_base_set(game_id, "1".into(), "abc".into()).await.unwrap();
    lib.save_base_set(game_id, "2".into(), "def".into()).await.unwrap();
    assert_eq!(lib.save_base(game_id).await.unwrap().unwrap().tree_hash, "def");

    let id =
        lib.save_backend_insert("NAS".into(), "{}".into(), Some("saves:secret:x".into()), None, false).await.unwrap();
    lib.save_backend_report(id, Some("offline".into())).await.unwrap();
    let rows = lib.save_backends().await.unwrap();
    assert_eq!((rows.len(), rows[0].last_error.as_deref()), (1, Some("offline")));
    lib.save_backend_report(id, None).await.unwrap();
    assert!(lib.save_backend(id).await.unwrap().unwrap().last_error.is_none());
    let removed = lib.save_backend_delete(id).await.unwrap().unwrap();
    assert_eq!(removed.secret_ref.as_deref(), Some("saves:secret:x"));
    assert!(lib.save_backends().await.unwrap().is_empty());
}

#[tokio::test]
async fn online_update_checks_flag_newer_versions() {
    use crate::{UpdateCheck, UpdateFeed, UpdateState, UpdateStatus};
    let mut conn = crate::db::open_in_memory().unwrap();
    let open = LaunchSpec::Uri { uri: "test://open".into() };
    let with_version = |installed: &str| {
        let mut g = game("hsr", "Honkai: Star Rail");
        g.update_check = Some(UpdateCheck {
            installed_version: installed.into(),
            feed: UpdateFeed::Hoyoplay { url: "https://example.test/branches".into(), biz: "hkrpg_global".into() },
            open: Some(open.clone()),
        });
        g
    };
    apply(&mut conn, PlatformId::Hoyoplay, &[with_version("4.7.0")], false);
    let lib = library(conn, vec![]);
    let checks = lib.update_checks().await.unwrap();
    assert_eq!(checks.len(), 1);
    let id = checks[0].0;
    assert_eq!(lib.list().await.unwrap()[0].sources[0].update, None, "nothing known online yet");

    assert!(lib.set_latest_versions(vec![(id, "4.8.0".into())]).await.unwrap());
    assert!(!lib.set_latest_versions(vec![(id, "4.8.0".into())]).await.unwrap(), "unchanged");
    let update = lib.list().await.unwrap()[0].sources[0].update.clone().unwrap();
    assert_eq!(update.status, UpdateStatus::Available);
    assert_eq!(update.version.as_deref(), Some("4.8.0"));
    assert_eq!(update.open, Some(open.clone()));

    // A download the launcher reports locally wins over the online result.
    let mut downloading = with_version("4.7.0");
    downloading.update = Some(UpdateState::new(UpdateStatus::Downloading));
    lib.with_db(move |c| {
        apply(c, PlatformId::Hoyoplay, &[downloading], false);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(lib.list().await.unwrap()[0].sources[0].update.as_ref().unwrap().status, UpdateStatus::Downloading);

    // Once patched, the same online version is no longer an update.
    let patched = with_version("4.8.0");
    lib.with_db(move |c| {
        apply(c, PlatformId::Hoyoplay, &[patched], false);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(lib.list().await.unwrap()[0].sources[0].update, None);
}

#[tokio::test]
async fn direct_start_follows_the_setting_and_the_copy() {
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut g = game("1", "Hades");
    g.direct = Some(LaunchSpec::exec("game.exe", ["-x"]));
    apply(&mut conn, PlatformId::Gog, &[g, game("2", "Needs its launcher")], false);
    let lib = library(conn, vec![]);
    // Only an executable takes extra arguments, which shows what would run.
    let direct = || async {
        let g = lib.list().await.unwrap().into_iter().find(|g| g.title == "Hades").unwrap();
        (g.sources[0].can_direct, g.sources[0].accepts_args)
    };
    assert_eq!(direct().await, (true, true), "on by default");
    lib.set_setting(setting_keys::LAUNCH_DIRECT, &false).await.unwrap();
    assert_eq!(direct().await, (true, false));
    let id = lib.list().await.unwrap().iter().find(|g| g.title == "Hades").unwrap().sources[0].id;
    lib.set_launch_via(id, Some(true)).await.unwrap();
    assert_eq!(direct().await, (true, true), "the copy's own choice wins");
    lib.set_launch_via(id, None).await.unwrap();
    assert_eq!(direct().await, (true, false));
    assert!(lib.set_launch_via(999, None).await.is_err());
}

#[test]
fn a_new_id_keeps_the_old_row() {
    let mut conn = crate::db::open_in_memory().unwrap();
    apply(&mut conn, PlatformId::Itch, &[game("cave-1", "Celeste Classic")], false);
    conn.execute("UPDATE game_sources SET extra_args_json = '[\"-a\"]'", []).unwrap();
    let mut renamed = game("game:1", "Celeste Classic");
    renamed.former_id = Some("cave-1".into());
    for _ in 0..2 {
        apply(&mut conn, PlatformId::Itch, std::slice::from_ref(&renamed), false);
        apply(&mut conn, PlatformId::Itch, &[game("game:1", "Celeste Classic"), game("game:2", "Owned")], true);
    }
    let views = load_views(&conn).unwrap();
    assert_eq!(views.len(), 2);
    let s = &views.iter().find(|g| g.title == "Celeste Classic").unwrap().sources[0];
    assert_eq!((s.platform_game_id.as_str(), s.installed, s.owned), ("game:1", true, true));
    assert_eq!(s.extra_args, ["-a"]);
}

#[tokio::test]
async fn polled_progress_updates_running_downloads() {
    use crate::{UpdateState, UpdateStatus};
    let mut conn = crate::db::open_in_memory().unwrap();
    let mut g = game("1", "Hades");
    g.install_dir = Some("C:/Games/Hades".into());
    g.update = Some(UpdateState::new(UpdateStatus::Downloading));
    apply(&mut conn, PlatformId::Steam, &[g, game("2", "Idle")], false);
    let lib = library(conn, vec![]);
    let running = lib.downloading().await.unwrap();
    assert_eq!(running.len(), 1);
    let id = running[0].0;
    let state = UpdateState { downloaded: Some(5), total: Some(10), ..UpdateState::new(UpdateStatus::Downloading) };
    assert!(lib.set_update_state(id, Some(state.clone())).await.unwrap());
    assert!(!lib.set_update_state(id, Some(state)).await.unwrap(), "unchanged");
    assert!(lib.set_update_state(id, None).await.unwrap());
    assert!(lib.downloading().await.unwrap().is_empty());
}
