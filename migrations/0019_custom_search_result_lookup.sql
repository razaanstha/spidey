-- Look up the custom search counts associated with a crawled URL.
CREATE INDEX IF NOT EXISTS idx_custom_search_values_url ON custom_search_values(url_id, rule_id);
