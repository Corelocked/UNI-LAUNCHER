//! Checks the updater against a real install and the real servers, without
//! changing the game: compares the installed files with HoYoPlay's manifest
//! and plans an update.
//!
//! cargo run -p ugl-updater --example plan -- <game folder> <biz> <pretend installed version>

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, biz, installed] = args.as_slice() else { panic!("usage: plan <game folder> <biz> <installed version>") };
    let host = if biz.ends_with("_cn") {
        "https://hyp-api.mihoyo.com/hyp/hyp-connect/api/getGameBranches?launcher_id=jGHBHlcOq1"
    } else {
        "https://sg-hyp-api.hoyoverse.com/hyp/hyp-connect/api/getGameBranches?launcher_id=VYTpXlbWo8"
    };
    let source = ugl_updater::Source { branches_url: host.into(), biz: biz.clone() };
    let started = std::time::Instant::now();
    match ugl_updater::plan(&reqwest::Client::new(), &source, dir.as_ref(), installed).await {
        Ok(p) => println!(
            "{} -> {}: {} files to write, {} to delete, {:.2} GB to download, {:.2} GB of space ({:?})",
            p.from,
            p.to,
            p.file_count(),
            p.delete_count(),
            p.download_bytes as f64 / 1e9,
            p.disk_bytes as f64 / 1e9,
            started.elapsed()
        ),
        Err(e) => println!("no plan: {e} ({:?})", started.elapsed()),
    }
}
