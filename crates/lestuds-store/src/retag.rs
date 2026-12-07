//! Changing an item's lane or kind after capture.

use lestuds_core::{ItemId, ItemState, Medium, SectionId};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use time::OffsetDateTime;

use crate::error::StoreError;
use crate::items::{get_item_on, medium_str, ts_to_text};
use crate::jobs::{enqueue_job_on, JobKind, DEAD_RUN_AFTER};
use crate::{lock, Store};

impl Store {
    /// Move a queued or reading item to another live lane.
    ///
    /// State, priority, estimate and progress are kept. Choosing the lane the
    /// item is already in changes nothing. Returns whether the item moved.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::RefileNotAllowed`] if it is not queued or reading,
    /// [`StoreError::InvalidSection`] if the lane is unknown or archived, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn refile_item(
        &self,
        id: ItemId,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if !matches!(item.state, ItemState::Queued | ItemState::Reading) {
            return Err(StoreError::RefileNotAllowed(item.state));
        }
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sections WHERE id = ?1 AND archived_at IS NULL)",
            [section.to_string()],
            |row| row.get(0),
        )?;
        if !live {
            return Err(StoreError::InvalidSection);
        }
        if item.section_id == Some(section) {
            return Ok(false);
        }
        tx.execute(
            "UPDATE items SET section_id = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
            params![id.to_string(), section.to_string(), ts_to_text(now)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Change an item's kind.
    ///
    /// Switching to an article or paper that has a URL but no extracted content
    /// queues extraction; switching to a video, book, project, course or podcast settles a
    /// pending or failed extraction as manual and cancels its live job.
    /// Otherwise extraction status and content are left alone. Returns whether
    /// the kind changed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::MediumNeedsUrl`] if the new kind needs a URL the item
    /// lacks, or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_medium(
        &self,
        id: ItemId,
        medium: Medium,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if item.medium == medium {
            return Ok(false);
        }
        let fetchable = matches!(medium, Medium::Article | Medium::Paper);
        if (fetchable || medium == Medium::Video) && item.url.is_none() {
            return Err(StoreError::MediumNeedsUrl);
        }
        let key = id.to_string();
        let now_text = ts_to_text(now);
        tx.execute(
            "UPDATE items SET medium = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
            params![key, medium_str(medium), now_text],
        )?;
        if fetchable {
            let has_content: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM item_content WHERE item_id = ?1)",
                [&key],
                |row| row.get(0),
            )?;
            if !has_content {
                tx.execute(
                    "UPDATE items SET extraction_status = 'pending' \
                     WHERE id = ?1 AND extraction_status IN ('manual', 'failed')",
                    [&key],
                )?;
                let pending: bool = tx.query_row(
                    "SELECT extraction_status = 'pending' FROM items WHERE id = ?1",
                    [&key],
                    |row| row.get(0),
                )?;
                let live_job: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                         AND run_after != ?2",
                        params![key, DEAD_RUN_AFTER],
                        |row| row.get(0),
                    )
                    .optional()?;
                if pending && live_job.is_none() {
                    enqueue_job_on(&tx, JobKind::Extract, id, now)?;
                }
            }
        } else {
            let settled = tx.execute(
                "UPDATE items SET extraction_status = 'manual' \
                 WHERE id = ?1 AND extraction_status IN ('pending', 'failed')",
                [&key],
            )?;
            if settled != 0 {
                tx.execute(
                    "DELETE FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                     AND run_after != ?2",
                    params![key, DEAD_RUN_AFTER],
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }
}
