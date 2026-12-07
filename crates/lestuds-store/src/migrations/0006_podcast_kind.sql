-- 0006_podcast_kind.sql — a seventh kind: Podcast. The same rebuild as 0005, with
-- 'podcast' added to both CHECK lists.
--
-- REBUILD MIGRATION. `items.medium` and `suggestions.medium` carry a CHECK constraint that
-- SQLite cannot alter, so both tables are rebuilt with the SQLite 12-step procedure
-- (https://sqlite.org/lang_altertable.html, "Making Other Kinds Of Table Schema Changes").
-- The runner sets `PRAGMA foreign_keys = OFF` before BEGIN (it cannot change inside a
-- transaction), runs `PRAGMA foreign_key_check` before COMMIT and restores it afterwards.
-- With foreign keys ON, `DROP TABLE items` would cascade-delete item_content, jobs and
-- restored_items and null suggestions.existing_item_id. Never run this file by hand with
-- foreign keys ON.
--
-- There are no triggers or views in the schema. Indexes are recreated by name below.

CREATE TABLE items_new (
    id                TEXT PRIMARY KEY,
    url               TEXT,
    url_key           TEXT UNIQUE,
    title             TEXT NOT NULL,
    byline            TEXT,
    site              TEXT,
    medium            TEXT NOT NULL CHECK (medium IN ('article', 'paper', 'video', 'book', 'project', 'course', 'podcast')),
    section_id        TEXT REFERENCES sections (id),
    est_minutes       INTEGER CHECK (est_minutes IS NULL OR est_minutes > 0),
    total_minutes     INTEGER,
    state             TEXT NOT NULL CHECK (state IN ('inbox', 'queued', 'reading', 'done', 'archived')),
    priority          REAL NOT NULL DEFAULT 1.0,
    progress          REAL NOT NULL DEFAULT 0.0 CHECK (progress BETWEEN 0.0 AND 1.0),
    position_hint     TEXT,
    total_pages       INTEGER,
    snoozed_until     TEXT,
    extraction_status TEXT NOT NULL CHECK (extraction_status IN ('pending', 'ok', 'failed', 'manual')),
    word_count        INTEGER,
    notes             TEXT,
    added_at          TEXT NOT NULL,
    last_opened_at    TEXT,
    started_at        TEXT,
    finished_at       TEXT,
    updated_at        TEXT NOT NULL,
    CHECK ((state = 'inbox') = (section_id IS NULL))
);

INSERT INTO items_new (
    id, url, url_key, title, byline, site, medium, section_id, est_minutes, total_minutes,
    state, priority, progress, position_hint, total_pages, snoozed_until, extraction_status,
    word_count, notes, added_at, last_opened_at, started_at, finished_at, updated_at
)
SELECT
    id, url, url_key, title, byline, site, medium, section_id, est_minutes, total_minutes,
    state, priority, progress, position_hint, total_pages, snoozed_until, extraction_status,
    word_count, notes, added_at, last_opened_at, started_at, finished_at, updated_at
FROM items;

DROP TABLE items;
ALTER TABLE items_new RENAME TO items;

CREATE INDEX items_lane ON items (section_id, state, priority);
CREATE INDEX items_updated ON items (updated_at);

CREATE TABLE suggestions_new (
    id               TEXT PRIMARY KEY,
    run_id           TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    section_id       TEXT NOT NULL REFERENCES sections (id),
    url              TEXT NOT NULL,
    url_key          TEXT NOT NULL,
    title            TEXT NOT NULL,
    medium           TEXT NOT NULL CHECK (medium IN ('article', 'paper', 'video', 'book', 'project', 'course', 'podcast')),
    est_minutes      INTEGER CHECK (est_minutes IS NULL OR est_minutes > 0),
    rationale        TEXT NOT NULL,
    source           TEXT,
    status           TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'rejected', 'duplicate')),
    existing_item_id TEXT REFERENCES items (id) ON DELETE SET NULL,
    created_at       TEXT NOT NULL,
    CHECK (existing_item_id IS NULL OR status IN ('duplicate', 'accepted'))
);

INSERT INTO suggestions_new (
    id, run_id, section_id, url, url_key, title, medium, est_minutes, rationale, source,
    status, existing_item_id, created_at
)
SELECT
    id, run_id, section_id, url, url_key, title, medium, est_minutes, rationale, source,
    status, existing_item_id, created_at
FROM suggestions;

DROP TABLE suggestions;
ALTER TABLE suggestions_new RENAME TO suggestions;

CREATE INDEX suggestions_status ON suggestions (status);
CREATE INDEX suggestions_section ON suggestions (section_id);
CREATE INDEX suggestions_run ON suggestions (run_id);
CREATE INDEX suggestions_url_key ON suggestions (url_key);
