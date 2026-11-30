CREATE TABLE IF NOT EXISTS resource_refs (
  id TEXT PRIMARY KEY, crawl_id TEXT NOT NULL, source_url_id TEXT NOT NULL,
  target_url_id TEXT, raw_target TEXT NOT NULL, normalized_target TEXT NOT NULL,
  kind TEXT NOT NULL, fragment TEXT
);
CREATE INDEX IF NOT EXISTS idx_resource_refs_source ON resource_refs(source_url_id);
CREATE INDEX IF NOT EXISTS idx_resource_refs_target ON resource_refs(target_url_id);
