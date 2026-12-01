//! Versioned JSON and Markdown exports of a store's sections and items.
//!
//! Exports are read-only views of the database: they never include the API
//! token or the configuration. Stored text is opt-in for JSON, while Markdown
//! always carries the stored body (or a URL/title fallback) so the result is
//! readable on its own.
//!
//! Both formats are published atomically and never overwrite an existing
//! destination. A JSON file is written to a temporary file next to it and then
//! linked into place; Markdown files are written one per item into a directory
//! that must be missing or empty. Markdown names are derived only from a
//! sanitised slug plus a numeric index, so they can never escape the target
//! directory.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use lestuds_core::{Item, ItemState, Medium, Section, SectionId};
use serde::Serialize;
use time::OffsetDateTime;

use crate::content::Content;
use crate::error::StoreError;
use crate::items::ts_to_text;
use crate::Store;

/// Value of the JSON document's `format` field.
const EXPORT_FORMAT: &str = "lestuds-export";

/// Schema version of the JSON document.
const EXPORT_VERSION: u32 = 1;

/// Items fetched per keyset page while collecting a full export.
const EXPORT_PAGE_SIZE: u32 = 500;

/// Upper bound on a generated Markdown filename, in bytes.
const MAX_FILENAME_BYTES: usize = 80;

/// Extension shared by every exported Markdown file.
const MARKDOWN_EXTENSION: &str = ".md";

/// Slug used when a title has no usable alphanumeric characters.
const FALLBACK_SLUG: &str = "item";

/// Options common to both export formats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportOptions {
    /// Include stored HTML, text and word count in a JSON export.
    ///
    /// Markdown always includes the stored text, so this flag only affects
    /// [`Store::export_json`].
    pub include_text: bool,
}

/// Counts describing one completed export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExportSummary {
    /// Number of sections written.
    pub sections: usize,
    /// Number of items written.
    pub items: usize,
    /// Number of destination files written.
    pub files: usize,
}

/// The versioned JSON document.
#[derive(Debug, Serialize)]
struct ExportDocument {
    format: &'static str,
    version: u32,
    exported_at: String,
    sections: Vec<Section>,
    items: Vec<ExportItem>,
}

/// One item and its optional stored content in the JSON document.
#[derive(Debug, Serialize)]
struct ExportItem {
    item: Item,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<Content>,
}

impl Store {
    /// Write a versioned JSON export to `path`.
    ///
    /// Every non-archived section is included, followed by every item in
    /// ascending id order. Stored content is included only when
    /// [`ExportOptions::include_text`] is set. The token and configuration are
    /// never part of the document.
    ///
    /// `path`'s parent directory must already exist, and `path` itself must not
    /// exist: an existing export is never overwritten. The file is written to a
    /// temporary sibling, synced, and published without clobbering, so a failure
    /// leaves no partial destination.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::ExportExists`] if `path` already exists,
    /// [`StoreError::Export`] if the parent directory is missing or the document
    /// cannot be serialised, [`StoreError::Io`] if writing fails, or a query
    /// error from [`Store::list_items`], [`Store::list_sections`] or
    /// [`Store::get_content`].
    pub fn export_json(
        &self,
        path: &Path,
        options: ExportOptions,
        now: OffsetDateTime,
    ) -> Result<ExportSummary, StoreError> {
        let sections = self.list_sections()?;
        let items = self.all_items()?;
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            let content = if options.include_text {
                self.get_content(item.id)?
            } else {
                None
            };
            entries.push(ExportItem { item, content });
        }

        let summary = ExportSummary {
            sections: sections.len(),
            items: entries.len(),
            files: 1,
        };
        let document = ExportDocument {
            format: EXPORT_FORMAT,
            version: EXPORT_VERSION,
            exported_at: ts_to_text(now),
            sections,
            items: entries,
        };
        write_json_document(path, &document)?;
        Ok(summary)
    }

    /// Write one Markdown file per item into `dir`.
    ///
    /// The directory is created when missing; an existing directory must be
    /// empty, and a path that is a regular file is rejected as not a directory.
    /// Each file is named `NNNN-slug.md`, where the numeric index keeps names
    /// unique even when titles repeat and the slug is a lowercase
    /// alphanumeric/hyphen rendering of the title. Each file starts with YAML
    /// front matter (`id`, `url`, `title`, `medium`, `section`, `state`,
    /// `est_minutes`, `progress`, `added_at`) and its body is the stored text,
    /// or the item's URL (falling back to its title) when no content exists.
    ///
    /// Files are written through temporary siblings and published without
    /// clobbering, so a complete file is never observed half-written. If a file
    /// cannot be written, files already written by this call are removed; a
    /// directory this call created is removed too, while ancestors created by
    /// `create_dir_all` are left in place.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::ExportNotDirectory`] if `dir` is a regular file,
    /// [`StoreError::ExportDirectoryNotEmpty`] if it is a non-empty directory,
    /// [`StoreError::Io`] if the directory or a file cannot be written, or a
    /// query error from the store.
    pub fn export_markdown(
        &self,
        dir: &Path,
        _options: ExportOptions,
    ) -> Result<ExportSummary, StoreError> {
        self.export_markdown_with(dir, write_new_file)
    }

    /// The Markdown export with an injectable file writer, used by tests to
    /// exercise a failure after some files have been published.
    fn export_markdown_with<F>(&self, dir: &Path, mut write: F) -> Result<ExportSummary, StoreError>
    where
        F: FnMut(&Path, &[u8]) -> Result<(), StoreError>,
    {
        let sections = self.list_sections()?;
        let items = self.all_items()?;
        let created = prepare_markdown_directory(dir)?;

        let section_names: HashMap<SectionId, &str> = sections
            .iter()
            .map(|section| (section.id, section.name.as_str()))
            .collect();

        let mut written: Vec<PathBuf> = Vec::with_capacity(items.len());
        for (position, item) in items.iter().enumerate() {
            let content = match self.get_content(item.id) {
                Ok(content) => content,
                Err(error) => {
                    discard_written(&written, dir, created);
                    return Err(error);
                }
            };
            let body = content
                .as_ref()
                .map_or_else(|| fallback_body(item), |content| content.text.clone());
            let section = item
                .section_id
                .and_then(|id| section_names.get(&id).copied());
            let document = render_markdown(item, section, &body);
            let path = dir.join(markdown_filename(position + 1, &item.title));
            if let Err(error) = write(&path, document.as_bytes()) {
                discard_written(&written, dir, created);
                return Err(error);
            }
            written.push(path);
        }

        Ok(ExportSummary {
            sections: sections.len(),
            items: items.len(),
            files: written.len(),
        })
    }

    /// Read every item through keyset pages and order it deterministically.
    fn all_items(&self) -> Result<Vec<Item>, StoreError> {
        let mut filter = crate::items::ItemFilter {
            limit: EXPORT_PAGE_SIZE,
            ..crate::items::ItemFilter::default()
        };
        let mut items = Vec::new();
        loop {
            let page = self.list_items(&filter)?;
            items.extend(page.items);
            match page.next {
                Some(cursor) => filter.cursor = Some(cursor),
                None => break,
            }
        }
        // `Uuid` is `Ord` and `Copy`, so ordering does not allocate per item.
        items.sort_by_key(|item| uuid::Uuid::from(item.id));
        Ok(items)
    }
}

fn write_json_document(path: &Path, document: &ExportDocument) -> Result<(), StoreError> {
    let parent = existing_parent(path)?;
    if path.try_exists()? {
        return Err(StoreError::ExportExists(path.display().to_string()));
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(temporary.as_file_mut(), document)
        .map_err(|error| StoreError::Export(error.to_string()))?;
    temporary.write_all(b"\n")?;
    temporary.as_file_mut().sync_all()?;
    publish_new(temporary, path)
}

fn existing_parent(path: &Path) -> Result<&Path, StoreError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return if parent.try_exists()? {
            Err(StoreError::ExportNotDirectory(format!(
                "{} (parent of {})",
                parent.display(),
                path.display()
            )))
        } else {
            Err(StoreError::Export(format!(
                "parent directory {} does not exist",
                parent.display()
            )))
        };
    }
    Ok(parent)
}

fn prepare_markdown_directory(dir: &Path) -> Result<bool, StoreError> {
    if !dir.try_exists()? {
        fs::create_dir_all(dir)?;
        return Ok(true);
    }
    if !dir.is_dir() {
        return Err(StoreError::ExportNotDirectory(dir.display().to_string()));
    }
    let mut entries = fs::read_dir(dir)?;
    if entries.next().transpose()?.is_some() {
        return Err(StoreError::ExportDirectoryNotEmpty(
            dir.display().to_string(),
        ));
    }
    Ok(false)
}

/// Best-effort removal of files this call wrote before it failed.
fn discard_written(written: &[PathBuf], dir: &Path, created: bool) {
    for path in written {
        let _ = fs::remove_file(path);
    }
    if created {
        // Only succeeds while no pre-existing entry remains; a pre-existing
        // empty directory is left alone.
        let _ = fs::remove_dir(dir);
    }
}

fn write_new_file(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file_mut().sync_all()?;
    publish_new(temporary, path)
}

fn publish_new(temporary: tempfile::NamedTempFile, path: &Path) -> Result<(), StoreError> {
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(StoreError::ExportExists(path.display().to_string()))
        }
        Err(error) => Err(StoreError::Io(error.error)),
    }
}

fn fallback_body(item: &Item) -> String {
    item.url
        .as_deref()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or(&item.title)
        .to_string()
}

/// The sanitised, bounded, index-prefixed filename for one item.
fn markdown_filename(index: usize, title: &str) -> String {
    let prefix = format!("{index:04}-");
    let max_slug = MAX_FILENAME_BYTES.saturating_sub(prefix.len() + MARKDOWN_EXTENSION.len());
    let mut slug = slugify(title);
    if slug.len() > max_slug {
        slug.truncate(max_slug);
        slug = slug.trim_end_matches('-').to_string();
    }
    if slug.is_empty() {
        slug = FALLBACK_SLUG.to_string();
    }
    format!("{prefix}{slug}{MARKDOWN_EXTENSION}")
}

/// Lowercase ASCII alphanumerics with single hyphens between runs.
fn slugify(title: &str) -> String {
    let mut slug = String::with_capacity(title.len());
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.trim_matches('-').to_string()
}

fn render_markdown(item: &Item, section: Option<&str>, body: &str) -> String {
    let mut document = String::new();
    document.push_str("---\n");
    let _ = writeln!(document, "id: {}", yaml_scalar(&item.id.to_string()));
    let _ = writeln!(document, "url: {}", optional_scalar(item.url.as_deref()));
    let _ = writeln!(document, "title: {}", yaml_scalar(&item.title));
    let _ = writeln!(document, "medium: {}", yaml_scalar(medium_str(item.medium)));
    let _ = writeln!(document, "section: {}", optional_scalar(section));
    let _ = writeln!(document, "state: {}", yaml_scalar(state_str(item.state)));
    let _ = writeln!(
        document,
        "est_minutes: {}",
        item.est_minutes
            .map_or_else(|| "null".to_string(), |minutes| minutes.to_string())
    );
    let _ = writeln!(document, "progress: {}", item.progress);
    let _ = writeln!(
        document,
        "added_at: {}",
        yaml_scalar(&ts_to_text(item.added_at))
    );
    document.push_str("---\n\n");
    document.push_str(body.trim_end_matches('\n'));
    document.push('\n');
    document
}

fn optional_scalar(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_string(), yaml_scalar)
}

/// Render a YAML double-quoted string, escaping quotes, backslashes and controls.
fn yaml_scalar(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

const fn medium_str(medium: Medium) -> &'static str {
    match medium {
        Medium::Article => "article",
        Medium::Paper => "paper",
        Medium::Video => "video",
        Medium::Book => "book",
        Medium::Project => "project",
    }
}

const fn state_str(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;
    use std::path::Path;

    use lestuds_core::{Item, ItemId, Medium, NewItem};
    use time::OffsetDateTime;

    use super::{discard_written, write_new_file};
    use crate::{ExportOptions, Store, StoreError};

    fn seeded_store(path: &Path) -> Store {
        let mut store = Store::open(path).expect("open store");
        store.migrate().expect("migrate");
        for index in 0..3 {
            let item = Item::new(
                ItemId::new(),
                NewItem {
                    url: None,
                    title: format!("Note {index}"),
                    medium: Medium::Project,
                    section_id: None,
                    est_minutes: None,
                },
                OffsetDateTime::UNIX_EPOCH,
            )
            .expect("item");
            store.insert_item(&item).expect("insert");
        }
        store
    }

    #[test]
    fn discard_written_removes_files_and_a_directory_it_created() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("created");
        fs::create_dir(&dir).expect("created directory");
        let first = dir.join("0001-a.md");
        let second = dir.join("0002-b.md");
        fs::write(&first, b"a").expect("first file");
        fs::write(&second, b"b").expect("second file");

        discard_written(&[first, second], &dir, true);

        assert!(!dir.exists(), "the created directory must be removed");
    }

    #[test]
    fn discard_written_leaves_a_preexisting_directory_but_empties_it() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("existing");
        fs::create_dir(&dir).expect("existing directory");
        let file = dir.join("0001-a.md");
        fs::write(&file, b"a").expect("written file");

        discard_written(&[file], &dir, false);

        assert!(dir.is_dir(), "a pre-existing directory must survive");
        assert_eq!(
            fs::read_dir(&dir).expect("read directory").count(),
            0,
            "the partial files must be removed"
        );
    }

    #[test]
    fn a_failure_after_some_files_removes_the_partial_markdown_set() {
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path().join("created").join("markdown");
        let store = seeded_store(&temp.path().join("t.db"));
        let mut writes = 0;

        let error = store
            .export_markdown_with(&dir, |path, bytes| {
                writes += 1;
                if writes == 3 {
                    return Err(StoreError::Io(io::Error::other("forced write failure")));
                }
                write_new_file(path, bytes)
            })
            .expect_err("the third write must fail the export");

        assert!(
            error.to_string().contains("forced write failure"),
            "unexpected error: {error}"
        );
        assert_eq!(writes, 3, "two files were written before the failure");
        assert!(
            !dir.exists(),
            "the partial set and the directory created for it must be removed"
        );
        assert!(
            dir.parent().is_some_and(std::path::Path::is_dir),
            "ancestors created by create_dir_all are documented leftovers"
        );
    }

    #[test]
    fn markdown_export_accepts_the_same_options_as_json() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = seeded_store(&temp.path().join("t.db"));
        let dir = temp.path().join("markdown");
        let summary = store
            .export_markdown(&dir, ExportOptions { include_text: true })
            .expect("markdown export");
        assert_eq!(summary.items, 3);
        assert_eq!(summary.files, 3);
    }
}
