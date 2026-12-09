//! Build a large throwaway home for measuring the app.
//!
//!     cargo run --release -p lestuds-desktop --example seed_home -- <dir> [port]
//!     LESTUDS_HOME=<dir> just app

#![allow(clippy::print_stderr)]

#[path = "../tests/perf_support/seed.rs"]
mod seed;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next() else {
        eprintln!("usage: seed_home <dir> [port]");
        std::process::exit(2);
    };
    let port = args.next().and_then(|p| p.parse().ok()).unwrap_or(18765);
    let started = std::time::Instant::now();
    let seeded = seed::seed_home(std::path::Path::new(&dir), seed::Scale::FULL, port);
    eprintln!(
        "seeded {dir} in {:?}: inbox {}, queued {}, reading {}, done {}, {} lanes, {} long articles, {} KB of article html (port {port})",
        started.elapsed(),
        seeded.inbox.len(),
        seeded.queued.len(),
        seeded.reading.len(),
        seeded.done.len(),
        seeded.lanes.len(),
        seeded.long_articles.len(),
        seeded.content_bytes / 1024,
    );
}
