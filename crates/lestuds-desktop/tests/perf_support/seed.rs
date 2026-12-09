//! Seeds a throwaway lestuds home at realistic scale for the performance work.
//!
//! Shared by `tests/perf_budget.rs` and `examples/seed_home.rs` (via `#[path]`), so both
//! see the same library: 3,000 items (inbox 300, queued 800, reading 50, done 1,850), eight
//! lanes, and 200 items with stored article content of varying size. Everything goes through
//! the public `lestuds-store` API, so it stays fast (a few seconds in release).

#![allow(
    dead_code,
    clippy::pedantic,
    clippy::nursery,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_precision_loss
)]

use std::fmt::Write as _;
use std::path::Path;

use lestuds_core::{
    ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, Section, SectionId, SectionKind,
};
use lestuds_store::config::Config;
use lestuds_store::{Content, Store};
use time::{Duration, OffsetDateTime};

/// How big a home to build.
#[derive(Debug, Clone, Copy)]
pub struct Scale {
    pub inbox: usize,
    pub queued: usize,
    pub reading: usize,
    pub done: usize,
    /// How many inbox items still wait for extraction (they make the app fetch their URLs).
    pub inbox_pending: usize,
    pub lanes: usize,
    /// Items with stored content, of every size class.
    pub with_content: usize,
    /// How many of those are long articles (about 500 blocks).
    pub long_articles: usize,
}

impl Scale {
    /// The scale Bryan asked for.
    pub const FULL: Self = Self {
        inbox: 300,
        queued: 800,
        reading: 50,
        done: 1850,
        inbox_pending: 0,
        lanes: 8,
        with_content: 200,
        long_articles: 40,
    };

    /// A small home for the non-ignored smoke test.
    pub const SMALL: Self = Self {
        inbox: 10,
        queued: 20,
        reading: 3,
        done: 30,
        inbox_pending: 0,
        lanes: 3,
        with_content: 6,
        long_articles: 2,
    };
}

/// What the harness needs to know about the seeded home.
#[derive(Debug, Clone)]
pub struct Seeded {
    pub lanes: Vec<(SectionId, String)>,
    pub inbox: Vec<ItemId>,
    pub queued: Vec<ItemId>,
    pub reading: Vec<ItemId>,
    pub done: Vec<ItemId>,
    /// Long articles (about 500 blocks), all queued, `(id, title)`.
    pub long_articles: Vec<(ItemId, String)>,
    /// Bytes of stored HTML across every content row.
    pub content_bytes: usize,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next()).unwrap() % n
    }
}

const STEMS: &[&str] = &[
    "harbor", "lantern", "ledger", "meadow", "quartz", "willow", "copper", "signal", "garden",
    "puzzle", "anchor", "bridge", "candle", "domain", "engine", "forest", "glacier", "hollow",
    "island", "jungle", "kettle", "lattice", "marble", "number", "orchid", "pillar", "rocket",
    "saddle", "timber", "uplift", "vessel", "winter", "yellow", "zenith", "bundle", "cipher",
    "dagger", "ember", "fabric", "gadget",
];

fn word(rng: &mut Rng) -> String {
    let stem = STEMS[rng.below(STEMS.len())];
    match rng.below(4) {
        0 => stem.to_owned(),
        1 => format!("{stem}s"),
        2 => format!("{stem}{}", rng.below(300)),
        _ => format!("{stem}ing"),
    }
}

fn sentence(rng: &mut Rng, words: usize) -> String {
    let mut out = String::new();
    for index in 0..words {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&word(rng));
    }
    out.push('.');
    out
}

/// An article of `blocks` blocks: headings, paragraphs with inline markup, lists, a quote and
/// code, roughly what readability leaves behind.
fn article(rng: &mut Rng, blocks: usize) -> Content {
    let mut html = String::new();
    let mut text = String::new();
    let mut words = 0_u32;
    for block in 0..blocks {
        match block % 12 {
            0 => {
                let line = sentence(rng, 6);
                write!(html, "<h2>{line}</h2>").unwrap();
                text.push_str(&line);
                words += 6;
            }
            5 => {
                html.push_str("<ul>");
                for _ in 0..4 {
                    let line = sentence(rng, 8);
                    write!(html, "<li>{line}</li>").unwrap();
                    text.push_str(&line);
                    words += 8;
                }
                html.push_str("</ul>");
            }
            8 => {
                let line = sentence(rng, 25);
                write!(html, "<blockquote><p>{line}</p></blockquote>").unwrap();
                text.push_str(&line);
                words += 25;
            }
            10 => {
                let line = format!("let value_{} = compute({});", rng.below(99), rng.below(99));
                write!(
                    html,
                    "<pre><code class=\"language-rust\">{line}</code></pre>"
                )
                .unwrap();
                text.push_str(&line);
                words += 4;
            }
            _ => {
                let a = sentence(rng, 18);
                let b = sentence(rng, 22);
                let c = sentence(rng, 12);
                write!(
                    html,
                    "<p>{a} <em>{b}</em> <a href=\"https://example.test/{}\">{c}</a></p>",
                    rng.below(1000)
                )
                .unwrap();
                text.push_str(&a);
                text.push(' ');
                text.push_str(&b);
                text.push(' ');
                text.push_str(&c);
                words += 52;
            }
        }
        text.push('\n');
    }
    Content {
        html,
        text,
        word_count: words,
    }
}

fn medium_for(rng: &mut Rng) -> Medium {
    match rng.below(10) {
        0 => Medium::Video,
        1 => Medium::Paper,
        2 => Medium::Book,
        3 => Medium::Podcast,
        _ => Medium::Article,
    }
}

struct Builder<'a> {
    store: &'a Store,
    rng: Rng,
    lanes: Vec<(SectionId, String)>,
    now: OffsetDateTime,
    total: usize,
    serial: usize,
    content_left: usize,
    long_left: usize,
    pending_left: usize,
    seeded: Seeded,
}

impl Builder<'_> {
    fn add(&mut self, state: ItemState) {
        self.serial += 1;
        let serial = self.serial;
        let lane = self.lanes[serial % self.lanes.len()].0;
        let medium = if state == ItemState::Inbox {
            Medium::Article
        } else {
            medium_for(&mut self.rng)
        };
        let title = format!(
            "{} {} {} {serial}",
            word(&mut self.rng),
            word(&mut self.rng),
            word(&mut self.rng)
        );
        let url = matches!(medium, Medium::Article | Medium::Paper | Medium::Video)
            .then(|| format!("https://example.test/{serial}/{}", self.rng.below(100_000)));
        let mut item = Item::new(
            ItemId::new(),
            NewItem {
                url,
                title,
                medium,
                section_id: (state != ItemState::Inbox).then_some(lane),
                est_minutes: Some([5, 10, 15, 20, 30, 45, 60][self.rng.below(7)]),
            },
            self.now - Duration::minutes(i64::try_from(self.total.saturating_sub(serial)).unwrap()),
        )
        .unwrap();
        item.state = state;
        item.priority = 1.0 + serial as f64;
        item.byline = Some("A. Writer".to_owned());
        item.site = Some("example.test".to_owned());
        let wants_content = medium == Medium::Article
            && state != ItemState::Inbox
            && self.content_left > 0
            && serial.is_multiple_of(5);
        item.extraction_status = if state == ItemState::Inbox && self.pending_left > 0 {
            self.pending_left -= 1;
            ExtractionStatus::Pending
        } else {
            ExtractionStatus::Ok
        };
        match state {
            ItemState::Reading => {
                item.started_at = Some(item.added_at);
                item.progress = 0.3;
            }
            ItemState::Done => {
                item.progress = 1.0;
                item.finished_at = Some(item.added_at + Duration::hours(1));
            }
            _ => {}
        }
        let long = wants_content && state == ItemState::Queued && self.long_left > 0;
        let content = if long {
            self.long_left -= 1;
            Some(article(&mut self.rng, 500))
        } else if wants_content {
            let blocks = if self.rng.below(2) == 0 {
                60
            } else {
                8 + self.rng.below(30)
            };
            Some(article(&mut self.rng, blocks))
        } else {
            None
        };
        if long {
            // A recognisable title so a driver can find the long articles.
            item.title = format!("Long read {serial} {}", item.title);
        }
        if let Some(content) = &content {
            item.word_count = Some(content.word_count);
        }
        self.store.insert_item(&item).unwrap();
        if let Some(content) = content {
            self.seeded.content_bytes += content.html.len();
            self.store.put_content(item.id, &content).unwrap();
            self.content_left -= 1;
            if long {
                self.seeded
                    .long_articles
                    .push((item.id, item.title.clone()));
            }
        }
        match state {
            ItemState::Inbox => self.seeded.inbox.push(item.id),
            ItemState::Queued => self.seeded.queued.push(item.id),
            ItemState::Reading => self.seeded.reading.push(item.id),
            _ => self.seeded.done.push(item.id),
        }
    }
}

/// Build the home at `home` (config port `port`, 0 for an ephemeral one). Returns the ids.
///
/// # Panics
///
/// Panics on any store failure; this is test tooling.
pub fn seed_home(home: &Path, scale: Scale, port: u16) -> Seeded {
    std::fs::create_dir_all(home).unwrap();
    let mut config = Config::load(home).unwrap();
    config.port = port;
    config.save(home).unwrap();

    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();

    let names = [
        "Rust", "Systems", "Design", "Writing", "Math", "History", "Health", "Misc", "Extra",
    ];
    let mut lanes = Vec::new();
    for index in 0..scale.lanes {
        let lane = Section {
            id: SectionId::new(),
            name: names[index % names.len()].to_owned(),
            kind: SectionKind::Evergreen,
            position: i32::try_from(index).unwrap(),
            is_focus: index == 0,
            colour: None,
        };
        store.insert_section(&lane).unwrap();
        lanes.push((lane.id, lane.name));
    }

    let mut builder = Builder {
        store: &store,
        rng: Rng(0x01e5_70d5),
        lanes: lanes.clone(),
        now: OffsetDateTime::now_utc(),
        total: scale.inbox + scale.queued + scale.reading + scale.done,
        serial: 0,
        content_left: scale.with_content,
        long_left: scale.long_articles,
        pending_left: scale.inbox_pending,
        seeded: Seeded {
            lanes,
            inbox: Vec::new(),
            queued: Vec::new(),
            reading: Vec::new(),
            done: Vec::new(),
            long_articles: Vec::new(),
            content_bytes: 0,
        },
    };
    for (state, count) in [
        (ItemState::Reading, scale.reading),
        (ItemState::Queued, scale.queued),
        (ItemState::Done, scale.done),
        (ItemState::Inbox, scale.inbox),
    ] {
        for _ in 0..count {
            builder.add(state);
        }
    }
    builder.seeded
}
