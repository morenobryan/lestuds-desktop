//! The two files the app shares with its extensions through the App Group container.
//! Neither extension opens SQLite (R6).
//!
//! # Share captures: `<shared>/captures/<anything>.json`
//!
//! The share extension writes one JSON file per capture, to a temporary name first and
//! then renames it to end in `.json` (files that do not end in `.json` are ignored, so a
//! half-written file is never read):
//!
//! ```json
//! { "url": "https://example.com/post", "title": "A page title", "capturedAt": "2026-12-09T08:30:00Z" }
//! ```
//!
//! `url` is required. `title` and `capturedAt` (RFC 3339) are optional. A title that is
//! blank or equal to the URL is a placeholder, which extraction replaces. The app calls
//! `ingestCaptures` when it becomes active. Each file is read, saved as an article, and
//! deleted. A file that is not JSON, is larger than 256 KiB, or holds no web address is
//! deleted and reported under `rejected`. A file the store could not take (a failure,
//! not a bad file) stays for the next call and is counted under `retained`.
//!
//! # Widget snapshot: `<shared>/widget.json`
//!
//! `widgetSnapshot` writes the top bench rows for the phone, atomically (a temporary
//! file renamed over the old one). The widget reads only this file:
//!
//! ```json
//! {
//!   "version": 1,
//!   "updatedAt": "2026-12-09T08:31:00Z",
//!   "place": "phone",
//!   "minutes": 15,
//!   "sentence": "15 minutes on the phone",
//!   "rows": [
//!     { "id": "<uuid>", "title": "…", "kind": "Article", "medium": "article",
//!       "lane": "Rust", "laneColour": 2, "length": "12 min", "estMinutes": 12,
//!       "progressLabel": null, "statusLabel": "Now", "deepLink": "lestuds://item/<uuid>" }
//!   ],
//!   "inboxCount": 3,
//!   "emptyMessage": "Nothing fits right now."
//! }
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use lestuds_core::{ItemId, Medium};
use lestuds_desktop::background::normalized_link;
use lestuds_desktop::{DesktopError, NewEntry};
use lestuds_store::InsertOutcome;
use serde::Deserialize;
use time::OffsetDateTime;

use crate::dto::{WidgetFile, WidgetRow};
use crate::error::MobileError;
use crate::labels::{parse_instant, rfc3339};
use crate::protocol::{IngestFailure, IngestReport, IngestedItem, PlaceArg};
use crate::MobileCore;

/// The widget's time budget never exceeds a day.
pub const MAX_DEFAULT_MINUTES: u32 = 24 * 60;

/// Capture files are tiny; anything bigger is not one.
const MAX_CAPTURE_BYTES: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CaptureFile {
    url: String,
    title: Option<String>,
    captured_at: Option<String>,
}

/// Why one file was not saved.
enum Outcome {
    /// Saved as a new item, or matched an existing one.
    Saved {
        id: ItemId,
        url: String,
        duplicate: bool,
    },
    /// The file is unusable and goes away.
    Rejected(String),
    /// The store failed; keep the file.
    Retain,
}

impl MobileCore {
    pub(crate) fn captures_dir(&self) -> PathBuf {
        self.shared.join("captures")
    }

    pub(crate) fn ingest_captures(&self) -> Result<IngestReport, MobileError> {
        let dir = self.captures_dir();
        let mut report = IngestReport::default();
        let mut files = match capture_files(&dir) {
            Ok(files) => files,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(report),
            Err(error) => return Err(error.into()),
        };
        // Oldest first, so the inbox keeps capture order.
        files.sort();
        for (_, path) in files {
            let name = path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            match self.ingest_one(&path) {
                Outcome::Saved { id, url, duplicate } => {
                    if duplicate {
                        report.duplicates += 1;
                    } else {
                        report.captured += 1;
                    }
                    report.items.push(IngestedItem {
                        id: id.to_string(),
                        url,
                        duplicate,
                    });
                    let _ = fs::remove_file(&path);
                }
                Outcome::Rejected(message) => {
                    report.rejected.push(IngestFailure {
                        file: name,
                        message,
                    });
                    let _ = fs::remove_file(&path);
                }
                Outcome::Retain => report.retained += 1,
            }
        }
        if report.captured + report.duplicates > 0 {
            self.wake_worker();
        }
        Ok(report)
    }

    fn ingest_one(&self, path: &Path) -> Outcome {
        let too_big = fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_CAPTURE_BYTES);
        if too_big {
            return Outcome::Rejected("not a capture file".to_owned());
        }
        let Ok(bytes) = fs::read(path) else {
            return Outcome::Retain;
        };
        let Ok(file) = serde_json::from_slice::<CaptureFile>(&bytes) else {
            return Outcome::Rejected("not a capture file".to_owned());
        };
        let Some(link) = normalized_link(&file.url) else {
            return Outcome::Rejected(DesktopError::NotAWebAddress.to_string());
        };
        let now = Self::now();
        // The moment of capture, never from the future.
        let at = file
            .captured_at
            .as_deref()
            .and_then(|text| parse_instant(text).ok())
            .map_or(now, |at: OffsetDateTime| at.min(now));
        let id = ItemId::new();
        let entry = NewEntry {
            id,
            link: Some(link.clone()),
            title: file.title.unwrap_or_default().trim().to_owned(),
            notes: None,
            medium: Medium::Article,
            est_minutes: None,
            section: None,
            content: None,
        };
        match self.service.create_entry(entry, at) {
            Ok(InsertOutcome::Created) => Outcome::Saved {
                id,
                url: link,
                duplicate: false,
            },
            Ok(InsertOutcome::Duplicate(existing)) => Outcome::Saved {
                id: existing,
                url: link,
                duplicate: true,
            },
            Err(
                error @ (DesktopError::Url(_)
                | DesktopError::NotAWebAddress
                | DesktopError::Item(_)),
            ) => Outcome::Rejected(error.to_string()),
            Err(_) => Outcome::Retain,
        }
    }

    pub(crate) fn widget_path(&self) -> PathBuf {
        self.shared.join("widget.json")
    }

    pub(crate) fn write_widget(
        &self,
        minutes: Option<u32>,
    ) -> Result<(PathBuf, WidgetFile), MobileError> {
        let minutes = minutes.unwrap_or_else(|| self.config().widget_minutes);
        let bench = self.bench(Some(minutes), PlaceArg::Phone, None)?;
        let snapshot = WidgetFile {
            version: 1,
            updated_at: rfc3339(Self::now()),
            place: PlaceArg::Phone,
            minutes,
            sentence: bench.sentence,
            rows: bench
                .rows
                .into_iter()
                .map(|row| WidgetRow {
                    deep_link: format!("lestuds://item/{}", row.id),
                    id: row.id,
                    title: row.title,
                    kind: row.kind,
                    medium: row.medium,
                    lane: row.lane,
                    lane_colour: row.lane_colour,
                    length: row.length,
                    est_minutes: row.est_minutes,
                    progress_label: row.progress_label,
                    status_label: row.status_label,
                })
                .collect(),
            inbox_count: bench.inbox_count,
            empty_message: "Nothing fits right now.".to_owned(),
        };
        let path = self.widget_path();
        let temporary = path.with_extension("json.tmp");
        fs::write(
            &temporary,
            serde_json::to_vec(&snapshot).map_err(|error| {
                MobileError::invalid(format!("the widget snapshot could not be encoded: {error}"))
            })?,
        )?;
        fs::rename(&temporary, &path)?;
        Ok((path, snapshot))
    }
}

/// `(modified, path)` for every `*.json` file in `dir`.
fn capture_files(dir: &Path) -> std::io::Result<Vec<(std::time::SystemTime, PathBuf)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_json = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if is_json && !hidden && entry.file_type()?.is_file() {
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            files.push((modified, path));
        }
    }
    Ok(files)
}
