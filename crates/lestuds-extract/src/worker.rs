//! The extraction worker: claim a job, fetch, extract and store, then retry or dead-letter.
//!
//! This is the bridge between the job queue and the crate's fetch/extract pipeline. Each
//! queued job is claimed, its item looked up, and the right medium-specific action taken.
//! Network and extraction failures are retried with backoff through the store's job queue;
//! only storage failures abort the run.

#![allow(clippy::module_name_repetitions)]

use std::fmt;

use lestuds_core::{Clock, Item, Medium};
use lestuds_store::{Content, ExtractionWrite, Job, JobOutcome, Store, StoreError};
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
/// extracted and stored; videos, books and projects are marked
/// [`ExtractionStatus::Manual`](lestuds_core::ExtractionStatus::Manual) without any network
/// access. A cancelled job, missing item, or fetch whose source changed is counted only as
/// processed.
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
        process_job(store, fetcher, &job, now, clock, &mut report)?;
    }
    Ok(report)
}

/// Process a single claimed job, updating `report` as it goes.
fn process_job(
    store: &Store,
    fetcher: &dyn Fetcher,
    job: &Job,
    now: OffsetDateTime,
    clock: &dyn Clock,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    report.processed += 1;

    let Some(item_id) = job.item_id else {
        store.complete_job(job.id)?;
        return Ok(());
    };

    let Some(item) = store.get_item(item_id)? else {
        store.complete_job(job.id)?;
        return Ok(());
    };

    match item.medium {
        Medium::Article | Medium::Paper => {
            extract_and_store(store, fetcher, job, &item, now, clock, report)?;
        }
        Medium::Video | Medium::Book | Medium::Project | Medium::Course | Medium::Podcast => {
            match store.finish_manual_extraction(job.id, item.id, now) {
                Ok(()) | Err(StoreError::ExtractionJobCancelled) => (),
                Err(error) => return Err(error.into()),
            }
        }
    }

    Ok(())
}

/// Fetch, extract and store an article or paper, retrying on failure.
fn extract_and_store(
    store: &Store,
    fetcher: &dyn Fetcher,
    job: &Job,
    item: &Item,
    now: OffsetDateTime,
    clock: &dyn Clock,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    let Some(url) = item.url.as_deref() else {
        record_failure(store, job, "item has no URL to fetch", clock, report)?;
        return Ok(());
    };

    let response = match fetcher.fetch(url, &Limits::default()) {
        Ok(response) => response,
        Err(error) => {
            record_failure(store, job, &error.to_string(), clock, report)?;
            return Ok(());
        }
    };

    let extracted = match extract(&response.body, &response.content_type, &response.final_url) {
        Ok(extracted) => extracted,
        Err(error) => {
            record_failure(store, job, &error.to_string(), clock, report)?;
            return Ok(());
        }
    };

    let write = ExtractionWrite {
        source_url: url.to_owned(),
        content: Content {
            html: extracted.html,
            text: extracted.text,
            word_count: extracted.word_count,
        },
        title: extracted.title,
        byline: extracted.byline,
        site: extracted.site,
        est_minutes: extracted.est_minutes,
    };
    match store.finish_extraction(job.id, item.id, &write, now) {
        Ok(()) => report.succeeded += 1,
        Err(StoreError::ExtractionSourceChanged) => store.complete_job(job.id)?,
        Err(StoreError::ExtractionJobCancelled) => (),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// Record a failed attempt, incrementing the appropriate counter.
fn record_failure(
    store: &Store,
    job: &Job,
    error: &str,
    clock: &dyn Clock,
    report: &mut WorkerReport,
) -> Result<(), WorkerError> {
    match store.fail_job(job.id, error, clock.now(), MAX_ATTEMPTS)? {
        JobOutcome::Retried { .. } => report.retried += 1,
        JobOutcome::Dead => report.dead += 1,
    }
    Ok(())
}
