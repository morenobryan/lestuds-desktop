-- State-filtered lists order by (updated_at DESC, id DESC); this index serves both the
-- filter and the order, so no scan and no temporary b-tree.
CREATE INDEX items_state_updated ON items (state, updated_at DESC, id DESC);
