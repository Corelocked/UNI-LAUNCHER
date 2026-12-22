//! M4 acceptance: a save survives a wipe-and-restore round trip across two
//! backends — a local folder and a WebDAV server (an encrypted repository),
//! including "another PC" opening the encrypted repository by passphrase.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ugl_saves::backend::{LocalFolder, WebDav};
use ugl_saves::manifest::FileRule;
use ugl_saves::resolve::{ResolveInput, resolve};
use ugl_saves::snapshot::{self, Reason, SnapshotMeta};
use ugl_saves::{CloudStorageProvider, ManifestGame, Repo, Store};

fn temp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().subsec_nanos();
    let d = std::env::temp_dir().join(format!("ugl-rt-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// An in-memory WebDAV server on a random local port.
async fn webdav_server() -> url::Url {
    let dav = dav_server::DavHandler::builder()
        .filesystem(dav_server::memfs::MemFs::new())
        .locksystem(dav_server::fakels::FakeLs::new())
        .build_handler();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let dav = dav.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| {
                    let dav = dav.clone();
                    async move { Ok::<_, std::convert::Infallible>(dav.handle(req).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    url::Url::parse(&format!("http://{addr}/dav/")).unwrap()
}

fn game() -> ManifestGame {
    let mut files = BTreeMap::new();
    files.insert("<base>/Saves/*.sav".to_string(), FileRule::default());
    files.insert("<base>/Profiles".to_string(), FileRule::default());
    ManifestGame { name: "Round Trip Quest".into(), files, install_dirs: vec![] }
}

fn write_saves(install: &Path) {
    std::fs::create_dir_all(install.join("Saves")).unwrap();
    std::fs::create_dir_all(install.join("Profiles").join("Player 1")).unwrap();
    std::fs::write(install.join("Saves").join("slot1.sav"), b"level 7, 3 hearts").unwrap();
    std::fs::write(install.join("Saves").join("slot2.sav"), vec![0xAB; 300_000]).unwrap();
    std::fs::write(install.join("Profiles").join("Player 1").join("progress.json"), br#"{"boss":"defeated"}"#).unwrap();
    // not a save: must not be backed up
    std::fs::write(install.join("game.exe"), b"MZ").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn save_survives_wipe_and_restore_across_two_backends() {
    let install = temp("install");
    write_saves(&install);
    let input = ResolveInput {
        install_dir: Some(install.clone()),
        store: Store::Steam,
        steam_root: None,
        custom_paths: vec![],
    };
    let manifest_game = game();

    // ---- back up ----
    let set = resolve(Some(&manifest_game), &input);
    assert_eq!(set.files.len(), 3, "{:?}", set.files);
    let files = set.files.clone();
    let (state, archive) = tokio::task::spawn_blocking(move || snapshot::build(&files)).await.unwrap().unwrap();
    let meta = SnapshotMeta {
        format: snapshot::FORMAT,
        id: snapshot::new_id(time::OffsetDateTime::now_utc()),
        game: manifest_game.name.clone(),
        created_at: time::OffsetDateTime::now_utc().unix_timestamp(),
        machine: ugl_saves::machine_name(),
        reason: Reason::Manual,
        tree_hash: state.tree_hash.clone(),
        files: state.files.clone(),
        size: state.size,
        archive_size: archive.len() as u64,
    };

    let folder: Arc<dyn CloudStorageProvider> = Arc::new(LocalFolder::new(temp("folder-backend")));
    let dav_url = webdav_server().await;
    let dav: Arc<dyn CloudStorageProvider> =
        Arc::new(WebDav::new(reqwest::Client::new(), dav_url.clone(), "player".into(), "app-password".into()));

    let now = meta.created_at;
    let (folder_repo, no_key) = Repo::init(Arc::clone(&folder), None, now).await.unwrap();
    assert!(no_key.is_none());
    let (dav_repo, key) = Repo::init(Arc::clone(&dav), Some("correct horse battery staple"), now).await.unwrap();
    assert!(key.is_some() && dav_repo.encrypted());

    for repo in [&folder_repo, &dav_repo] {
        repo.put(&manifest_game.name, &meta, archive.clone()).await.unwrap();
        let listed = repo.list(&manifest_game.name).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].tree_hash, state.tree_hash);
    }

    // The encrypted repository reveals neither game names nor contents.
    let objects = dav.list("ugl-saves/").await.unwrap();
    assert!(objects.iter().all(|o| !o.key.to_lowercase().contains("round")), "{objects:?}");
    let sealed_meta = objects.iter().find(|o| o.key.ends_with(".json") && o.key.contains("/games/")).unwrap();
    let raw = dav.get(&sealed_meta.key).await.unwrap().unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("slot1"));

    // A second PC: probe, refuse a wrong passphrase, unlock with the right one.
    let info = Repo::probe(dav.as_ref()).await.unwrap().unwrap();
    assert!(info.encrypted());
    assert!(Repo::unlock(&info, "wrong").await.is_err());
    let other_pc_key = Repo::unlock(&info, "correct horse battery staple").await.unwrap();
    let other_pc = Repo::open(Arc::clone(&dav), &info, Some(other_pc_key)).unwrap();
    assert!(Repo::open(Arc::clone(&dav), &info, None).is_err());

    // ---- wipe and restore, from each backend ----
    for (name, repo) in [("WebDAV (other PC)", &other_pc), ("local folder", &folder_repo)] {
        std::fs::remove_dir_all(install.join("Saves")).unwrap();
        std::fs::remove_dir_all(install.join("Profiles")).unwrap();
        assert!(resolve(Some(&manifest_game), &input).files.is_empty(), "wiped");

        let latest = repo.latest(&manifest_game.name).await.unwrap().expect("a snapshot");
        let (meta, archive) = repo.fetch(&manifest_game.name, &latest.id).await.unwrap();
        let roots = input.roots();
        let report = snapshot::restore(&archive, &meta, |p| roots.locate(p)).unwrap();
        assert_eq!(report.files, 3, "{name}");
        assert!(report.skipped.is_empty());

        let restored = resolve(Some(&manifest_game), &input);
        let rescanned = snapshot::scan(&restored.files).unwrap();
        assert_eq!(rescanned.tree_hash, state.tree_hash, "{name}: restored saves differ");
        assert_eq!(std::fs::read(install.join("Saves/slot1.sav")).unwrap(), b"level 7, 3 hearts");
    }

    // ---- retention ----
    for i in 0..3 {
        let mut m = meta.clone();
        m.id = snapshot::new_id(time::OffsetDateTime::now_utc() + time::Duration::seconds(i + 1));
        dav_repo.put(&manifest_game.name, &m, archive.clone()).await.unwrap();
    }
    assert_eq!(dav_repo.list(&manifest_game.name).await.unwrap().len(), 4);
    assert_eq!(dav_repo.prune(&manifest_game.name, 2).await.unwrap(), 2);
    let left = dav_repo.list(&manifest_game.name).await.unwrap();
    assert_eq!(left.len(), 2);
    assert!(left[0].id > left[1].id, "newest first");
    let archives = dav.list("ugl-saves/games/").await.unwrap().into_iter().filter(|o| o.key.ends_with(".tzst")).count();
    assert_eq!(archives, 2, "pruned archives are deleted too");

    let _ = std::fs::remove_dir_all(install);
}

/// The S3 backend against a real S3 implementation with signature checking.
#[tokio::test(flavor = "multi_thread")]
async fn s3_backend_roundtrip_with_signature_verification() {
    let root = temp("s3-root");
    std::fs::create_dir_all(root.join("saves-bucket")).unwrap();
    let service = {
        let mut b = s3s::service::S3ServiceBuilder::new(s3s_fs::FileSystem::new(&root).unwrap());
        b.set_auth(s3s::auth::SimpleAuth::from_single("AKIDTEST", "s3cr3t/key+value"));
        b.build()
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let service = service.clone();
            tokio::spawn(async move {
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                    .await;
            });
        }
    });

    let config = ugl_saves::BackendConfig::S3 {
        endpoint: format!("http://{addr}"),
        region: "us-east-1".into(),
        bucket: "saves-bucket".into(),
        prefix: "my pc/".into(),
        access_key_id: "AKIDTEST".into(),
        path_style: true,
    };
    let s3 = ugl_saves::backend::connect(&config, Some("s3cr3t/key+value".into()), reqwest::Client::new()).unwrap();
    let (repo, _) = Repo::init(Arc::clone(&s3), None, 0).await.unwrap();
    assert!(Repo::probe(s3.as_ref()).await.unwrap().is_some());

    let install = temp("s3-install");
    write_saves(&install);
    let input = ResolveInput {
        install_dir: Some(install.clone()),
        store: Store::Other,
        steam_root: None,
        custom_paths: vec![],
    };
    let set = resolve(Some(&game()), &input);
    let (state, archive) = snapshot::build(&set.files).unwrap();
    let meta = SnapshotMeta {
        format: snapshot::FORMAT,
        id: snapshot::new_id(time::OffsetDateTime::now_utc()),
        game: "Round Trip Quest".into(),
        created_at: 0,
        machine: "pc".into(),
        reason: Reason::Auto,
        tree_hash: state.tree_hash.clone(),
        files: state.files.clone(),
        size: state.size,
        archive_size: archive.len() as u64,
    };
    repo.put("Round Trip Quest", &meta, archive).await.unwrap();
    let objects = s3.list("ugl-saves/").await.unwrap();
    assert_eq!(objects.len(), 3, "{objects:?}");

    std::fs::remove_dir_all(install.join("Saves")).unwrap();
    let (meta, archive) = repo.fetch("Round Trip Quest", &meta.id).await.unwrap();
    let roots = input.roots();
    snapshot::restore(&archive, &meta, |p| roots.locate(p)).unwrap();
    assert_eq!(snapshot::scan(&resolve(Some(&game()), &input).files).unwrap().tree_hash, state.tree_hash);

    repo.delete("Round Trip Quest", &meta.id).await.unwrap();
    assert!(repo.list("Round Trip Quest").await.unwrap().is_empty());
    assert!(s3.get("ugl-saves/missing.json").await.unwrap().is_none());

    // A wrong secret is rejected by the server.
    let bad = ugl_saves::backend::connect(&config, Some("wrong".into()), reqwest::Client::new()).unwrap();
    assert!(bad.get("ugl-saves/repo.json").await.is_err());
    let _ = std::fs::remove_dir_all(install);
}
