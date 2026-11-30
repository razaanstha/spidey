-- Keep sitemap reconciliation and URL comparisons indexed.
CREATE INDEX IF NOT EXISTS idx_issues_url_rule_version ON issue_occurrences(url_id, rule_id, rule_version);
CREATE INDEX IF NOT EXISTS idx_sitemaps_crawl_type ON sitemaps(crawl_id, type);
CREATE INDEX IF NOT EXISTS idx_sitemap_entries_source_url ON sitemap_entries(sitemap_id, url);
CREATE INDEX IF NOT EXISTS idx_discoveries_crawl_source_raw ON url_discoveries(crawl_id, source, raw_target, url_id);
