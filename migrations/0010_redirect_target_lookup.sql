-- Match internal links through redirect aliases during sitemap reconciliation.
CREATE INDEX IF NOT EXISTS idx_urls_crawl_final ON urls(crawl_id, final_url);
