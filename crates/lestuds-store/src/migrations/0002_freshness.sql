-- 0002_freshness.sql — M4 runs, suggestions and audit verdicts.

-- One execution of a configured refresh or audit command for a section.
CREATE TABLE runs (
    id             TEXT PRIMARY KEY,
    kind           TEXT NOT NULL CHECK (kind IN ('refresh', 'audit')),
    section_id     TEXT NOT NULL REFERENCES sections (id),
    status         TEXT NOT NULL CHECK (status IN ('running', 'finished', 'failed')),
    started_at     TEXT NOT NULL,
    finished_at    TEXT,
    log_excerpt    TEXT,
    proposal_count INTEGER NOT NULL DEFAULT 0 CHECK (proposal_count >= 0),
    CHECK ((status = 'running') = (finished_at IS NULL))
);

-- Proposals from a refresh run, awaiting human triage.
CREATE TABLE suggestions (
    id               TEXT PRIMARY KEY,
    run_id           TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    section_id       TEXT NOT NULL REFERENCES sections (id),
    url              TEXT NOT NULL,
    url_key          TEXT NOT NULL,
    title            TEXT NOT NULL,
    medium           TEXT NOT NULL CHECK (medium IN ('article', 'paper', 'video', 'book', 'project')),
    est_minutes      INTEGER CHECK (est_minutes IS NULL OR est_minutes > 0),
    rationale        TEXT NOT NULL,
    source           TEXT,
    status           TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'rejected', 'duplicate')),
    existing_item_id TEXT REFERENCES items (id) ON DELETE SET NULL,
    created_at       TEXT NOT NULL,
    CHECK (existing_item_id IS NULL OR status IN ('duplicate', 'accepted'))
);

-- Audit findings about existing items, awaiting human disposition.
CREATE TABLE verdicts (
    id              TEXT PRIMARY KEY,
    run_id          TEXT NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    item_id         TEXT NOT NULL,
    grade           TEXT NOT NULL CHECK (grade IN ('fresh', 'dated', 'superseded', 'broken')),
    reason          TEXT NOT NULL,
    replacement_url TEXT,
    proposed_action TEXT NOT NULL CHECK (proposed_action IN ('none', 'archive', 'delete', 'replace')),
    status          TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'dismissed')),
    created_at      TEXT NOT NULL,
    CHECK (proposed_action != 'replace' OR replacement_url IS NOT NULL)
);

-- Lookup and ordering indexes.
CREATE INDEX runs_status ON runs (status);
CREATE INDEX runs_kind_section ON runs (kind, section_id);
CREATE INDEX runs_section ON runs (section_id);
CREATE INDEX suggestions_status ON suggestions (status);
CREATE INDEX suggestions_section ON suggestions (section_id);
CREATE INDEX suggestions_run ON suggestions (run_id);
CREATE INDEX suggestions_url_key ON suggestions (url_key);
CREATE INDEX verdicts_status ON verdicts (status);
CREATE INDEX verdicts_run ON verdicts (run_id);
CREATE INDEX verdicts_item ON verdicts (item_id);
