//! The whole update against a local HTTP server and a made-up game.

use super::*;
use crate::api::compare;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const CHUNK: usize = 1000;

/// A file made of fixed-size chunks named after their content.
fn file(name: &str, data: &[u8]) -> File {
    let chunks = data
        .chunks(CHUNK)
        .enumerate()
        .map(|(i, c)| Chunk {
            id: md5_hex(c),
            md5: md5_hex(c),
            offset: (i * CHUNK) as u64,
            compressed_size: zstd::bulk::compress(c, 3).unwrap().len() as u64,
            size: c.len() as u64,
        })
        .collect();
    File { name: name.into(), size: data.len() as u64, md5: md5_hex(data), chunks }
}

fn noise(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u32).wrapping_mul(2_654_435_761).rotate_left(seed.into()) as u8 ^ seed).collect()
}

struct Server {
    url: Arc<(String, String)>,
    chunks: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    hits: Arc<AtomicUsize>,
}

/// Serves `/<chunk id>`; anything else is a 404.
async fn serve(files: &[&[u8]]) -> Server {
    let chunks: HashMap<_, _> =
        files.iter().flat_map(|d| d.chunks(CHUNK)).map(|c| (md5_hex(c), zstd::bulk::compress(c, 3).unwrap())).collect();
    let (chunks, hits) = (Arc::new(Mutex::new(chunks)), Arc::new(AtomicUsize::new(0)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Arc::new((format!("http://{}", listener.local_addr().unwrap()), String::new()));
    let (store, count) = (Arc::clone(&chunks), Arc::clone(&hits));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (store, count) = (Arc::clone(&store), Arc::clone(&count));
            tokio::spawn(async move {
                let mut buf = vec![0; 4096];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                let id = request.split(['/', ' ']).nth(2).unwrap_or_default().to_string();
                count.fetch_add(1, Ordering::SeqCst);
                let body = store.lock().unwrap().get(&id).cloned();
                let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
                let body = body.unwrap_or_default();
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
            });
        }
    });
    Server { url, chunks, hits }
}

struct World {
    dir: tempfile::TempDir,
    server: Server,
    plan: Plan,
    changed: Vec<u8>,
    added: Vec<u8>,
}

/// 1.0 → 1.1: one file keeps most chunks, one is new, one is dropped, one is
/// untouched, and the player's own file must survive.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (same, before, added) = (noise(1, 2500), noise(2, 5000), noise(3, 3300));
    let mut changed = before.clone();
    changed[1500] ^= 0xff;
    changed.extend(noise(4, 700));
    fs::create_dir_all(root.join("Data")).unwrap();
    fs::write(root.join("Game.exe"), &same).unwrap();
    fs::write(root.join("Data/changed.pak"), &before).unwrap();
    fs::write(root.join("Data/dropped.pak"), b"old").unwrap();
    fs::write(root.join("Data/player.sav"), b"mine").unwrap();
    fs::write(root.join("config.ini"), "[General]\r\nchannel=1\r\ngame_version=1.0\r\ncps=x\r\n").unwrap();

    let server = serve(&[&changed, &added]).await;
    let old = vec![
        file("Game.exe", &same),
        file("Data/changed.pak", &before),
        file("Data/dropped.pak", b"old"),
        file("Data/seen.usm", b"v1"),
    ];
    let new = vec![
        file("Game.exe", &same),
        file("Data/Changed.pak", &changed),
        file("Data/New/added.pak", &added),
        file("Data/empty", b""),
        // Already deleted by the game itself: must stay gone.
        file("Data/seen.usm", b"v2"),
    ];
    let plan = compare(root, vec![(old, new, Arc::clone(&server.url))], "1.0".into(), "1.1".into()).unwrap();
    World { dir, server, plan, changed, added }
}

fn assert_updated(w: &World) {
    let root = w.dir.path();
    assert_eq!(fs::read(root.join("Data/changed.pak")).unwrap(), w.changed);
    assert_eq!(fs::read(root.join("Data/New/added.pak")).unwrap(), w.added);
    assert_eq!(fs::read(root.join("Data/empty")).unwrap(), b"");
    assert_eq!(fs::read(root.join("Data/player.sav")).unwrap(), b"mine");
    assert!(!root.join("Data/dropped.pak").exists());
    assert!(!root.join("Data/seen.usm").exists());
    assert!(!staging(root).exists());
    let config = fs::read_to_string(root.join("config.ini")).unwrap();
    assert_eq!(config, "[General]\r\nchannel=1\r\ngame_version=1.1\r\ncps=x\r\n");
}

/// The app runs downloads as background tasks.
#[allow(dead_code)]
fn downloads_can_be_spawned(http: reqwest::Client, dir: PathBuf, plan: Arc<Plan>, progress: Arc<Progress>) {
    drop(tokio::spawn(async move { download(&http, &dir, &plan, &progress).await }));
}

#[tokio::test(flavor = "multi_thread")]
async fn updates_reusing_installed_chunks() {
    let w = world().await;
    let root = w.dir.path();
    assert_eq!((w.plan.file_count(), w.plan.delete_count()), (3, 1));
    let progress = Progress::default();
    download(&reqwest::Client::new(), root, &w.plan, &progress).await.unwrap();
    // changed.pak: 1 altered + 1 appended chunk; added.pak: 4. Nothing else.
    assert_eq!(w.server.hits.load(Ordering::SeqCst), 6);
    assert_eq!(progress.bytes(), (w.plan.download_bytes, w.plan.download_bytes));
    assert!(root.join("Data/dropped.pak").exists(), "downloading leaves the game alone");

    assert_eq!(install(root, Some(&w.plan)).unwrap(), "1.1");
    assert_updated(&w);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_modified_installed_file_is_downloaded_instead() {
    let w = world().await;
    let root = w.dir.path();
    // Same size, different content: only reading it can tell.
    fs::write(root.join("Data/changed.pak"), noise(9, 5000)).unwrap();
    let progress = Progress::default();
    download(&reqwest::Client::new(), root, &w.plan, &progress).await.unwrap();
    assert!(progress.bytes().1 > w.plan.download_bytes);
    install(root, Some(&w.plan)).unwrap();
    assert_updated(&w);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_and_resuming_keeps_finished_work() {
    let w = world().await;
    let (root, http) = (w.dir.path(), reqwest::Client::new());
    let stopped = Progress::default();
    stopped.stop();
    assert_eq!(download(&http, root, &w.plan, &stopped).await, Err(Error::Stopped));
    assert!(install(root, Some(&w.plan)).is_err(), "nothing is installed until all of it is there");
    assert!(root.join("Data/dropped.pak").exists());

    download(&http, root, &w.plan, &Progress::default()).await.unwrap();
    let hits = w.server.hits.load(Ordering::SeqCst);
    let again = Progress::default();
    download(&http, root, &w.plan, &again).await.unwrap();
    assert_eq!(w.server.hits.load(Ordering::SeqCst), hits, "nothing is downloaded twice");
    assert_eq!(again.bytes().0, w.plan.download_bytes);

    // A half-written file keeps its good chunks.
    let (done, part) = (finished(root, "1.1", "Data/New/added.pak"), part(root, "1.1", "Data/New/added.pak"));
    let mut data = fs::read(&done).unwrap();
    data[1200] ^= 1;
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, data).unwrap();
    fs::remove_file(&done).unwrap();
    download(&http, root, &w.plan, &Progress::default()).await.unwrap();
    assert_eq!(w.server.hits.load(Ordering::SeqCst), hits + 1, "only the damaged chunk");
    install(root, Some(&w.plan)).unwrap();
    assert_updated(&w);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_install_finishes_later() {
    let w = world().await;
    let root = w.dir.path();
    download(&reqwest::Client::new(), root, &w.plan, &Progress::default()).await.unwrap();
    // As if the PC lost power after one file had been moved.
    let journal = Journal {
        version: "1.1".into(),
        files: w.plan.files.iter().map(|j| j.file.name.clone()).collect(),
        delete: w.plan.delete.clone(),
    };
    fs::write(staging(root).join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    fs::rename(finished(root, "1.1", "Data/Changed.pak"), root.join("Data/changed.pak")).unwrap();

    assert_eq!(pending_install(root).as_deref(), Some("1.1"));
    assert!(discard(root).is_err(), "a half-installed update can't be thrown away");
    assert_eq!(install(root, None).unwrap(), "1.1");
    assert_updated(&w);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn damaged_downloads_never_reach_the_game() {
    let w = world().await;
    let root = w.dir.path();
    let target = &w.plan.files.iter().find(|j| j.file.name.ends_with("added.pak")).unwrap().file.chunks[0];
    let wrong = zstd::bulk::compress(&noise(7, CHUNK), 3).unwrap();
    w.server.chunks.lock().unwrap().insert(target.id.clone(), wrong.clone());
    assert!(unpack(&wrong, target).is_err());
    let before = fs::read(root.join("Data/changed.pak")).unwrap();
    let (http, progress) = (reqwest::Client::new(), Progress::default());
    // Stop instead of sitting through every retry.
    let (result, ()) = tokio::join!(download(&http, root, &w.plan, &progress), async {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        progress.stop();
    });
    assert_eq!(result, Err(Error::Stopped));
    assert!(!finished(root, "1.1", "Data/New/added.pak").exists());
    assert!(install(root, Some(&w.plan)).is_err());
    assert_eq!(fs::read(root.join("Data/changed.pak")).unwrap(), before);
    discard(root).unwrap();
    assert!(!staging(root).exists());
}

#[test]
fn a_tampered_journal_cannot_leave_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("game");
    fs::create_dir_all(staging(&root)).unwrap();
    let victim = dir.path().join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    let journal = Journal { version: "1.1".into(), files: vec![], delete: vec!["../victim.txt".into()] };
    fs::write(staging(&root).join(JOURNAL), serde_json::to_vec(&journal).unwrap()).unwrap();
    assert!(install(&root, None).is_err());
    assert!(victim.exists());
}
