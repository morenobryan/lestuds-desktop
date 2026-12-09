//! One memory scenario per process, so each reading is isolated from the allocator's leftovers.
//!
//!     cargo run --release -p lestuds-desktop --example mem_probe -- <seeded-home> <scenario>
//!
//! Scenarios: base, threads12, tokio4, sqlite:<cache_kb>, store-open, store-scan, core-idle,
//! core-library, core-reader. Prints `scenario footprint_kb rss_kb threads` for the process.
//! `core-*` run the real `AppCore`; give them a copy of the seeded home, they write to it.

#![allow(
    clippy::pedantic,
    clippy::nursery,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stdout
)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use lestuds_core::ItemState;
use lestuds_desktop::app::AppCore;
use lestuds_store::Store;
use serde_json::{json, Value};

fn run(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn report(scenario: &str) {
    let pid = std::process::id().to_string();
    let rss: u64 = run("ps", &["-o", "rss=", "-p", &pid])
        .trim()
        .parse()
        .unwrap_or(0);
    let threads = run("ps", &["-M", "-p", &pid])
        .lines()
        .count()
        .saturating_sub(1);
    let mut footprint = String::new();
    for line in run("footprint", &["-p", &pid, "--noCategories"]).lines() {
        if let Some(rest) = line.trim().strip_prefix("phys_footprint:") {
            footprint = rest.trim().to_owned();
        }
    }
    println!("{scenario:<22} footprint {footprint:<10} rss {rss:>7} KB  threads {threads}");
    // PROBE_HOLD=<seconds> keeps the process alive so `heap <pid>` / `vmmap <pid>` can inspect it.
    if let Some(secs) = std::env::var("PROBE_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        println!("pid {pid} held for {secs} s");
        std::thread::sleep(Duration::from_secs(secs));
    }
}

fn wait_for(rx: &mpsc::Receiver<String>, mut accept: impl FnMut(&Value) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        if let Ok(json) = rx.recv_timeout(left) {
            let value: Value = serde_json::from_str(&json).unwrap();
            if accept(&value) {
                return;
            }
        }
    }
    panic!("state never reached");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let home = PathBuf::from(args.next().expect("home"));
    let scenario = args.next().expect("scenario");
    let db = home.join("lestuds.db");
    match scenario.as_str() {
        "base" => {}
        "threads12" => {
            for _ in 0..12 {
                std::thread::spawn(|| std::thread::sleep(Duration::from_secs(30)));
            }
        }
        "tokio4" => {
            for _ in 0..4 {
                std::thread::spawn(|| {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_time()
                        .build()
                        .unwrap();
                    std::thread::sleep(Duration::from_secs(30));
                    drop(runtime);
                });
            }
        }
        s if s.starts_with("sqlite:") => {
            // Five raw connections (writer + 4 readers), each with this cache size, each
            // reading every item row and a slice of the article bodies, as the app's readers do.
            let kb: i64 = s["sqlite:".len()..].parse().unwrap();
            let conns: Vec<_> = (0..5)
                .map(|_| {
                    let conn = rusqlite::Connection::open(&db).unwrap();
                    if kb > 0 {
                        conn.pragma_update(None, "cache_size", -kb).unwrap();
                    }
                    conn
                })
                .collect();
            for conn in &conns {
                let mut stmt = conn
                    .prepare("SELECT * FROM items ORDER BY updated_at DESC")
                    .unwrap();
                let n = stmt
                    .query_map([], |row| row.get::<_, String>(0))
                    .unwrap()
                    .count();
                assert!(n > 0);
                let mut stmt = conn.prepare("SELECT html, text FROM item_content").unwrap();
                let bytes: usize = stmt
                    .query_map([], |row| {
                        Ok(row.get::<_, String>(0)?.len() + row.get::<_, String>(1)?.len())
                    })
                    .unwrap()
                    .map(Result::unwrap)
                    .sum();
                assert!(bytes > 0);
            }
            let size: i64 = conns[0]
                .query_row("PRAGMA cache_size", [], |r| r.get(0))
                .unwrap();
            println!("(cache_size pragma reads {size})");
        }
        "store-open" | "store-scan" => {
            let mut store = Store::open_existing(&db).unwrap();
            store.migrate().unwrap();
            if scenario == "store-scan" {
                for _ in 0..8 {
                    for state in [
                        ItemState::Done,
                        ItemState::Queued,
                        ItemState::Reading,
                        ItemState::Inbox,
                    ] {
                        let _ = store.list_all_in_state(state).unwrap();
                    }
                    let _ = store.search("harbor", 20).unwrap();
                }
            }
            report(&scenario);
            return;
        }
        "core-idle" | "core-library" | "core-reader" => {
            let (tx, rx) = mpsc::channel();
            let core = AppCore::start(
                Some(home.clone()),
                None,
                Box::new(move |json| {
                    let _ = tx.send(json);
                }),
            );
            wait_for(&rx, |v| v["state"]["view"] == "bench");
            std::thread::sleep(Duration::from_millis(1500));
            if scenario != "core-idle" {
                core.send_json(json!({"type": "navigate", "view": "library"}).to_string());
                wait_for(&rx, |v| v["state"]["view"] == "library");
            }
            if scenario == "core-reader" {
                let id = {
                    let store = Store::open_existing(&db).unwrap();
                    let page = store.list_all_in_state(ItemState::Queued).unwrap();
                    let mut best = None;
                    for item in page {
                        if let Some(content) = store.get_content(item.id).unwrap() {
                            if content.html.len() > 100_000 {
                                best = Some(item.id);
                                break;
                            }
                        }
                    }
                    best.expect("a long article")
                };
                core.send_json(json!({"type": "openLibraryItem", "id": id}).to_string());
                wait_for(&rx, |v| {
                    v["state"]["view"] == "reader" && v["state"]["reader"]["blocks"].is_array()
                });
            }
            std::thread::sleep(Duration::from_millis(800));
            report(&scenario);
            core.stop();
            return;
        }
        "loop-reader" | "loop-library" | "loop-triage" => {
            // CPU profile: drive one kind of interaction flat out for ~7 s while `sample`
            // (a macOS tool) records this process.
            let (tx, rx) = mpsc::channel();
            let core = AppCore::start(
                Some(home.clone()),
                None,
                Box::new(move |json| {
                    let _ = tx.send(json);
                }),
            );
            wait_for(&rx, |v| v["state"]["view"] == "bench");
            let (long, inbox, lane_names) = {
                let store = Store::open_existing(&db).unwrap();
                let mut long = Vec::new();
                for item in store.list_all_in_state(ItemState::Queued).unwrap() {
                    if item.title.starts_with("Long read") {
                        long.push(item.id);
                    }
                }
                let inbox: Vec<_> = store
                    .list_all_in_state(ItemState::Inbox)
                    .unwrap()
                    .into_iter()
                    .map(|i| i.id)
                    .collect();
                let lanes: Vec<_> = store
                    .list_sections()
                    .unwrap()
                    .into_iter()
                    .map(|s| s.name)
                    .collect();
                (long, inbox, lanes)
            };
            core.send_json(json!({"type": "navigate", "view": "library"}).to_string());
            wait_for(&rx, |v| v["state"]["view"] == "library");
            let out = format!("{}/sample-{scenario}.txt", home.display());
            let pid = std::process::id().to_string();
            let sampler = std::thread::spawn(move || {
                run("sample", &[&pid, "6", "-mayDie", "-file", &out]);
            });
            std::thread::sleep(Duration::from_millis(300));
            let end = std::time::Instant::now() + Duration::from_secs(7);
            let mut round = 0_usize;
            while std::time::Instant::now() < end {
                match scenario.as_str() {
                    "loop-reader" => {
                        let id = long[round % long.len()];
                        core.send_json(json!({"type": "openLibraryItem", "id": id}).to_string());
                        wait_for(&rx, |v| {
                            v["state"]["view"] == "reader"
                                && v["state"]["reader"]["blocks"].is_array()
                        });
                        core.send_json(json!({"type": "closeReader"}).to_string());
                        wait_for(&rx, |v| v["state"]["view"] != "reader");
                    }
                    "loop-library" => {
                        let status = ["done", "all", "active"][round % 3];
                        core.send_json(
                            json!({"type": "setLibraryStatus", "status": status}).to_string(),
                        );
                        wait_for(&rx, |v| v["state"]["view"] == "library");
                        for _ in 0..5 {
                            core.send_json(json!({"type": "key", "key": "j"}).to_string());
                            wait_for(&rx, |v| v["state"]["view"] == "library");
                        }
                    }
                    _ => {
                        if let Some(id) = inbox.get(round) {
                            core.send_json(
                                json!({"type": "navigate", "view": "inbox"}).to_string(),
                            );
                            wait_for(&rx, |v| v["state"]["view"] == "inbox");
                            let lane = &lane_names[round % lane_names.len()];
                            core.send_json(
                                json!({"type": "triageItem", "id": id, "section": lane})
                                    .to_string(),
                            );
                            std::thread::sleep(Duration::from_millis(60));
                        }
                    }
                }
                round += 1;
            }
            sampler.join().unwrap();
            println!("{scenario}: {round} rounds in 7 s");
            core.stop();
            return;
        }
        other => panic!("unknown scenario {other}"),
    }
    std::thread::sleep(Duration::from_millis(500));
    report(&scenario);
}
