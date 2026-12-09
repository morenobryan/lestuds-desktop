//! Interaction latency and memory on a realistically large home.
//!
//! Ignored by default so `just gate` stays fast. Run it in release mode:
//!
//! ```text
//! cargo test --release -p lestuds-desktop --test perf_budget -- --ignored --nocapture
//! ```
//!
//! It seeds a throwaway home (3,000 items, 8 lanes, 200 items with stored content), starts the
//! real `AppCore` through its public `start_with` / `send_json` path with a sink that timestamps
//! each push, and times every interaction from `send_json` to the first push that reflects it.
//! It also reports p50/p95/max, the push payload size, the number of pushes the interaction
//! caused and when the last one landed (`settle`), plus process memory at several stages.
//!
//! Environment:
//! - `LESTUDS_PERF_ENFORCE=1` fails the run when any interaction's p95 exceeds 200 ms.
//! - `LESTUDS_PERF_DUMP=<dir>` writes the largest real pushes there, for the Swift decode test.
//! - `LESTUDS_PERF_HOME=<dir>` runs against an already seeded home instead of seeding a temp one.

#![allow(
    clippy::pedantic,
    clippy::nursery,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::print_stdout,
    clippy::print_stderr
)]

#[path = "perf_support/seed.rs"]
mod seed;
mod support;

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lestuds_desktop::app::{AppCore, AppDeps};
use lestuds_desktop::calendar::CalendarAccess;
use lestuds_desktop::SystemBackupClock;
use serde_json::{json, Value};
use support::FakeCalendar;

// ---------------------------------------------------------------------------------------------
// Process memory
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct Mem {
    rss_kb: u64,
    footprint_kb: u64,
    footprint_peak_kb: u64,
    threads: usize,
}

fn run(cmd: &str, args: &[&str]) -> String {
    Process::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Parse sizes like `12 MB`, `1234 KB`, `3.5 GB`, `812 B` from `footprint` into KB.
fn size_kb(text: &str) -> u64 {
    let mut parts = text.split_whitespace();
    let number: f64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0.0);
    let factor = match parts.next().unwrap_or("B") {
        "GB" => 1024.0 * 1024.0,
        "MB" => 1024.0,
        "KB" => 1.0,
        _ => 1.0 / 1024.0,
    };
    (number * factor) as u64
}

fn mem_of(pid: u32) -> Mem {
    let pid_text = pid.to_string();
    let rss_kb = run("ps", &["-o", "rss=", "-p", &pid_text])
        .trim()
        .parse()
        .unwrap_or(0);
    let threads = run("ps", &["-M", "-p", &pid_text])
        .lines()
        .count()
        .saturating_sub(1);
    let mut footprint_kb = 0;
    let mut footprint_peak_kb = 0;
    for line in run("footprint", &["-p", &pid_text, "--noCategories"]).lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("phys_footprint:") {
            footprint_kb = size_kb(rest.trim());
        } else if let Some(rest) = line.strip_prefix("phys_footprint_peak:") {
            footprint_peak_kb = size_kb(rest.trim());
        }
    }
    Mem {
        rss_kb,
        footprint_kb,
        footprint_peak_kb,
        threads,
    }
}

/// The big categories from `footprint`, so a stage's memory can be told apart (malloc, stacks,
/// mapped files, page tables).
fn print_categories(label: &str) {
    println!("FOOTPRINT categories, {label}:");
    let out = run("footprint", &["-p", &std::process::id().to_string()]);
    for line in out.lines().skip(3).take(14) {
        println!("    {line}");
    }
}

fn mem_now() -> Mem {
    mem_of(std::process::id())
}

fn mb(kb: u64) -> String {
    format!("{:.1} MB", kb as f64 / 1024.0)
}

fn print_mem(label: &str, m: Mem) {
    println!(
        "MEM {label:<44} rss {:>9}  footprint {:>9} (peak {:>9})  threads {}",
        mb(m.rss_kb),
        mb(m.footprint_kb),
        mb(m.footprint_peak_kb),
        m.threads
    );
}

// ---------------------------------------------------------------------------------------------
// The rig
// ---------------------------------------------------------------------------------------------

struct Pushed {
    at: Instant,
    json: String,
}

struct Rig {
    core: Option<AppCore>,
    rx: Receiver<Pushed>,
    /// The most recent frame seen, fully decoded.
    last: Value,
    /// Rows the core leaves out when it knows we hold them, per list: what the Swift store
    /// keeps. Library, Inbox and Bench only.
    held: std::collections::HashMap<&'static str, Value>,
    results: Vec<(String, Vec<Sample>)>,
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    latency: Duration,
    settle: Duration,
    bytes: usize,
    pushes: usize,
}

fn deps(home: &Path) -> AppDeps {
    AppDeps {
        home: home.to_path_buf(),
        calendar: Arc::new(FakeCalendar::new(CalendarAccess::Unavailable)),
        backup_clock: Arc::new(SystemBackupClock),
        opener: Arc::new(|_| Ok(())),
    }
}

fn start_core(home: &Path) -> (AppCore, Receiver<Pushed>, Instant) {
    let (sender, rx) = mpsc::channel();
    let home = home.to_path_buf();
    let started = Instant::now();
    let core = AppCore::start_with(
        move || Ok(deps(&home)),
        Box::new(move |json| {
            let _ = sender.send(Pushed {
                at: Instant::now(),
                json,
            });
        }),
    );
    (core, rx, started)
}

impl Rig {
    fn new(home: &Path) -> Self {
        let (core, rx, _) = start_core(home);
        let mut rig = Self {
            core: Some(core),
            rx,
            last: Value::Null,
            held: std::collections::HashMap::new(),
            results: Vec::new(),
        };
        rig.quiesce(Duration::from_millis(600));
        rig
    }

    /// What the Swift store does: remember pushed rows per list, fill omitted ones, then lay the
    /// cursor over them.
    fn fill_rows(&mut self, frame: &mut Value) {
        for (screen, field) in [("library", "rows"), ("inbox", "rows"), ("bench", "board")] {
            let list = &mut frame["state"][screen];
            if list.is_null() {
                continue;
            }
            let key = list["rowsKey"].as_str().unwrap_or("").to_owned();
            if key.is_empty() {
                self.held.remove(screen);
            } else if list[field].as_array().is_some_and(|r| !r.is_empty()) {
                self.held.insert(screen, list[field].clone());
            } else if let Some(rows) = self.held.get(screen) {
                list[field] = rows.clone();
            }
            let cursor = list["selectedId"]
                .as_str()
                .or_else(|| list["cursorId"].as_str())
                .map(str::to_owned);
            if let (Some(cursor), Some(rows)) = (cursor, list[field].as_array_mut()) {
                for row in rows {
                    if row["id"] == cursor.as_str() {
                        row["selected"] = true.into();
                    }
                }
            }
        }
    }

    /// `LESTUDS_PERF_TRACE=1`: one line per push during a measured interaction, with the
    /// top-level parts of the frame that differ from the previous one.
    fn trace(&self, name: &str, t0: Instant, push: &Pushed) {
        let now: Value = serde_json::from_str(&push.json).unwrap_or(Value::Null);
        let changed: Vec<&str> = now["state"]
            .as_object()
            .map(|map| {
                map.iter()
                    .filter(|(key, value)| self.last["state"].get(key.as_str()) != Some(*value))
                    .map(|(key, _)| key.as_str())
                    .collect()
            })
            .unwrap_or_default();
        println!(
            "TRACE {name}: +{:.1} ms {} B coalesce={} changed {changed:?}",
            push.at.duration_since(t0).as_secs_f64() * 1000.0,
            push.json.len(),
            now["coalesce"],
        );
    }

    fn core(&self) -> &AppCore {
        self.core.as_ref().unwrap()
    }

    /// Absorb pushes until none arrives for `quiet`.
    fn quiesce(&mut self, quiet: Duration) {
        loop {
            match self.rx.recv_timeout(quiet) {
                Ok(p) => self.absorb(&p.json),
                Err(RecvTimeoutError::Timeout) => return,
                Err(RecvTimeoutError::Disconnected) => panic!("push channel closed"),
            }
        }
    }

    fn absorb(&mut self, json: &str) {
        let mut value: Value = serde_json::from_str(json).expect("push is JSON");
        self.fill_rows(&mut value);
        self.last = value;
    }

    fn send(&self, command: &Value) {
        self.core().send_json(command.to_string());
    }

    /// Send `commands`, wait for the first push satisfying `accept`, then let the follow-up
    /// pushes land. Returns the sample, or `None` on a 5 s timeout.
    fn measure(
        &mut self,
        name: &str,
        commands: &[Value],
        accept: impl Fn(&Value, &Value) -> bool,
    ) -> Option<Sample> {
        self.quiesce(Duration::from_millis(150));
        let before = self.last.clone();
        let t0 = Instant::now();
        for command in commands {
            self.send(command);
        }
        let deadline = t0 + Duration::from_secs(5);
        let mut hit: Option<(Duration, usize)> = None;
        let mut pushes = 0;
        let mut last_at = t0;
        loop {
            let wait = if hit.is_some() {
                Duration::from_millis(150)
            } else {
                match deadline.checked_duration_since(Instant::now()) {
                    Some(left) => left,
                    None => break,
                }
            };
            match self.rx.recv_timeout(wait) {
                Ok(p) => {
                    pushes += 1;
                    last_at = p.at;
                    if std::env::var_os("LESTUDS_PERF_TRACE").is_some() {
                        self.trace(name, t0, &p);
                    }
                    self.absorb(&p.json);
                    if hit.is_none() && accept(&self.last, &before) {
                        hit = Some((p.at.duration_since(t0), p.json.len()));
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => panic!("push channel closed"),
            }
        }
        let Some((latency, bytes)) = hit else {
            println!("WARN {name}: no matching push within 5 s");
            return None;
        };
        let sample = Sample {
            latency,
            settle: last_at.duration_since(t0),
            bytes,
            pushes,
        };
        match self.results.iter_mut().find(|(n, _)| n == name) {
            Some((_, v)) => v.push(sample),
            None => self.results.push((name.to_owned(), vec![sample])),
        }
        Some(sample)
    }

    fn navigate(&mut self, name: &str, view: &str) -> Option<Sample> {
        let target = view.to_owned();
        self.measure(
            name,
            &[json!({"type": "navigate", "view": view})],
            move |now, _| ready_view(now, &target),
        )
    }

    fn quiet_navigate(&mut self, view: &str) {
        let target = view.to_owned();
        self.send(&json!({"type": "navigate", "view": view}));
        self.wait_for(move |now| ready_view(now, &target));
    }

    /// Absorb pushes until `accept` holds (not recorded as a sample).
    fn wait_for(&mut self, accept: impl Fn(&Value) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !accept(&self.last) {
            let left = deadline
                .checked_duration_since(Instant::now())
                .expect("state never reached");
            if let Ok(p) = self.rx.recv_timeout(left) {
                self.absorb(&p.json);
            }
        }
        self.quiesce(Duration::from_millis(150));
    }

    fn stop(mut self) {
        if let Some(core) = self.core.take() {
            core.stop();
        }
    }
}

fn s<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    let mut at = value;
    for key in path {
        at = &at[*key];
    }
    at
}

fn rows<'a>(state: &'a Value, screen: &str, key: &str) -> &'a [Value] {
    state["state"][screen][key]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
}

fn ready_view(now: &Value, view: &str) -> bool {
    let state = &now["state"];
    if state["view"] != view {
        return false;
    }
    match view {
        "bench" => !rows(now, "bench", "board").is_empty(),
        "inbox" => !rows(now, "inbox", "rows").is_empty(),
        "library" => !rows(now, "library", "rows").is_empty(),
        "settings" => !state["settings"].is_null(),
        "review" => !state["review"].is_null(),
        _ => true,
    }
}

fn selected(now: &Value, screen: &str) -> Option<String> {
    rows(now, screen, "rows")
        .iter()
        .find(|row| row["selected"] == true)
        .and_then(|row| row["id"].as_str())
        .map(str::to_owned)
}

fn ids(now: &Value, screen: &str, key: &str) -> Vec<String> {
    rows(now, screen, key)
        .iter()
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .collect()
}

fn key(name: &str) -> Value {
    json!({"type": "key", "key": name})
}

// ---------------------------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------------------------

fn percentile(sorted: &[Duration], q: f64) -> Duration {
    let index = ((sorted.len() as f64 - 1.0) * q).round() as usize;
    sorted[index]
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

struct Row {
    name: String,
    n: usize,
    p50: f64,
    p95: f64,
    max: f64,
    settle_max: f64,
    bytes: usize,
    bytes_max: usize,
    pushes: f64,
}

fn summarise(results: &[(String, Vec<Sample>)]) -> Vec<Row> {
    results
        .iter()
        .map(|(name, samples)| {
            let mut latencies: Vec<Duration> = samples.iter().map(|s| s.latency).collect();
            latencies.sort();
            Row {
                name: name.clone(),
                n: samples.len(),
                p50: ms(percentile(&latencies, 0.5)),
                p95: ms(percentile(&latencies, 0.95)),
                max: ms(*latencies.last().unwrap()),
                settle_max: samples.iter().map(|s| ms(s.settle)).fold(0.0, f64::max),
                bytes: {
                    let mut sizes: Vec<usize> = samples.iter().map(|s| s.bytes).collect();
                    sizes.sort_unstable();
                    sizes[sizes.len() / 2]
                },
                bytes_max: samples.iter().map(|s| s.bytes).max().unwrap_or(0),
                pushes: samples.iter().map(|s| s.pushes as f64).sum::<f64>() / samples.len() as f64,
            }
        })
        .collect()
}

fn print_table(rows: &[Row]) {
    println!(
        "\n{:<38} {:>3} {:>8} {:>8} {:>8} {:>9} {:>10} {:>10} {:>7}",
        "interaction",
        "n",
        "p50 ms",
        "p95 ms",
        "max ms",
        "settle ms",
        "bytes p50",
        "bytes max",
        "pushes"
    );
    for row in rows {
        let flag = if row.p95 > 150.0 {
            "  <-- over 150 ms"
        } else {
            ""
        };
        println!(
            "{:<38} {:>3} {:>8.1} {:>8.1} {:>8.1} {:>9.1} {:>10} {:>10} {:>7.1}{flag}",
            row.name,
            row.n,
            row.p50,
            row.p95,
            row.max,
            row.settle_max,
            row.bytes,
            row.bytes_max,
            row.pushes
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Seeding
// ---------------------------------------------------------------------------------------------

struct Home {
    dir: PathBuf,
    seeded: Option<seed::Seeded>,
    _temp: Option<tempfile::TempDir>,
}

fn seeded_home(mut scale: seed::Scale) -> Home {
    if let Some(n) = std::env::var("LESTUDS_PERF_PENDING")
        .ok()
        .and_then(|n| n.parse().ok())
    {
        scale.inbox_pending = n;
    }
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("home");
    let started = Instant::now();
    // Port 0: the hosted API binds an ephemeral port so the installed app is never disturbed.
    let seeded = seed::seed_home(&dir, scale, 0);
    println!(
        "seeded {} items, {} lanes, {} KB of article html in {:?}",
        seeded.inbox.len() + seeded.queued.len() + seeded.reading.len() + seeded.done.len(),
        seeded.lanes.len(),
        seeded.content_bytes / 1024,
        started.elapsed()
    );
    Home {
        dir,
        seeded: Some(seeded),
        _temp: Some(temp),
    }
}

fn dump(name: &str, json: &str) {
    if let Ok(dir) = std::env::var("LESTUDS_PERF_DUMP") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Path::new(&dir).join(format!("{name}.json")), json).unwrap();
    }
}

// ---------------------------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------------------------

/// Cheap enough for the gate: the seeder works and the core starts on the small home.
#[test]
fn seeded_small_home_opens() {
    let home = seeded_home(seed::Scale::SMALL);
    let mut rig = Rig::new(&home.dir);
    rig.quiet_navigate("library");
    assert!(!rows(&rig.last, "library", "rows").is_empty());
    rig.stop();
}

#[test]
#[ignore = "performance measurement; run with --release --ignored --nocapture"]
fn interactions_stay_under_budget() {
    let home = seeded_home(seed::Scale::FULL);
    let seeded = home.seeded.clone().unwrap();
    let lane_names: Vec<String> = seeded.lanes.iter().map(|(_, n)| n.clone()).collect();
    print_mem("test process before the core", mem_now());

    // --- app start -> first frame -----------------------------------------------------------
    let mut start_rows: Vec<(String, Vec<Sample>)> = vec![
        ("start -> first frame".to_owned(), Vec::new()),
        ("start -> bench rows".to_owned(), Vec::new()),
    ];
    for rep in 0..5 {
        let (core, rx, t0) = start_core(&home.dir);
        let mut first = None;
        let mut full = None;
        let mut pushes = 0;
        let mut bytes = (0, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        while full.is_none() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let Ok(p) = rx.recv_timeout(left) else { break };
            pushes += 1;
            let value: Value = serde_json::from_str(&p.json).unwrap();
            if first.is_none() {
                first = Some(p.at - t0);
                bytes.0 = p.json.len();
            }
            if !rows(&value, "bench", "board").is_empty() {
                full = Some(p.at - t0);
                bytes.1 = p.json.len();
            }
        }
        if rep == 0 {
            println!("(first start also runs the daily backup of the seeded home)");
        }
        let mk = |latency: Option<Duration>, bytes: usize| {
            latency.map(|latency| Sample {
                latency,
                settle: latency,
                bytes,
                pushes,
            })
        };
        if let Some(sample) = mk(first, bytes.0) {
            start_rows[0].1.push(sample);
        }
        if let Some(sample) = mk(full, bytes.1) {
            start_rows[1].1.push(sample);
        }
        std::thread::sleep(Duration::from_millis(700));
        core.stop();
        drop(rx);
    }

    // --- the main session -------------------------------------------------------------------
    let mut rig = Rig::new(&home.dir);
    rig.results.extend(start_rows);
    let idle = mem_now();
    print_mem("idle on the bench (seeded 3,000 items)", idle);
    print_categories("idle on the bench");

    // Tabs, ten laps.
    for _ in 0..10 {
        for (label, view) in [
            ("tab -> Inbox", "inbox"),
            ("tab -> Library", "library"),
            ("tab -> Review", "review"),
            ("tab -> Bench", "bench"),
        ] {
            rig.navigate(label, view);
        }
    }
    let after_tabs = mem_now();
    print_mem("after 10 laps of the four tabs", after_tabs);

    // j/k in the Inbox and Library.
    for (screen, view, label) in [
        ("inbox", "inbox", "inbox j/k selection"),
        ("library", "library", "library j/k selection"),
    ] {
        rig.quiet_navigate(view);
        for step in 0..20 {
            let name = if step < 10 { "j" } else { "k" };
            let screen = screen.to_owned();
            rig.measure(label, &[key(name)], move |now, before| {
                selected(now, &screen) != selected(before, &screen)
            });
        }
        if screen == "library" {
            dump("library", &rig_last_json(&rig));
        }
    }

    // Library filters.
    rig.quiet_navigate("library");
    let first_lane = seeded.lanes[0].0.to_string();
    for _ in 0..4 {
        for status in ["done", "all", "active"] {
            rig.measure(
                "library filter: status",
                &[json!({"type": "setLibraryStatus", "status": status})],
                |now, before| {
                    s(now, &["state", "library", "countLine"])
                        != s(before, &["state", "library", "countLine"])
                },
            );
        }
    }
    for _ in 0..4 {
        rig.measure(
            "library filter: lane",
            &[json!({"type": "setLibraryLane", "section": first_lane})],
            |now, before| {
                s(now, &["state", "library", "countLine"])
                    != s(before, &["state", "library", "countLine"])
            },
        );
        rig.measure(
            "library filter: lane",
            &[json!({"type": "setLibraryLane", "section": null})],
            |now, before| {
                s(now, &["state", "library", "countLine"])
                    != s(before, &["state", "library", "countLine"])
            },
        );
    }
    rig.measure(
        "library filter: status (all, 2,700 rows)",
        &[json!({"type": "setLibraryStatus", "status": "all"})],
        |now, before| {
            s(now, &["state", "library", "countLine"])
                != s(before, &["state", "library", "countLine"])
        },
    );
    dump("library-all", &rig_last_json(&rig));
    rig.measure(
        "library filter: status (active)",
        &[json!({"type": "setLibraryStatus", "status": "active"})],
        |now, before| {
            s(now, &["state", "library", "countLine"])
                != s(before, &["state", "library", "countLine"])
        },
    );

    // Detail on a non-article.
    rig.quiet_navigate("library");
    let non_articles: Vec<String> = rows(&rig.last, "library", "rows")
        .iter()
        .filter(|row| row["medium"] != "article")
        .filter_map(|row| row["id"].as_str().map(str::to_owned))
        .take(5)
        .collect();
    for id in &non_articles {
        rig.measure(
            "open detail (non-article)",
            &[json!({"type": "openLibraryItem", "id": id})],
            |now, _| now["state"]["view"] == "detail" && !now["state"]["detail"].is_null(),
        );
        rig.measure(
            "close detail",
            &[json!({"type": "detailBack"})],
            |now, _| now["state"]["view"] != "detail",
        );
    }

    // Settings.
    for _ in 0..5 {
        rig.navigate("open settings", "settings");
        rig.navigate("leave settings -> Bench", "bench");
    }

    // Search palette: a 6-character query, typed one character at a time.
    rig.quiet_navigate("bench");
    for query in ["harbor", "ledger", "meadow", "quartz", "willow"] {
        rig.measure(
            "search: open palette",
            &[json!({"type": "toggleSearch"})],
            |now, _| !now["state"]["palette"].is_null(),
        );
        let mut typed = String::new();
        for ch in query.chars() {
            typed.push(ch);
            let want = typed.clone();
            let want2 = typed.clone();
            rig.measure(
                "search: char -> echo",
                &[json!({"type": "setText", "field": {"type": "search"}, "text": typed})],
                move |now, _| now["state"]["palette"]["query"]["text"] == want.as_str(),
            );
            rig.wait_for(move |now| {
                now["state"]["palette"]["query"]["text"] == want2.as_str()
                    && now["state"]["palette"]["phase"] != "searching"
            });
        }
        // Results latency proper: change the last character and wait for the rows.
        let mut variant = query.to_owned();
        variant.pop();
        variant.push('s');
        let want = variant.clone();
        rig.measure(
            "search: last char -> results (incl. 120 ms debounce)",
            &[json!({"type": "setText", "field": {"type": "search"}, "text": variant})],
            move |now, _| {
                now["state"]["palette"]["query"]["text"] == want.as_str()
                    && matches!(
                        now["state"]["palette"]["phase"].as_str(),
                        Some("results" | "noMatches")
                    )
            },
        );
        if query == "harbor" {
            dump("palette", &rig_last_json(&rig));
        }
        rig.measure(
            "search: close palette",
            &[json!({"type": "searchClose"})],
            |now, _| now["state"]["palette"].is_null(),
        );
    }
    let after_browsing = mem_now();
    print_mem("after browsing (all of the above)", after_browsing);

    // Reader: open each of ten long articles in a row.
    rig.quiet_navigate("library");
    let long: Vec<(String, String)> = seeded
        .long_articles
        .iter()
        .map(|(id, title)| (id.to_string(), title.clone()))
        .collect();
    let mut after_articles = Vec::new();
    for (round, chunk) in long.chunks(10).take(3).enumerate() {
        for (index, (id, _)) in chunk.iter().enumerate() {
            let want = id.clone();
            let sample = rig.measure(
                "open long reader (500 blocks)",
                &[json!({"type": "openLibraryItem", "id": id})],
                move |now, _| {
                    now["state"]["view"] == "reader"
                        && now["state"]["reader"]["id"] == want.as_str()
                        && now["state"]["reader"]["blocks"]
                            .as_array()
                            .is_some_and(|b| b.len() > 100)
                },
            );
            if round == 0 && index == 0 {
                if let Some(sample) = sample {
                    println!("first long article push: {} bytes", sample.bytes);
                }
                dump("reader", &rig_last_json(&rig));
            }
            if index == 0 {
                // Scroll progress updates, twenty of them.
                for step in 1..=20 {
                    let fraction = f64::from(step) * 0.04;
                    rig.measure(
                        "reader scroll progress update",
                        &[json!({"type": "readerScrolled", "fraction": fraction})],
                        move |now, _| {
                            (now["state"]["reader"]["progress"].as_f64().unwrap_or(-1.0) - fraction)
                                .abs()
                                < 0.02
                        },
                    );
                }
            }
            rig.measure(
                "close reader",
                &[json!({"type": "closeReader"})],
                |now, _| now["state"]["view"] != "reader",
            );
        }
        let m = mem_now();
        print_mem(
            &format!("after {} long articles in a row", (round + 1) * 10),
            m,
        );
        after_articles.push(m);
    }

    // Bench: reorder, complete, snooze.
    rig.quiet_navigate("bench");
    // Reordering needs a single lane chosen.
    rig.send(&json!({"type": "setLane", "section": seeded.lanes[0].0.to_string()}));
    rig.wait_for(|now| now["state"]["bench"]["allLanesChosen"] == false);
    for _ in 0..5 {
        let board = rows(&rig.last, "bench", "board").to_vec();
        let Some(row) = board.iter().find(|row| row["canReorder"] == true) else {
            println!("WARN no reorderable bench row");
            break;
        };
        let id = row["id"].as_str().unwrap().to_owned();
        for (dir, label) in [("down", "bench move down"), ("up", "bench move up")] {
            rig.measure(
                label,
                &[json!({"type": "moveItem", "id": id, "direction": dir})],
                |now, before| now["state"] != before["state"],
            );
        }
    }
    rig.send(&json!({"type": "setLane", "section": null}));
    rig.wait_for(|now| now["state"]["bench"]["allLanesChosen"] == true);
    for _ in 0..5 {
        let Some(id) = ids(&rig.last, "bench", "board").first().cloned() else {
            break;
        };
        rig.measure(
            "bench complete",
            &[json!({"type": "completeItem", "id": id})],
            |now, _| !ids(now, "bench", "board").contains(&id),
        );
    }
    for _ in 0..5 {
        let Some(id) = ids(&rig.last, "bench", "board").first().cloned() else {
            break;
        };
        rig.measure(
            "bench snooze",
            &[json!({"type": "snoozeItem", "id": id})],
            |now, _| !ids(now, "bench", "board").contains(&id),
        );
    }
    dump("bench", &rig_last_json(&rig));

    // Inbox triage.
    rig.quiet_navigate("inbox");
    dump("inbox", &rig_last_json(&rig));
    for (index, id) in seeded.inbox.iter().take(10).enumerate() {
        let id = id.to_string();
        rig.measure(
            "triage inbox item (+ refresh)",
            &[json!({"type": "triageItem", "id": id, "section": lane_names[index % lane_names.len()]})],
            |now, _| !ids(now, "inbox", "rows").contains(&id),
        );
    }

    print_categories("after 30 long articles");
    // Final numbers.
    let rows = summarise(&rig.results);
    print_table(&rows);
    println!();
    print_mem("idle on the bench", idle);
    print_mem("after tab laps", after_tabs);
    print_mem("after browsing", after_browsing);
    for (i, m) in after_articles.iter().enumerate() {
        print_mem(&format!("after {} long articles", (i + 1) * 10), *m);
    }
    rig.stop();

    if std::env::var("LESTUDS_PERF_ENFORCE").is_ok() {
        let over: Vec<_> = rows
            .iter()
            .filter(|r| r.p95 > 200.0)
            .map(|r| &r.name)
            .collect();
        assert!(over.is_empty(), "p95 over 200 ms: {over:?}");
    }
}

fn rig_last_json(rig: &Rig) -> String {
    rig.last.to_string()
}

/// Where the resident memory goes: the core on an empty home versus the seeded one, and each
/// suspect on its own. RSS deltas are approximate (the allocator keeps freed pages around), so
/// each stage is a cumulative reading, not a differential.
#[test]
#[ignore = "performance measurement; run with --release --ignored --nocapture"]
fn memory_suspects() {
    use lestuds_store::Store;

    print_mem("A. bare test process", mem_now());

    let empty = tempfile::tempdir().unwrap();
    let empty_home = empty.path().join("home");
    seed::seed_home(
        &empty_home,
        seed::Scale {
            inbox: 0,
            queued: 0,
            reading: 0,
            done: 0,
            inbox_pending: 0,
            lanes: 1,
            with_content: 0,
            long_articles: 0,
        },
        0,
    );
    let (core, rx, _) = start_core(&empty_home);
    let mut rig = Rig {
        core: Some(core),
        rx,
        last: Value::Null,
        held: std::collections::HashMap::new(),
        results: Vec::new(),
    };
    rig.quiesce(Duration::from_millis(800));
    let empty_mem = mem_now();
    print_mem("B. AppCore on an empty home (infrastructure)", empty_mem);
    rig.stop();
    std::thread::sleep(Duration::from_millis(500));
    print_mem("   (after stopping it; what stays resident)", mem_now());

    let home = seeded_home(seed::Scale::FULL);
    let (core, rx, _) = start_core(&home.dir);
    let mut rig = Rig {
        core: Some(core),
        rx,
        last: Value::Null,
        held: std::collections::HashMap::new(),
        results: Vec::new(),
    };
    rig.quiesce(Duration::from_millis(1500));
    let seeded_mem = mem_now();
    print_mem(
        "C. AppCore on the seeded home, idle on the bench",
        seeded_mem,
    );
    println!(
        "   data-dependent: rss +{}",
        mb(seeded_mem.rss_kb.saturating_sub(empty_mem.rss_kb))
    );
    let json_len = rig.last.to_string().len();
    println!("   last bench frame (decoded here) {json_len} bytes of JSON");
    rig.quiet_navigate("library");
    let lib = mem_now();
    print_mem("D. + Library tab (3,000-row frame retained)", lib);
    println!(
        "   library tab costs: rss +{}",
        mb(lib.rss_kb.saturating_sub(seeded_mem.rss_kb))
    );
    rig.stop();
    std::thread::sleep(Duration::from_millis(500));

    // Individual suspects, in this process, on the seeded database.
    let before = mem_now();
    let mut store = Store::open_existing(&home.dir.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let opened = mem_now();
    print_mem("E. Store open (1 writer + 4 readers, idle)", opened);
    println!("   +{}", mb(opened.rss_kb.saturating_sub(before.rss_kb)));
    // Warm every reader's page cache with a scan that touches the whole items table.
    for _ in 0..8 {
        let _ = store
            .list_all_in_state(lestuds_core::ItemState::Done)
            .unwrap();
        let _ = store
            .list_all_in_state(lestuds_core::ItemState::Queued)
            .unwrap();
    }
    let warmed = mem_now();
    print_mem("F. Store after warming the readers with big scans", warmed);
    println!(
        "   +{} over idle (SQLite page cache; default cache_size is 2 MB per connection x 5)",
        mb(warmed.rss_kb.saturating_sub(opened.rss_kb))
    );
    drop(store);

    // Threads with eager current-thread runtimes, like the four job workers.
    let before = mem_now();
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_time()
                    .build()
                    .unwrap();
                let (lock, cv) = &*gate;
                let mut done = lock.lock().unwrap();
                while !*done {
                    done = cv.wait(done).unwrap();
                }
                drop(runtime);
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let workers = mem_now();
    print_mem(
        "G. 4 threads, each with a current-thread tokio runtime",
        workers,
    );
    println!(
        "   rss +{}",
        mb(workers.rss_kb.saturating_sub(before.rss_kb))
    );
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for handle in handles {
        handle.join().unwrap();
    }
}
