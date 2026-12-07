//! Integration tests for the extraction worker: retry, backoff and dead-lettering.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::cell::Cell;

use lestuds_core::{
    reading_minutes, Clock, ExtractionStatus, Item, ItemId, ItemState, JobId, Medium, NewItem,
    UuidGen,
};
use lestuds_extract::{
    run_worker, FetchError, Fetched, Fetcher, Limits, WorkerError, WorkerReport,
};
use lestuds_store::{JobKind, Store, StoreError};
use time::{Duration, OffsetDateTime};

const BASE_URL: &str = "https://example.com/post";
const ARTICLE: &[u8] = include_bytes!("fixtures/article.html");

/// A fetcher that returns a canned response and counts how often it was called.
struct FakeFetcher {
    response: Result<Fetched, FetchError>,
    calls: Cell<usize>,
}

impl FakeFetcher {
    const fn new(response: Result<Fetched, FetchError>) -> Self {
        Self {
            response,
            calls: Cell::new(0),
        }
    }

    const fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl Fetcher for FakeFetcher {
    fn fetch(&self, _url: &str, _limits: &Limits) -> Result<Fetched, FetchError> {
        self.calls.set(self.calls.get() + 1);
        self.response.clone()
    }
}

struct EditingFetcher<F>(F);

impl<F: Fn()> Fetcher for EditingFetcher<F> {
    fn fetch(&self, _url: &str, _limits: &Limits) -> Result<Fetched, FetchError> {
        (self.0)();
        Ok(article_fetched())
    }
}

/// A clock that only advances when the test explicitly moves it.
struct TestClock {
    now: Cell<OffsetDateTime>,
}

impl TestClock {
    const fn new(now: OffsetDateTime) -> Self {
        Self {
            now: Cell::new(now),
        }
    }

    fn advance(&self, duration: Duration) {
        self.now.set(self.now.get() + duration);
    }
}

impl Clock for TestClock {
    fn now(&self) -> OffsetDateTime {
        self.now.get()
    }
}

/// Simulate time spent fetching before an error, without sleeping or using the network.
struct SlowFailure<'a>(&'a TestClock);

impl Fetcher for SlowFailure<'_> {
    fn fetch(&self, _url: &str, _limits: &Limits) -> Result<Fetched, FetchError> {
        self.0.advance(Duration::seconds(10));
        Err(FetchError::Status(500))
    }
}

fn ts(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).expect("timestamp")
}

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

/// Insert an article whose title is still the URL placeholder, and queue extraction.
fn insert_article(store: &Store, now: OffsetDateTime) -> (Item, JobId) {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(BASE_URL.to_string()),
            title: BASE_URL.to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    let job = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");
    (item, job)
}

/// Build a single-page PDF containing `phrase`, mirroring the `extract_pdf` fixture builder.
fn one_page_pdf(phrase: &str) -> Vec<u8> {
    use printpdf::{
        BuiltinFont, Mm, Op, PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt,
        TextItem,
    };
    let ops = vec![
        Op::StartTextSection,
        Op::SetTextCursor {
            pos: Point::new(Mm(20.0), Mm(270.0)),
        },
        Op::SetFont {
            font: PdfFontHandle::Builtin(BuiltinFont::Helvetica),
            size: Pt(12.0),
        },
        Op::SetLineHeight { lh: Pt(14.0) },
        Op::ShowText {
            items: vec![TextItem::Text(phrase.to_owned())],
        },
        Op::EndTextSection,
    ];
    let page = PdfPage::new(Mm(210.0), Mm(297.0), ops);
    PdfDocument::new("Fixture")
        .with_pages(vec![page])
        .save(&PdfSaveOptions::default(), &mut Vec::new())
}

fn article_fetched() -> Fetched {
    Fetched {
        final_url: BASE_URL.to_string(),
        content_type: "text/html; charset=utf-8".to_string(),
        body: ARTICLE.to_vec(),
    }
}

#[test]
fn successful_extraction_stores_content_and_marks_ok() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);

    let fetcher = FakeFetcher::new(Ok(article_fetched()));
    let clock = TestClock::new(now);

    let report: WorkerReport = run_worker(&store, &fetcher, &clock, 10).expect("run");
    assert_eq!(report.processed, 1);
    assert_eq!(report.succeeded, 1);

    let content = store.get_content(item.id).expect("get").expect("content");
    assert_ne!(content.text, "");
    assert!(content.word_count > 0);

    let got = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(got.extraction_status, ExtractionStatus::Ok);
    assert_eq!(got.est_minutes, Some(reading_minutes(content.word_count)));
    assert_eq!(got.total_minutes, got.est_minutes);
    assert_eq!(got.title, "The Shape of the Moment");
    assert_eq!(got.byline.as_deref(), Some("Jane Author"));
    assert_eq!(got.site.as_deref(), Some("example.com"));
}

#[test]
fn extraction_success_preserves_edits_during_fetch() {
    let (dir, store) = migrated_store();
    let editor = Store::open(&dir.path().join("t.db")).expect("open editor");
    let now = ts(1_700_000_000);
    let edited_at = now + Duration::minutes(1);
    let (item, _) = insert_article(&store, now);
    let title = "My retitled reading";
    let expected_section = editor
        .ensure_section("Study", &mut UuidGen, now)
        .expect("section");

    let fetcher = EditingFetcher(|| {
        editor
            .triage_item(&item.id.to_string(), "Study", Some(23), &UuidGen, edited_at)
            .expect("triage");
        let mut edited = editor.get_item(item.id).expect("read").expect("item");
        title.clone_into(&mut edited.title);
        editor.update_item(&edited).expect("retitle");
    });
    let report = run_worker(&store, &fetcher, &TestClock::new(now), 1).expect("run");

    let got = store.get_item(item.id).expect("read").expect("item");
    assert_eq!(got.title, title);
    assert_eq!(got.section_id, Some(expected_section.id));
    assert_eq!(got.est_minutes, Some(23));
    assert_eq!(got.state, ItemState::Queued);
    assert_eq!(got.updated_at, edited_at);
    assert_eq!(got.extraction_status, ExtractionStatus::Ok);
    let hits = store.search("retitled fleeting", 10).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item_id, item.id);
    assert_eq!(hits[0].title, title);
    assert_eq!(report.succeeded, 1);
    assert_no_jobs(&store);
}

#[test]
fn extraction_does_not_publish_after_source_url_changes() {
    let (dir, store) = migrated_store();
    let editor = Store::open(&dir.path().join("t.db")).expect("open editor");
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);
    let new_url = "https://example.com/replacement";
    let fetcher = EditingFetcher(|| {
        // No public store operation retargets an item; simulate that write in SQLite.
        editor
            .with_reader(|conn| {
                conn.execute(
                    "UPDATE items SET url = ?1, url_key = ?1 WHERE id = ?2",
                    [new_url, &item.id.to_string()],
                )
            })
            .expect("retarget");
    });
    let report = run_worker(&store, &fetcher, &TestClock::new(now), 1).expect("run");

    let mut expected = item;
    expected.url = Some(new_url.to_owned());
    assert_no_extraction(&store, &expected);
    assert_eq!(report.succeeded, 0);
    assert_no_jobs(&store);
}

#[test]
fn cancelled_extraction_rolls_back_and_worker_processes_next_job() {
    let (dir, store) = migrated_store();
    let editor = Store::open(&dir.path().join("t.db")).expect("open editor");
    let now = ts(1_700_000_000);
    let (item, job) = insert_article(&store, now);
    let later = now + Duration::seconds(1);
    let next_url = "https://example.com/next";
    let next = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(next_url.to_owned()),
            title: next_url.to_owned(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        later,
    )
    .expect("next article");
    store.insert_item(&next).expect("insert");
    store
        .enqueue_job(JobKind::Extract, next.id, later)
        .expect("enqueue");
    let first_fetch = Cell::new(true);
    let fetcher = EditingFetcher(|| {
        if first_fetch.replace(false) {
            editor.complete_job(job).expect("cancel first job");
        }
    });

    let result = run_worker(&store, &fetcher, &TestClock::new(later), 2);
    assert_no_extraction(&store, &item);
    let report = result.expect("cancellation should not abort the worker pass");
    assert_eq!(report.processed, 2);
    assert_eq!(report.succeeded, 1);
    let hits = store.search("fleeting", 10).expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item_id, next.id);
    assert_no_jobs(&store);
}

#[test]
fn extraction_surfaces_sqlite_job_completion_failure() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);
    store
        .with_reader(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER refuse_job_delete BEFORE DELETE ON jobs \
                 BEGIN SELECT RAISE(ABORT, 'cannot delete job'); END;",
            )
        })
        .expect("install job deletion failure");
    let fetcher = FakeFetcher::new(Ok(article_fetched()));

    let result = run_worker(&store, &fetcher, &TestClock::new(now), 1);
    assert!(matches!(
        result,
        Err(WorkerError::Store(StoreError::Sqlite(_)))
    ));
    assert_no_extraction(&store, &item);
}

fn assert_no_extraction(store: &Store, item: &Item) {
    assert!(store.get_content(item.id).expect("content query").is_none());
    assert_eq!(store.get_item(item.id).expect("read").as_ref(), Some(item));
    assert!(store
        .search("fleeting", 10)
        .expect("search")
        .iter()
        .all(|hit| hit.item_id != item.id));
}

fn assert_no_jobs(store: &Store) {
    let jobs = store
        .with_reader(|conn| {
            conn.query_row("SELECT count(*) FROM jobs", [], |row| row.get::<_, u32>(0))
        })
        .expect("count jobs");
    assert_eq!(jobs, 0);
}

#[test]
fn manual_completion_preserves_newer_timestamp() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let edited_at = now + Duration::minutes(1);
    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "A newly edited title".to_owned(),
            medium: Medium::Book,
            section_id: None,
            est_minutes: Some(150),
        },
        edited_at,
    )
    .expect("book");
    store.insert_item(&book).expect("insert");
    store
        .enqueue_job(JobKind::Extract, book.id, now)
        .expect("enqueue");
    let fetcher = FakeFetcher::new(Err(FetchError::Status(500)));

    run_worker(&store, &fetcher, &TestClock::new(now), 1).expect("run");
    let mut expected = book;
    expected.extraction_status = ExtractionStatus::Manual;
    assert_eq!(store.get_item(expected.id).expect("read"), Some(expected));
    assert_no_jobs(&store);
}

#[test]
fn manual_completion_defers_work_when_pending_item_becomes_fetchable() {
    let (dir, store) = migrated_store();
    let editor = Store::open(&dir.path().join("t.db")).expect("open editor");
    let now = ts(1_700_000_000);
    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(BASE_URL.to_owned()),
            title: "A book".to_owned(),
            medium: Medium::Book,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("book");
    store.insert_item(&book).expect("insert");
    store
        .enqueue_job(JobKind::Extract, book.id, now)
        .expect("enqueue");
    let job = store.claim_job(now).expect("claim").expect("job");

    // The worker has made its manual dispatch decision, but has not written it yet.
    let mut edited = editor.get_item(book.id).expect("read").expect("item");
    assert_eq!(edited.medium, Medium::Book);
    edited.medium = Medium::Article;
    editor.update_item(&edited).expect("change medium");
    store
        .finish_manual_extraction(job.id, book.id, now)
        .expect("finish stale manual dispatch");
    assert_no_extraction(&store, &edited);
    assert!(store
        .claim_job(now)
        .expect("no immediate reclaim")
        .is_none());

    let clock = TestClock::new(now + Duration::seconds(10));
    let fetcher = FakeFetcher::new(Ok(article_fetched()));
    let report = run_worker(&store, &fetcher, &clock, 1).expect("run deferred job");
    assert_eq!(report.succeeded, 1, "pending article must retain its job");
    assert_no_jobs(&store);
}

#[test]
fn article_estimate_is_not_overwritten_when_present() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(BASE_URL.to_string()),
            title: BASE_URL.to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: Some(7),
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    let fetcher = FakeFetcher::new(Ok(article_fetched()));
    let clock = TestClock::new(now);

    let report = run_worker(&store, &fetcher, &clock, 10).expect("run");
    assert_eq!(report.succeeded, 1);

    let got = store.get_item(item.id).expect("get").expect("item");
    // The manual estimate wins; `total_minutes` still reflects the extraction estimate.
    assert_eq!(got.est_minutes, Some(7));
    let content = store.get_content(item.id).expect("get").expect("content");
    assert_eq!(got.total_minutes, Some(reading_minutes(content.word_count)));
}

#[test]
fn failure_retries_then_dead_letters() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);

    let fetcher = FakeFetcher::new(Err(FetchError::Status(500)));
    let clock = TestClock::new(now);

    // Attempt 1 (attempts 0 -> 1): retried, re-armed 30s out.
    let report = run_worker(&store, &fetcher, &clock, 10).expect("run 1");
    assert_eq!(report.processed, 1);
    assert_eq!(report.retried, 1);
    assert_eq!(report.dead, 0);
    assert_eq!(
        store
            .get_item(item.id)
            .expect("get")
            .expect("item")
            .extraction_status,
        ExtractionStatus::Pending
    );

    // Attempt 2 (attempts 1 -> 2): still retried, re-armed 60s out.
    clock.advance(Duration::seconds(30));
    let report = run_worker(&store, &fetcher, &clock, 10).expect("run 2");
    assert_eq!(report.retried, 1);
    assert_eq!(report.dead, 0);

    // Attempt 3 (attempts 2 -> 3): dead-lettered after a fetch taking 10s.
    clock.advance(Duration::seconds(60));
    let report = run_worker(&store, &SlowFailure(&clock), &clock, 10).expect("run 3");
    assert_eq!(report.retried, 0);
    assert_eq!(report.dead, 1);

    let got = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(got.extraction_status, ExtractionStatus::Failed);
    assert_eq!(got.updated_at, now + Duration::seconds(100));
    // The failure message is surfaced so a permanent failure is visible to the user.
    let expected = FetchError::Status(500).to_string();
    assert_eq!(got.notes.as_deref(), Some(expected.as_str()));
}

#[test]
fn retry_backoff_starts_at_failure_time() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);
    let clock = TestClock::new(now);

    let report = run_worker(&store, &SlowFailure(&clock), &clock, 1).expect("run");
    assert_eq!(report.retried, 1);

    let due = now + Duration::seconds(40);
    assert!(store
        .claim_job(due - Duration::seconds(1))
        .expect("claim early")
        .is_none());
    let job = store.claim_job(due).expect("claim on time").expect("due");
    assert_eq!(job.item_id, Some(item.id));
    assert_eq!(job.attempts, 1);
    assert_eq!(job.run_after, due);
}

#[test]
fn dead_letter_does_not_overwrite_existing_notes() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let (item, _) = insert_article(&store, now);

    // Give the item pre-existing notes before the failures.
    let mut with_notes = store.get_item(item.id).expect("get").expect("item");
    with_notes.notes = Some("keep me".to_string());
    with_notes.updated_at = now;
    store.update_item(&with_notes).expect("update");

    let fetcher = FakeFetcher::new(Err(FetchError::Status(500)));
    let clock = TestClock::new(now);

    run_worker(&store, &fetcher, &clock, 10).expect("run 1");
    clock.advance(Duration::seconds(30));
    run_worker(&store, &fetcher, &clock, 10).expect("run 2");
    clock.advance(Duration::seconds(60));
    run_worker(&store, &fetcher, &clock, 10).expect("run 3");

    let got = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(got.extraction_status, ExtractionStatus::Failed);
    assert_eq!(got.notes.as_deref(), Some("keep me"));
}

#[test]
fn pdf_items_use_the_pdf_path() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let url = "https://example.com/doc.pdf";
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(url.to_string()),
            title: url.to_string(),
            medium: Medium::Paper,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    let phrase = "lestuds worker pdf fixture";
    let fetcher = FakeFetcher::new(Ok(Fetched {
        final_url: url.to_string(),
        content_type: "application/pdf".to_string(),
        body: one_page_pdf(phrase),
    }));
    let clock = TestClock::new(now);

    let report = run_worker(&store, &fetcher, &clock, 10).expect("run");
    assert_eq!(report.succeeded, 1);

    let content = store.get_content(item.id).expect("get").expect("content");
    assert!(content.text.contains(phrase), "text was {:?}", content.text);

    let got = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(got.extraction_status, ExtractionStatus::Ok);
    // PDF extraction surfaces no title, so the URL placeholder is left alone.
    assert_eq!(got.title, url);
}

#[test]
fn video_and_book_items_are_not_fetched() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let video = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/v".to_string()),
            title: "video".to_string(),
            medium: Medium::Video,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "book".to_string(),
            medium: Medium::Book,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    let project = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "project".to_string(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");

    let course = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "course".to_string(),
            medium: Medium::Course,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");

    for it in [&video, &book, &project, &course] {
        store.insert_item(it).expect("insert");
        store
            .enqueue_job(JobKind::Extract, it.id, now)
            .expect("enqueue");
    }

    // The fetcher would fail if it were ever called; the worker must not touch it.
    let fetcher = FakeFetcher::new(Err(FetchError::Status(500)));
    let clock = TestClock::new(now);

    let report = run_worker(&store, &fetcher, &clock, 10).expect("run");
    assert_eq!(report.processed, 4);
    assert_eq!(report.succeeded, 0);
    assert_eq!(report.retried, 0);
    assert_eq!(report.dead, 0);
    assert_eq!(fetcher.calls(), 0);

    for it in [&video, &book, &project, &course] {
        let got = store.get_item(it.id).expect("get").expect("item");
        assert_eq!(got.extraction_status, ExtractionStatus::Manual);
    }
}

#[test]
fn worker_stops_after_max_jobs() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    for i in 0..5 {
        let url = format!("https://example.com/{i}");
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some(url.clone()),
                title: url,
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            now,
        )
        .expect("item");
        store.insert_item(&item).expect("insert");
        store
            .enqueue_job(JobKind::Extract, item.id, now)
            .expect("enqueue");
    }

    let fetcher = FakeFetcher::new(Ok(article_fetched()));
    let clock = TestClock::new(now);

    let report = run_worker(&store, &fetcher, &clock, 2).expect("run");
    assert_eq!(report.processed, 2);
    assert_eq!(report.succeeded, 2);

    // Three jobs remain claimable.
    let mut remaining = 0;
    while store.claim_job(now).expect("claim").is_some() {
        remaining += 1;
    }
    assert_eq!(remaining, 3);
}
