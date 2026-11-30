CREATE INDEX IF NOT EXISTS idx_urls_crawl_cursor ON urls(crawl_id);
CREATE INDEX IF NOT EXISTS idx_headings_url_level_ordinal ON headings(url_id, level, ordinal);
CREATE INDEX IF NOT EXISTS idx_canonicals_url_ordinal ON canonicals(url_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_url_id);
CREATE INDEX IF NOT EXISTS idx_issues_url ON issue_occurrences(url_id);
CREATE INDEX IF NOT EXISTS idx_fetches_url_latest ON fetches(url_id, attempt DESC, fetched_at DESC);
