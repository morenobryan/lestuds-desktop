-- 0003_undo_markers.sql — durable undo bookkeeping for just-captured items.

-- An item restored after a delete is no longer "just captured". The marker lives
-- in the database so every Store handle and process sees it; rows older than the
-- two-minute undo window are pruned opportunistically.
CREATE TABLE restored_items (
    item_id     TEXT PRIMARY KEY REFERENCES items (id) ON DELETE CASCADE,
    restored_at TEXT NOT NULL
);

-- The title extraction itself wrote (NULL when it left the title alone, for
-- example because the user had already renamed the item).
ALTER TABLE item_content ADD COLUMN extracted_title TEXT;
