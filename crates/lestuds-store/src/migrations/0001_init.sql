-- 0001_init.sql — M1 baseline schema.

-- Sections: user-defined lanes of the bench.
CREATE TABLE sections (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    name_key    TEXT NOT NULL UNIQUE,
    kind        TEXT NOT NULL CHECK (kind IN ('evergreen', 'fast-moving')),
    position    INTEGER NOT NULL,
    is_focus    INTEGER NOT NULL DEFAULT 0 CHECK (is_focus IN (0, 1)),
    archived_at TEXT
);

-- At most one section may be the focus lane.
CREATE UNIQUE INDEX one_focus ON sections (is_focus) WHERE is_focus = 1;

-- Items: one thing to get through.
CREATE TABLE items (
    id                TEXT PRIMARY KEY,
    url               TEXT,
    url_key           TEXT UNIQUE,
    title             TEXT NOT NULL,
    byline            TEXT,
    site              TEXT,
    medium            TEXT NOT NULL CHECK (medium IN ('article', 'paper', 'video', 'book', 'project')),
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

-- Stored extracted content, keyed by item.
CREATE TABLE item_content (
    item_id    TEXT PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
    html       TEXT NOT NULL,
    text       TEXT NOT NULL,
    word_count INTEGER NOT NULL
);

-- Full-text index over title plus extracted body.
CREATE VIRTUAL TABLE item_fts USING fts5 (item_id UNINDEXED, title, body);

-- Background work queue.
CREATE TABLE jobs (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    item_id     TEXT REFERENCES items (id) ON DELETE CASCADE,
    attempts    INTEGER NOT NULL DEFAULT 0,
    last_error  TEXT,
    run_after   TEXT NOT NULL,
    lease_until TEXT
);

-- Lookup and ordering indexes.
CREATE INDEX items_lane ON items (section_id, state, priority);
CREATE INDEX items_updated ON items (updated_at);
CREATE INDEX jobs_due ON jobs (run_after);
CREATE INDEX jobs_item_kind ON jobs (item_id, kind);
