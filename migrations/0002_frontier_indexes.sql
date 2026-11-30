CREATE INDEX IF NOT EXISTS idx_frontier_order ON urls(crawl_id, state, depth, first_discovery_at);
CREATE INDEX IF NOT EXISTS idx_claims_crawl ON url_claims(crawl_id);
CREATE INDEX IF NOT EXISTS idx_redirects_fetch ON redirects(fetch_id, hop);
