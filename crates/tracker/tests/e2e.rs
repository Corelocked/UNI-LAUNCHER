//! Real-process check: a copy of PING.EXE in a fake game folder stands in for a game.
//! Slow (~45 s), so ignored by default: `cargo test -p ugl-tracker --test e2e -- --ignored --nocapture`.

#![cfg(windows)]

use std::sync::mpsc;
use std::time::{Duration, Instant};
use ugl_core::ProcessHints;
use ugl_tracker::{TrackTarget, Tracker, TrackerEvent};

#[test]
#[ignore = "spawns a process for ~30 s"]
fn detects_a_running_game_and_its_exit() {
    let dir = std::env::temp_dir().join("ugl-tracker-e2e").join("Fake Game");
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("FakeGame.exe");
    std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();

    let (tx, rx) = mpsc::channel();
    let tracker = Tracker::spawn(move |e| tx.send((Instant::now(), e)).unwrap()).unwrap();
    tracker.set_targets(vec![TrackTarget {
        source_id: 42,
        hints: ProcessHints { dirs: vec![dir.clone()], ..Default::default() },
    }]);
    tracker.expect_launch();

    let t0 = Instant::now();
    let mut child = std::process::Command::new(&exe)
        .args(["-n", "31", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();

    let (at, started) = rx.recv_timeout(Duration::from_secs(30)).expect("Started event");
    println!("{:>5.1}s  {started:?}", (at - t0).as_secs_f32());
    assert!(matches!(started, TrackerEvent::Started { source_id: 42, .. }));

    child.wait().unwrap();
    let exited = Instant::now();
    loop {
        let (at, e) = rx.recv_timeout(Duration::from_secs(40)).expect("Ended event");
        println!("{:>5.1}s  {e:?}", (at - t0).as_secs_f32());
        if let TrackerEvent::Ended { source_id, started_at, ended_at, active_secs, idle_secs } = e {
            assert_eq!(source_id, 42);
            let wall = ended_at - started_at;
            assert!((25..=40).contains(&wall), "session length {wall}s");
            assert_eq!(active_secs + idle_secs, wall);
            println!("ended {:.1}s after exit", exited.elapsed().as_secs_f32());
            break;
        }
    }
    drop(tracker);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
