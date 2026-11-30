-- Contextual result filters and header columns query stored evidence in workers.
CREATE INDEX IF NOT EXISTS idx_page_metadata_title ON page_metadata(title, url_id);
CREATE INDEX IF NOT EXISTS idx_page_metadata_description ON page_metadata(meta_description, url_id);
CREATE INDEX IF NOT EXISTS idx_response_headers_fetch_name ON response_headers(fetch_id, name);
CREATE INDEX IF NOT EXISTS idx_sitemap_entries_url_source ON sitemap_entries(url, sitemap_id);
