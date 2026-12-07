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
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use lestuds_core::{Item, ItemState, Medium, Section, SectionId};
use serde::Serialize;
use time::OffsetDateTime;

use crate::content::{content_on, Content};
use crate::error::StoreError;
use crate::items::{list_items_on, ts_to_text, ItemFilter};
use crate::sections::list_sections_on;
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

/// The versioned JSON document header, plus a streamed item array.
///
/// Exports use the store's one-snapshot reader: sections are read once and item
/// pages are streamed in keyset order, so memory stays bounded by one page of
/// item metadata plus one item's optional content.
#[derive(Debug, Serialize)]
struct ExportDocumentHeader {
    format: &'static str,
    version: u32,
    exported_at: String,
    sections: Vec<Section>,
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
    /// `list_items` keyset order (`updated_at DESC, id DESC`). Stored content is
    /// included only when [`ExportOptions::include_text`] is set. The token and
    /// configuration are never part of the document.
    ///
    /// All reads happen on one reader connection inside a single deferred
    /// transaction, so a concurrent write between item pages cannot make an item
    /// appear twice or disappear. Items are streamed page by page; memory is
    /// bounded by one page (500 items) of metadata plus one item's content.
    ///
    /// `path`'s parent directory must already exist, and `path` itself must not
    /// exist: an existing export is never overwritten. The file is written to a
    /// temporary sibling, synced, published without clobbering, and its parent
    /// directory is synced, so a failure leaves no partial destination.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::ExportExists`] if `path` already exists,
    /// [`StoreError::Export`] if the parent directory is missing or the document
    /// cannot be serialised, [`StoreError::Io`] if writing fails, or a query
    /// error from the snapshot read.
    pub fn export_json(
        &self,
        path: &Path,
        options: ExportOptions,
        now: OffsetDateTime,
    ) -> Result<ExportSummary, StoreError> {
        self.export_json_with_hook(path, options, now, |_| {})
    }

    /// The JSON export with a test seam invoked after each full page.
    fn export_json_with_hook<F>(
        &self,
        path: &Path,
        options: ExportOptions,
        now: OffsetDateTime,
        mut after_page: F,
    ) -> Result<ExportSummary, StoreError>
    where
        F: FnMut(&Self),
    {
        let parent = existing_parent(path)?;
        if path.try_exists()? {
            return Err(StoreError::ExportExists(path.display().to_string()));
        }
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        let (sections, items) = {
            let mut output = BufWriter::new(temporary.as_file_mut());
            let counts = self.with_snapshot(|conn| {
                let sections = list_sections_on(conn)?;
                write_json_header(&mut output, now, &sections)?;
                let mut filter = ItemFilter {
                    limit: EXPORT_PAGE_SIZE,
                    ..ItemFilter::default()
                };
                let mut written = 0_usize;
                let mut first = true;
                loop {
                    let page = list_items_on(conn, &filter)?;
                    for item in page.items {
                        let content = if options.include_text {
                            content_on(conn, item.id)?
                        } else {
                            None
                        };
                        write_json_item(&mut output, &ExportItem { item, content }, first)?;
                        first = false;
                        written += 1;
                    }
                    match page.next {
                        Some(cursor) => {
                            filter.cursor = Some(cursor);
                            after_page(self);
                        }
                        None => break,
                    }
                }
                output.write_all(b"\n  ]\n}\n")?;
                Ok((sections.len(), written))
            })?;
            output.flush()?;
            counts
        };
        temporary.as_file_mut().sync_all()?;
        publish_new(temporary, path)?;
        if let Err(error) = crate::backup::sync_directory(parent) {
            let _ = fs::remove_file(path);
            return Err(error);
        }
        Ok(ExportSummary {
            sections,
            items,
            files: 1,
        })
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
    /// Sections and item pages are read on one reader connection inside a
    /// single deferred transaction, and pages are streamed, so memory stays
    /// bounded by one page of items plus one item's content.
    ///
    /// Files are written through temporary siblings and published without
    /// clobbering, so a complete file is never observed half-written. If a file
    /// cannot be written, files already written by this call are removed; a
    /// directory this call created is removed too, while ancestors created by
    /// `create_dir_all` are left in place. The destination directory is synced
    /// after a complete set.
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
        let created = prepare_markdown_directory(dir)?;
        let mut written: Vec<PathBuf> = Vec::new();
        let result = self.with_snapshot(|conn| {
            let sections = list_sections_on(conn)?;
            let section_names: HashMap<SectionId, &str> = sections
                .iter()
                .map(|section| (section.id, section.name.as_str()))
                .collect();
            let mut filter = ItemFilter {
                limit: EXPORT_PAGE_SIZE,
                ..ItemFilter::default()
            };
            loop {
                let page = list_items_on(conn, &filter)?;
                for item in &page.items {
                    let content = content_on(conn, item.id)?;
                    let body = content
                        .as_ref()
                        .map_or_else(|| fallback_body(item), |content| content.text.clone());
                    let section = item
                        .section_id
                        .and_then(|id| section_names.get(&id).copied());
                    let document = render_markdown(item, section, &body);
                    let path = dir.join(markdown_filename(written.len() + 1, &item.title));
                    write(&path, document.as_bytes())?;
                    written.push(path);
                }
                match page.next {
                    Some(cursor) => filter.cursor = Some(cursor),
                    None => break,
                }
            }
            Ok(sections.len())
        });
        let sections = match result {
            Ok(count) => count,
            Err(error) => {
                discard_written(&written, dir, created);
                return Err(error);
            }
        };
        if let Err(error) = crate::backup::sync_directory(dir) {
            discard_written(&written, dir, created);
            return Err(error);
        }
        Ok(ExportSummary {
            sections,
            items: written.len(),
            files: written.len(),
        })
    }
}

/// Write the JSON header and open the streamed `items` array.
fn write_json_header(
    output: &mut impl std::io::Write,
    now: OffsetDateTime,
    sections: &[Section],
) -> Result<(), StoreError> {
    let header = ExportDocumentHeader {
        format: EXPORT_FORMAT,
        version: EXPORT_VERSION,
        exported_at: ts_to_text(now),
        sections: sections.to_vec(),
    };
    // Serialize the header once and replace its closing brace with the streamed
    // items member, so the sections array is written exactly once.
    let mut serialized = Vec::new();
    serde_json::to_writer_pretty(&mut serialized, &header)
        .map_err(|error| StoreError::Export(error.to_string()))?;
    let body =
        String::from_utf8(serialized).map_err(|error| StoreError::Export(error.to_string()))?;
    let trimmed = body.trim_end();
    let prefix = trimmed
        .strip_suffix('}')
        .ok_or_else(|| StoreError::Export("unexpected JSON header shape".to_string()))?;
    output.write_all(prefix.trim_end().as_bytes())?;
    output.write_all(b",\n  \"items\": [")?;
    Ok(())
}

/// Write one item entry, indented inside the streamed array.
fn write_json_item(
    output: &mut impl std::io::Write,
    entry: &ExportItem,
    first: bool,
) -> Result<(), StoreError> {
    let json = serde_json::to_string_pretty(entry)
        .map_err(|error| StoreError::Export(error.to_string()))?;
    if first {
        output.write_all(b"\n")?;
    } else {
        output.write_all(b",\n")?;
    }
    for (index, line) in json.lines().enumerate() {
        if index > 0 {
            output.write_all(b"\n")?;
        }
        output.write_all(b"    ")?;
        output.write_all(line.as_bytes())?;
    }
    Ok(())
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
        Medium::Course => "course",
        Medium::Podcast => "podcast",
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
    use serde_json::Value;
    use time::OffsetDateTime;

    use super::{discard_written, write_new_file};
    use crate::{ExportOptions, Store, StoreError};

    fn seeded_store(path: &Path) -> Store {
        seeded_store_with_items(path, 3).0
    }

    fn seeded_store_with_items(path: &Path, count: usize) -> (Store, Vec<ItemId>) {
        let mut store = Store::open(path).expect("open store");
        store.migrate().expect("migrate");
        let mut ids = Vec::with_capacity(count);
        for index in 0..count {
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
            ids.push(item.id);
        }
        (store, ids)
    }

    #[test]
    fn a_snapshot_export_cannot_skip_an_item_mutated_between_pages() {
        let temp = tempfile::tempdir().expect("tempdir");
        // More than one 500-item page; every item shares one timestamp, so the
        // smallest UUID is on the final page of the keyset order.
        let (store, ids) = seeded_store_with_items(&temp.path().join("t.db"), 501);
        let target = ids
            .iter()
            .min_by_key(|id| uuid::Uuid::from(**id))
            .copied()
            .expect("at least one item");
        let output = temp.path().join("out");
        fs::create_dir(&output).expect("output directory");
        let path = output.join("export.json");
        let later = OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(60);
        let mut mutated = false;

        let summary = store
            .export_json_with_hook(
                &path,
                ExportOptions::default(),
                OffsetDateTime::UNIX_EPOCH,
                |store| {
                    if mutated {
                        return;
                    }
                    mutated = true;
                    // Re-stamp an item that has not been read yet, as a
                    // concurrent writer would. Without one snapshot the item
                    // jumps ahead of the cursor and is never fetched.
                    store
                        .update_metadata(
                            target,
                            &crate::MetadataPatch {
                                notes: Some(Some("changed between pages".to_string())),
                                ..crate::MetadataPatch::default()
                            },
                            later,
                        )
                        .expect("mutate an unread item");
                },
            )
            .expect("snapshot export");

        assert!(mutated, "the seam must run between pages");
        assert_eq!(summary.items, 501);
        let document: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read export"))
                .expect("parse export");
        let exported = document["items"].as_array().expect("items array");
        assert_eq!(exported.len(), 501, "no item may be omitted");
        let exported_ids: std::collections::BTreeSet<String> = exported
            .iter()
            .map(|entry| entry["item"]["id"].as_str().expect("id").to_string())
            .collect();
        assert_eq!(exported_ids.len(), 501);
        assert!(
            exported_ids.contains(&target.to_string()),
            "the item mutated between pages must still be exported"
        );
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
