//! The extraction worker: claim a job, fetch, extract and store, then retry or dead-letter.
//!
//! This is the bridge between the job queue and the crate's fetch/extract pipeline. Each
//! queued job is claimed, its item looked up, and the right medium-specific action taken.
//! Network and extraction failures are retried with backoff through the store's job queue;
//! only storage failures abort the run.

#![allow(clippy::module_name_repetitions)]

use std::fmt;

use lestuds_core::{Clock, ExtractionStatus, Item, Medium};
use lestuds_store::{Content, Job, JobOutcome, Store, StoreError};
use time::OffsetDateTime;

use crate::{extract, Fetcher, Limits};

/// Maximum attempts before a job is dead-lettered.
pub const MAX_ATTEMPTS: u32 = 3;

/// A summary of one worker pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkerReport {
    /// Jobs claimed and processed in this pass.
    pub processed: usize,
    /// Jobs whose content was extracted and stored successfully.
    pub succeeded: usize,
    /// Jobs that failed and were scheduled for a retry.
    pub retried: usize,
    /// Jobs that exhausted their attempts and were dead-lettered.
    pub dead: usize,
}

/// Errors the worker itself can encounter.
///
/// Fetch and extraction failures are *job outcomes* (retries or dead-letters), not worker
/// errors; only storage failures abort the run.
#[derive(Debug)]
pub enum WorkerError {
    /// A storage operation failed.
    Store(StoreError),
}

impl fmt::Display for WorkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => write!(f, "store error: {error}"),
        }
    }
}

impl std::error::Error for WorkerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store(error) => Some(error),
        }
    }
}

impl From<StoreError> for WorkerError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// Run the worker, claiming and processing up to `max_jobs` due jobs.
///
/// Each iteration claims the earliest due job at `clock.now()`, stopping early when no job is
/// due. A claimed job is dispatched on its item's medium: articles and papers are fetched,
/// extracted and stored; videos, books and projects are marked [`ExtractionStatus::Manual`]
/// without any network access. A missing item (impossible in practice, since the jobs table
/// cascades on item deletion) is completed and counted as processed.
///
/// # Errors
///
/// Returns [`WorkerError::Store`] if a storage operation fails.
pub fn run_worker(
    store: &Store,
    fetcher: &dyn Fetcher,
    clock: &dyn Clock,
    max_jobs: usize,
) -> Result<WorkerReport, WorkerError> {
    let mut report = WorkerReport::default();
    for _ in 0..max_jobs {
        let now = clock.now();
        let Some(job) = store.claim_job(now)? else {
            break;
        };
        process_job(store, fetcher, &job, now, &mut report)?;
    }
    Ok(report)
}

/// Process a single claimed job, updating `report` as it goes.
fn process_job(
    store: &Store,
    fetcher: &dyn Fetcher,
    job: &Job,
    now: OffsetDateTime,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    report.processed += 1;

    let Some(item_id) = job.item_id else {
        store.complete_job(job.id)?;
        return Ok(());
    };

    let Some(mut item) = store.get_item(item_id)? else {
        store.complete_job(job.id)?;
        return Ok(());
    };

    match item.medium {
        Medium::Article | Medium::Paper => {
            extract_and_store(store, fetcher, job, &mut item, now, report)?;
        }
        Medium::Video | Medium::Book | Medium::Project => {
            mark_manual(store, job, &mut item, now)?;
        }
    }

    Ok(())
}

/// Fetch, extract and store an article or paper, retrying on failure.
fn extract_and_store(
    store: &Store,
    fetcher: &dyn Fetcher,
    job: &Job,
    item: &mut Item,
    now: OffsetDateTime,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    let Some(url) = item.url.as_deref() else {
        record_failure(store, job, "item has no URL to fetch", now, report)?;
        return Ok(());
    };

    let response = match fetcher.fetch(url, &Limits::default()) {
        Ok(response) => response,
        Err(error) => {
            record_failure(store, job, &error.to_string(), now, report)?;
            return Ok(());
        }
    };

    let extracted = match extract(&response.body, &response.content_type, &response.final_url) {
        Ok(extracted) => extracted,
        Err(error) => {
            record_failure(store, job, &error.to_string(), now, report)?;
            return Ok(());
        }
    };

    store.put_content(
        item.id,
        &Content {
            html: extracted.html.clone(),
            text: extracted.text.clone(),
            word_count: extracted.word_count,
        },
    )?;

    // Capture this before mutating the title below.
    let replace_title = title_is_placeholder(item) && !extracted.title.is_empty();

    item.extraction_status = ExtractionStatus::Ok;
    item.word_count = Some(extracted.word_count);
    if item.est_minutes.is_none() {
        item.est_minutes = Some(extracted.est_minutes);
    }
    item.total_minutes = Some(extracted.est_minutes);
    if replace_title {
        item.title.clone_from(&extracted.title);
    }
    if let Some(byline) = extracted.byline.as_ref() {
        item.byline = Some(byline.clone());
    }
    if let Some(site) = extracted.site.as_ref() {
        item.site = Some(site.clone());
    }
    item.updated_at = now;

    store.update_item(item)?;
    store.complete_job(job.id)?;
    report.succeeded += 1;
    Ok(())
}

/// Return whether an item's title is still a placeholder (the URL or empty).
fn title_is_placeholder(item: &Item) -> bool {
    item.title.is_empty() || item.url.as_deref() == Some(item.title.as_str())
}

/// Mark a video, book or project as manually consumed and complete its job.
fn mark_manual(
    store: &Store,
    job: &Job,
    item: &mut Item,
    now: OffsetDateTime,
) -> Result<(), WorkerError> {
    if item.extraction_status == ExtractionStatus::Pending {
        item.extraction_status = ExtractionStatus::Manual;
        item.updated_at = now;
        store.update_item(item)?;
    }
    store.complete_job(job.id)?;
    Ok(())
}

/// Record a failed attempt, incrementing the appropriate counter.
fn record_failure(
    store: &Store,
    job: &Job,
    error: &str,
    now: OffsetDateTime,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    match store.fail_job(job.id, error, now, MAX_ATTEMPTS)? {
        JobOutcome::Retried { .. } => report.retried += 1,
        JobOutcome::Dead => {
            report.dead += 1;
            record_dead_notes(store, job, error, now)?;
        }
    }
    Ok(())
}

/// On dead-lettering, surface the failure message in the item's notes when empty.
///
/// `fail_job` already sets `extraction_status = Failed`; this only records *why*, and only
/// when the item has no notes yet, so a user's own notes are never overwritten.
fn record_dead_notes(
    store: &Store,
    job: &Job,
    error: &str,
    now: OffsetDateTime,
) -> Result<(), WorkerError> {
    let Some(item_id) = job.item_id else {
        return Ok(());
    };
    let Some(mut item) = store.get_item(item_id)? else {
        return Ok(());
    };
    if item.notes.is_none() {
        item.notes = Some(error.to_string());
        item.updated_at = now;
        store.update_item(&item)?;
    }
    Ok(())
}
