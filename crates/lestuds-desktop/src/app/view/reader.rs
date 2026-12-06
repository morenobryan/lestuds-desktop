//! The Reader screen.

use serde::Serialize;

use super::Segment;
use crate::app::flow_delete::DeleteScope;
use crate::app::AppState;
use crate::reader_document::Block;
use crate::theme::layout::READER_LINE_HEIGHT_FACTOR;
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};

/// Where to put the scroll position back, and when to do it.
///
/// The front end scrolls once per new `token`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreView {
    /// Changes each time a restore is wanted.
    pub token: u64,
    /// The saved position, `0.0..=1.0`.
    pub fraction: f64,
}

/// Everything the Reader screen draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderView {
    /// The item.
    pub id: String,
    /// `"ARTICLE · 12 MIN · 40% READ"`.
    pub meta_caps: String,
    /// `"Article · 12 min · 40% read"` for the side column.
    pub side_meta: String,
    /// The title.
    pub title: String,
    /// The document.
    pub blocks: Vec<Block>,
    /// Shown when there are no blocks.
    pub empty_message: Option<String>,
    /// Reading progress, `0.0..=1.0`.
    pub progress: f64,
    /// Body size in points.
    pub font_points: f32,
    /// Line height in points.
    pub line_height: f32,
    /// Column width in points.
    pub column_width: f32,
    /// S / M / L.
    pub font_options: Vec<Segment>,
    /// N / M / W.
    pub width_options: Vec<Segment>,
    /// A pending scroll restore.
    pub restore: Option<RestoreView>,
    /// The key legend lines.
    pub key_lines: Vec<String>,
    /// `"← Bench"`.
    pub back_label: String,
    /// `"Mark done"`.
    pub done_label: String,
    /// The header's Delete button and its confirmation.
    pub delete: super::DeleteControl,
    /// `"End of article"`, the footer line after the last block; absent unless the body loaded.
    pub end_line: Option<String>,
    /// `"TEXT"`, over the size segments.
    pub text_caps: String,
    /// `"WIDTH"`, over the width segments.
    pub width_caps: String,
    /// `"ON THE BENCH"`, the side column heading.
    pub side_caps: String,
    /// `"KEYS"`, the key legend heading.
    pub keys_caps: String,
    /// `"[image: "`; the alt text follows.
    pub image_prefix: String,
    /// `"]"`, closing the image placeholder.
    pub image_suffix: String,
}

const fn font_name(size: ReaderFontSize) -> &'static str {
    match size {
        ReaderFontSize::Small => "Small",
        ReaderFontSize::Medium => "Medium",
        ReaderFontSize::Large => "Large",
    }
}

pub(super) fn font_segments(current: ReaderFontSize, full_labels: bool) -> Vec<Segment> {
    ReaderFontSize::ALL
        .into_iter()
        .map(|size| {
            let value = match size {
                ReaderFontSize::Small => "s",
                ReaderFontSize::Medium => "m",
                ReaderFontSize::Large => "l",
            };
            let label = if full_labels {
                font_name(size)
            } else {
                size.label()
            };
            let segment = Segment::new(label, size == current, value);
            // Compact letters need their full name on hover; full labels do not.
            if full_labels {
                segment
            } else {
                segment.with_help(format!("{} text", font_name(size)))
            }
        })
        .collect()
}

pub(super) fn width_segments(current: ReaderLineWidth, short_labels: bool) -> Vec<Segment> {
    ReaderLineWidth::ALL
        .into_iter()
        .map(|width| {
            let value = match width {
                ReaderLineWidth::Narrow => "narrow",
                ReaderLineWidth::Medium => "medium",
                ReaderLineWidth::Wide => "wide",
            };
            let label = if short_labels {
                width.label().chars().take(1).collect::<String>()
            } else {
                width.label().to_owned()
            };
            let segment = Segment::new(label, width == current, value);
            if short_labels {
                segment.with_help(format!("{} column", width.label()))
            } else {
                segment
            }
        })
        .collect()
}

impl AppState {
    pub(super) fn reader_view(&self) -> Option<ReaderView> {
        let controller = &self.controller;
        let snapshot = controller.reader()?;
        let medium = format!("{:?}", snapshot.item.medium);
        let estimate = snapshot
            .item
            .est_minutes
            .map_or_else(|| "~".to_owned(), |minutes| format!("{minutes} min"));
        let progress = controller.reader_progress().unwrap_or(snapshot.progress);
        let meta = format!("{medium} · {estimate} · {:.0}% read", progress * 100.0);
        let font = controller.reader_font_size();
        let width = controller.reader_line_width();
        let blocks = snapshot.document.blocks.clone();
        let end_line = (!blocks.is_empty()).then(|| "End of article".to_owned());
        let empty_message = blocks.is_empty().then(|| {
            if snapshot.has_content {
                "This article has no readable blocks."
            } else {
                "Extraction is still pending. The text will appear when it finishes."
            }
            .to_owned()
        });
        Some(ReaderView {
            id: snapshot.item.id.to_string(),
            meta_caps: meta.to_uppercase(),
            side_meta: meta,
            title: snapshot.item.title.clone(),
            blocks,
            empty_message,
            progress,
            font_points: font.points(),
            line_height: font.points() * READER_LINE_HEIGHT_FACTOR,
            column_width: width.points(),
            font_options: font_segments(font, false),
            width_options: width_segments(width, true),
            restore: self.reader_restore(),
            key_lines: [
                "− / +  text size",
                "[ / ]  width",
                "x  mark done",
                "⌫  delete",
            ]
            .iter()
            .map(|line| (*line).to_owned())
            .collect(),
            back_label: "← Bench".to_owned(),
            done_label: "Mark done".to_owned(),
            delete: self.delete_control(DeleteScope::Reader, snapshot.item.id),
            end_line,
            text_caps: "TEXT".to_owned(),
            width_caps: "WIDTH".to_owned(),
            side_caps: "ON THE BENCH".to_owned(),
            keys_caps: "KEYS".to_owned(),
            image_prefix: "[image: ".to_owned(),
            image_suffix: "]".to_owned(),
        })
    }

    /// The pending scroll restore for the open article.
    ///
    /// Only a restore recorded for the article that is open counts; a stale one
    /// for another item is ignored.
    pub(crate) fn reader_restore(&self) -> Option<RestoreView> {
        let restore = self.restore()?;
        (self.controller.reader_id() == Some(restore.item)).then_some(RestoreView {
            token: restore.token,
            fraction: restore.fraction,
        })
    }
}
