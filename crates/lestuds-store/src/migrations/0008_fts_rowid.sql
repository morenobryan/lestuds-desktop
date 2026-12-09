-- Full-text maintenance by point lookup. `item_fts` was keyed by an UNINDEXED `item_id`
-- column, so every delete/update/snapshot scanned the whole FTS table. It is now keyed by
-- an integer rowid taken from `item_fts_map`.
--
-- `items` has a TEXT primary key, so its implicit rowid is not stable across VACUUM (and
-- VACUUM INTO backups) and cannot key the index. The map owns a stable AUTOINCREMENT key
-- instead (never reused), unique per item and removed with it.
CREATE TABLE item_fts_map (
    key     INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id TEXT NOT NULL UNIQUE REFERENCES items (id) ON DELETE CASCADE
);

-- Keep the old rowid order so equal-score hits keep their order; the newest row wins if an
-- item somehow had several; rows with no item are dropped.
INSERT INTO item_fts_map (item_id)
SELECT f.item_id FROM item_fts AS f
WHERE f.rowid IN (SELECT max(rowid) FROM item_fts GROUP BY item_id)
  AND EXISTS (SELECT 1 FROM items WHERE items.id = f.item_id)
ORDER BY f.rowid;

CREATE VIRTUAL TABLE item_fts_new USING fts5 (title, body);
-- Copy the indexed text as is: it already went through the same body processing.
INSERT INTO item_fts_new (rowid, title, body)
SELECT m.key, f.title, f.body
FROM item_fts_map AS m JOIN item_fts AS f ON f.item_id = m.item_id
WHERE f.rowid IN (SELECT max(rowid) FROM item_fts GROUP BY item_id);

DROP TABLE item_fts;
ALTER TABLE item_fts_new RENAME TO item_fts;
