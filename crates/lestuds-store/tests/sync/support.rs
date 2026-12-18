//! Shared helpers for the sync tests.

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium, Section, UuidGen};
use lestuds_store::sync::{Ack, PendingId, RecordRef, SyncKind, SyncRecord};
use lestuds_store::Store;
use serde_json::{json, Value};
use time::OffsetDateTime;

pub fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

pub fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("timestamp")
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Insert an inbox item with the given URL (or none, for a manual entry).
pub fn inbox_item(store: &Store, url: Option<&str>, title: &str) -> ItemId {
    let item = Item {
        id: ItemId::new(),
        url: url.map(str::to_string),
        title: title.to_string(),
        byline: None,
        site: None,
        medium: if url.is_some() {
            Medium::Article
        } else {
            Medium::Project
        },
        section_id: None,
        est_minutes: Some(5),
        total_minutes: None,
        state: ItemState::Inbox,
        priority: 1.0,
        progress: 0.0,
        position_hint: None,
        total_pages: None,
        snoozed_until: None,
        extraction_status: ExtractionStatus::Pending,
        word_count: None,
        notes: None,
        added_at: now(),
        last_opened_at: None,
        started_at: None,
        finished_at: None,
        updated_at: now(),
    };
    store.insert_item(&item).expect("insert item");
    item.id
}

pub fn lane(store: &Store, name: &str) -> Section {
    store.create_section(name, &UuidGen).expect("create lane")
}

/// File an item into the named lane (creating it when needed).
pub fn file(store: &Store, id: ItemId, lane_name: &str) {
    store
        .triage_item(&id.to_string(), lane_name, Some(5), &UuidGen, now())
        .expect("triage");
}

pub fn pending_ids(store: &Store) -> Vec<PendingId> {
    store.sync_pending_ids().expect("pending ids")
}

/// `(kind, deleted)` of everything pending, sorted.
pub fn pending_kinds(store: &Store) -> Vec<(SyncKind, bool)> {
    let mut v: Vec<_> = pending_ids(store)
        .into_iter()
        .map(|p| (p.kind, p.deleted))
        .collect();
    v.sort();
    v
}

/// Acknowledge every pending record as the server would.
pub fn ack_all(store: &Store) {
    let acks: Vec<Ack> = store
        .sync_pending(Some(500))
        .expect("pending")
        .into_iter()
        .map(|r| Ack {
            kind: r.kind,
            id: r.id,
            modified_at: r.modified_at,
            system_fields: Some("c2Y=".to_string()),
        })
        .collect();
    store.sync_sent(&acks).expect("sent");
}

pub fn key(kind: SyncKind, id: &str) -> RecordRef {
    RecordRef::new(kind, id)
}

pub fn record(kind: SyncKind, id: &str, modified_at: i64, payload: Value) -> SyncRecord {
    SyncRecord {
        kind,
        id: id.to_string(),
        modified_at,
        deleted: false,
        payload: Some(payload),
        system_fields: None,
    }
}

pub fn tombstone(kind: SyncKind, id: &str, modified_at: i64) -> SyncRecord {
    SyncRecord {
        kind,
        id: id.to_string(),
        modified_at,
        deleted: true,
        payload: None,
        system_fields: None,
    }
}

pub fn section_rec(id: &str, at: i64, name: &str) -> SyncRecord {
    record(
        SyncKind::Section,
        id,
        at,
        json!({"name": name, "kind": "evergreen", "position": 0, "is_focus": false,
               "archived_at": null, "colour": null}),
    )
}

pub fn focus_section_rec(id: &str, at: i64, name: &str) -> SyncRecord {
    let mut r = section_rec(id, at, name);
    r.payload.as_mut().unwrap()["is_focus"] = json!(true);
    r
}

pub fn item_json(title: &str, url: Option<&str>, section: Option<&str>) -> Value {
    json!({
        "url": url, "title": title, "byline": null, "site": null,
        "medium": if url.is_some() { "article" } else { "project" },
        "section_id": section, "est_minutes": 5, "total_minutes": null,
        "state": if section.is_some() { "queued" } else { "inbox" },
        "priority": 1.0, "total_pages": null, "snoozed_until": null,
        "extraction_status": "manual", "word_count": null, "notes": null,
        "added_at": "2026-01-01T00:00:00.000000000Z", "started_at": null, "finished_at": null
    })
}

pub fn item_rec(
    id: &str,
    at: i64,
    title: &str,
    url: Option<&str>,
    section: Option<&str>,
) -> SyncRecord {
    record(SyncKind::Item, id, at, item_json(title, url, section))
}

pub fn progress_rec(id: &str, at: i64, progress: f64) -> SyncRecord {
    record(
        SyncKind::Progress,
        id,
        at,
        json!({"progress": progress, "position_hint": "p. 3", "last_opened_at": "2026-01-02T00:00:00.000000000Z"}),
    )
}

pub fn content_rec(id: &str, at: i64, text: &str) -> SyncRecord {
    record(
        SyncKind::Content,
        id,
        at,
        json!({"html": format!("<p>{text}</p>"), "text": text, "word_count": 2, "extracted_title": null}),
    )
}

/// A comparable dump of the synced state: every lane, item (minus `updated_at`), content row
/// and full-text row, as sorted strings.
pub fn dump(store: &Store) -> Vec<String> {
    store
        .with_reader(|conn| {
            let mut out = Vec::new();
            let queries = [
                ("section", "SELECT id, name, name_key, kind, position, is_focus, colour, archived_at FROM sections ORDER BY id"),
                (
                    "item",
                    "SELECT id, url, url_key, title, byline, site, medium, section_id, est_minutes, \
                     total_minutes, state, priority, progress, position_hint, total_pages, snoozed_until, \
                     extraction_status, word_count, notes, added_at, last_opened_at, started_at, finished_at \
                     FROM items ORDER BY id",
                ),
                ("content", "SELECT item_id, html, text, word_count, extracted_title FROM item_content ORDER BY item_id"),
                (
                    "fts",
                    "SELECT m.item_id, f.title, f.body FROM item_fts f JOIN item_fts_map m ON m.key = f.rowid ORDER BY m.item_id",
                ),
            ];
            for (label, sql) in queries {
                let mut stmt = conn.prepare(sql)?;
                let cols = stmt.column_count();
                let rows = stmt.query_map([], |r| {
                    let mut cells = Vec::new();
                    for i in 0..cols {
                        let v: rusqlite::types::Value = r.get(i)?;
                        cells.push(format!("{v:?}"));
                    }
                    Ok(cells.join(" | "))
                })?;
                for row in rows {
                    out.push(format!("{label}: {}", row?));
                }
            }
            Ok(out)
        })
        .expect("dump")
}

/// How many rows of a table.
pub fn count(store: &Store, table: &str) -> i64 {
    store
        .with_reader(|conn| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        })
        .expect("count")
}

// -- a fake CloudKit ------------------------------------------------------------------

use std::collections::BTreeMap;

use lestuds_store::sync::ApplyReport;

/// One device: a store and how far it has read the relay's change log.
pub struct Device {
    pub id: usize,
    pub store: Store,
    _dir: tempfile::TempDir,
    cursor: usize,
}

impl Device {
    pub fn new(id: usize) -> Self {
        let (dir, store) = store();
        Self {
            id,
            store,
            _dir: dir,
            cursor: 0,
        }
    }
}

/// A server that keeps a log of changes. A fetch returns each record changed by the other
/// devices since the caller's cursor, at its latest state; deletions carry no time and no
/// payload, as in `CloudKit`.
pub struct Relay {
    log: Vec<(usize, SyncRecord)>,
    /// What the merges did, so a test can check that it exercised them.
    pub stats: Stats,
    /// Records per `apply` call.
    pub chunk: usize,
}

/// Counts of notable merge outcomes seen while relaying.
#[derive(Debug, Default, Clone, Copy)]
pub struct Stats {
    pub local_won: usize,
    pub deferred: usize,
    pub duplicate_urls: usize,
    pub lane_merges: usize,
    pub dropped_other: usize,
}

impl Default for Relay {
    fn default() -> Self {
        Self {
            log: Vec::new(),
            stats: Stats::default(),
            chunk: usize::MAX,
        }
    }
}

impl Relay {
    /// A relay that hands records over `chunk` at a time.
    pub fn chunked(chunk: usize) -> Self {
        Self {
            chunk,
            ..Self::default()
        }
    }

    pub fn pull(&self, device: &mut Device) -> ApplyReport {
        let mut latest: BTreeMap<(SyncKind, String), (usize, usize)> = BTreeMap::new();
        for (index, (origin, record)) in self.log.iter().enumerate().skip(device.cursor) {
            latest.insert((record.kind, record.id.clone()), (index, *origin));
        }
        device.cursor = self.log.len();
        let mut changes: Vec<(usize, SyncRecord)> = latest
            .into_values()
            .filter(|(_, origin)| *origin != device.id)
            .filter_map(|(index, _)| self.log.get(index).map(|(_, r)| (index, r.clone())))
            .collect();
        changes.sort_by_key(|(index, _)| *index);
        let records: Vec<SyncRecord> = changes
            .into_iter()
            .map(|(index, mut record)| {
                if record.deleted {
                    record.modified_at = 0;
                    record.system_fields = None;
                } else {
                    record.system_fields = Some(format!("sf-{index}"));
                }
                record
            })
            .collect();
        // CloudKit hands records over in batches; small ones split dependencies apart.
        let mut total = ApplyReport::default();
        for chunk in records.chunks(self.chunk.max(1)) {
            let report = device.store.sync_apply(chunk).expect("apply");
            total.applied += report.applied;
            total.deferred = total.deferred.max(report.deferred);
            total.dropped += report.dropped;
            total.local_won.extend(report.local_won);
            total.dropped_records.extend(report.dropped_records);
        }
        total
    }

    /// Send everything pending and acknowledge it. Returns how many records were sent.
    pub fn push(&mut self, device: &Device) -> usize {
        let records = device.store.sync_pending(Some(500)).expect("pending");
        let mut acks = Vec::new();
        for record in &records {
            if record.kind == SyncKind::Section && record.deleted {
                self.stats.lane_merges += 1;
            }
            self.log.push((device.id, record.clone()));
            acks.push(Ack {
                kind: record.kind,
                id: record.id.clone(),
                modified_at: record.modified_at,
                system_fields: (!record.deleted).then(|| format!("sf-{}", self.log.len())),
            });
        }
        device.store.sync_sent(&acks).expect("sent");
        records.len()
    }

    /// Fetch, then send: the order `CKSyncEngine` uses.
    pub fn sync(&mut self, device: &mut Device) -> (ApplyReport, usize) {
        let report = self.pull(device);
        self.stats.local_won += report.local_won.len();
        self.stats.deferred += usize::try_from(report.deferred).unwrap_or(0);
        for dropped in &report.dropped_records {
            if dropped.reason.starts_with("duplicate url") {
                self.stats.duplicate_urls += 1;
            } else {
                self.stats.dropped_other += 1;
            }
        }
        let sent = self.push(device);
        (report, sent)
    }

    /// Keep syncing every device until a whole round moves nothing.
    pub fn settle(&mut self, devices: &mut [&mut Device]) {
        for round in 0..30 {
            let mut moved = false;
            for device in devices.iter_mut() {
                let (report, sent) = self.sync(device);
                moved |= sent > 0 || report.applied > 0 || !report.local_won.is_empty();
            }
            if !moved {
                return;
            }
            assert!(round < 29, "devices did not settle");
        }
    }
}
