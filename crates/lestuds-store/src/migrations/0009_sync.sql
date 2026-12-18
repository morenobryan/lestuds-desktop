-- 0009_sync.sql — change capture and bookkeeping for two-way sync (CloudKit on iOS and macOS).
--
-- Every write to a synced table, from any writer (the desktop app, the CLI, the local API,
-- MCP, the iPhone app), lands in `sync_outbox` through the triggers below, so no write path
-- needs editing. Applying remote records inserts a row in `sync_applying` first; every trigger
-- is guarded by `WHEN NOT EXISTS (SELECT 1 FROM sync_applying)`, so remote writes never echo.
--
-- NOTE for future rebuild migrations: `DROP TABLE items` / `sections` / `item_content` drops
-- their triggers. A rebuild must recreate them (the `sync_triggers_exist` test fails if not).

-- Records waiting to be sent. `kind` is section | item | progress | content; `id` is the
-- section or item uuid (progress and content records share their item's id).
-- `modified_at` is unix milliseconds. It rises by at least 1 on every re-queue of the same
-- record, so an acknowledgement for an older send can never clear a newer edit. `attempts`
-- counts permanent send failures; a record at the cap is parked until it is edited again.
CREATE TABLE sync_outbox (
    kind        TEXT NOT NULL CHECK (kind IN ('section', 'item', 'progress', 'content')),
    id          TEXT NOT NULL,
    modified_at INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    attempts    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (kind, id)
) WITHOUT ROWID;

CREATE INDEX sync_outbox_modified ON sync_outbox (modified_at);

-- CloudKit's encoded system fields (the change tag) of the last server version of a record,
-- as the base64 text the host handed over. The store never looks inside.
CREATE TABLE sync_records (
    kind          TEXT NOT NULL,
    id            TEXT NOT NULL,
    system_fields TEXT NOT NULL,
    PRIMARY KEY (kind, id)
) WITHOUT ROWID;

-- Key/value bookkeeping: the serialized sync-engine state, the "sync enabled" flag and the
-- last send and apply times.
CREATE TABLE sync_state (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- Incoming records that cannot be applied yet (an item whose lane has not arrived, progress
-- or content whose item has not arrived). Every apply retries them. A local write to the
-- same record (the triggers below) discards its deferred copy: the local edit is newer than
-- anything that was waiting, and replaying the old copy would overwrite it. `deferred_at` is when the
-- record first arrived (unix milliseconds); rows older than 30 days are discarded.
CREATE TABLE sync_deferred (
    kind        TEXT NOT NULL,
    id          TEXT NOT NULL,
    payload     TEXT NOT NULL,
    modified_at INTEGER NOT NULL,
    deferred_at INTEGER NOT NULL,
    PRIMARY KEY (kind, id)
) WITHOUT ROWID;

-- Lanes that lost a duplicate-name merge, and the lane that won. Records that still name the
-- loser (older item records, other devices) are filed under the winner.
CREATE TABLE sync_aliases (
    kind    TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id   TEXT NOT NULL,
    PRIMARY KEY (kind, from_id)
) WITHOUT ROWID;

-- One-row guard: present only while a remote apply runs inside its transaction.
CREATE TABLE sync_applying (
    one INTEGER PRIMARY KEY CHECK (one = 1)
);

-- sections ------------------------------------------------------------------------------

CREATE TRIGGER sync_sections_insert AFTER INSERT ON sections
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('section', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
END;

-- `name_key` is derived from `name` and is not synced.
CREATE TRIGGER sync_sections_update AFTER UPDATE OF name, kind, position, is_focus, archived_at, colour ON sections
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
    AND (NEW.name IS NOT OLD.name OR NEW.kind IS NOT OLD.kind
         OR NEW.position IS NOT OLD.position OR NEW.is_focus IS NOT OLD.is_focus
         OR NEW.archived_at IS NOT OLD.archived_at OR NEW.colour IS NOT OLD.colour)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('section', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
END;

CREATE TRIGGER sync_sections_delete AFTER DELETE ON sections
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('section', OLD.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 1, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 1, attempts = 0;
END;

-- items ---------------------------------------------------------------------------------

-- A new item queues its `item` record and its `progress` record.
CREATE TRIGGER sync_items_insert AFTER INSERT ON items
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('item', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('progress', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
END;

-- Reading on one device never overwrites a triage made on another: the reading columns
-- have their own record kind. `updated_at` (every write touches it), `url_key` (derived) and
-- `id` are in neither list.
CREATE TRIGGER sync_items_update_progress AFTER UPDATE OF progress, position_hint, last_opened_at ON items
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
    AND (NEW.progress IS NOT OLD.progress OR NEW.position_hint IS NOT OLD.position_hint
         OR NEW.last_opened_at IS NOT OLD.last_opened_at)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('progress', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
    DELETE FROM sync_deferred WHERE kind = 'progress' AND id = NEW.id;
END;

CREATE TRIGGER sync_items_update_item AFTER UPDATE OF
    url, title, byline, site, medium, section_id, est_minutes, total_minutes, state, priority,
    total_pages, snoozed_until, extraction_status, word_count, notes, added_at, started_at,
    finished_at ON items
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
    AND (NEW.url IS NOT OLD.url OR NEW.title IS NOT OLD.title OR NEW.byline IS NOT OLD.byline
         OR NEW.site IS NOT OLD.site OR NEW.medium IS NOT OLD.medium
         OR NEW.section_id IS NOT OLD.section_id OR NEW.est_minutes IS NOT OLD.est_minutes
         OR NEW.total_minutes IS NOT OLD.total_minutes OR NEW.state IS NOT OLD.state
         OR NEW.priority IS NOT OLD.priority OR NEW.total_pages IS NOT OLD.total_pages
         OR NEW.snoozed_until IS NOT OLD.snoozed_until
         OR NEW.extraction_status IS NOT OLD.extraction_status
         OR NEW.word_count IS NOT OLD.word_count OR NEW.notes IS NOT OLD.notes
         OR NEW.added_at IS NOT OLD.added_at OR NEW.started_at IS NOT OLD.started_at
         OR NEW.finished_at IS NOT OLD.finished_at)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('item', NEW.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
    DELETE FROM sync_deferred WHERE kind = 'item' AND id = NEW.id;
END;

-- Deleting an item queues tombstones for its `item` and `progress` records. Its `content`
-- tombstone comes from the `item_content` delete trigger below (the foreign key cascade fires
-- it), and only when the item had stored content.
CREATE TRIGGER sync_items_delete AFTER DELETE ON items
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('item', OLD.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 1, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 1, attempts = 0;
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('progress', OLD.id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 1, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 1, attempts = 0;
    DELETE FROM sync_deferred WHERE id = OLD.id AND kind IN ('item', 'progress', 'content');
END;

-- item_content ----------------------------------------------------------------------------

CREATE TRIGGER sync_content_insert AFTER INSERT ON item_content
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('content', NEW.item_id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
    DELETE FROM sync_deferred WHERE kind = 'content' AND id = NEW.item_id;
END;

CREATE TRIGGER sync_content_update AFTER UPDATE OF html, text, word_count, extracted_title ON item_content
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
    AND (NEW.html IS NOT OLD.html OR NEW.text IS NOT OLD.text
         OR NEW.word_count IS NOT OLD.word_count
         OR NEW.extracted_title IS NOT OLD.extracted_title)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('content', NEW.item_id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 0, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 0, attempts = 0;
    DELETE FROM sync_deferred WHERE kind = 'content' AND id = NEW.item_id;
END;

CREATE TRIGGER sync_content_delete AFTER DELETE ON item_content
WHEN NOT EXISTS (SELECT 1 FROM sync_applying)
BEGIN
    INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts)
    VALUES ('content', OLD.item_id, CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER), 1, 0)
    ON CONFLICT (kind, id) DO UPDATE SET
        modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1),
        deleted = 1, attempts = 0;
    DELETE FROM sync_deferred WHERE kind = 'content' AND id = OLD.item_id;
END;
