use crate::db::{Database, Result};
use serde_json::{Value, json};

impl Database {
    pub fn delete_crawls(&self, crawl: Option<&str>) -> Result<Value> {
        let bind = [json!(crawl)];
        self.transaction(|| {
            let chosen = "SELECT id FROM crawls WHERE ?1 IS NULL OR id=?1";
            let selected = self.query(&format!("{chosen} ORDER BY rowid"), &bind)?;
            if crawl.is_some() && selected.is_empty() {
                return Err("Crawl does not exist".into());
            }
            if !self.query(&format!("SELECT 1 FROM crawls WHERE id IN ({chosen}) AND state IN ('running','stopping') UNION ALL SELECT 1 FROM url_claims WHERE crawl_id IN ({chosen}) LIMIT 1"), &bind)?.is_empty() {
                return Err("Stop or pause the crawl and wait for active requests before deleting it.".into());
            }
            let urls = format!("SELECT id FROM urls WHERE crawl_id IN ({chosen})");
            for (table, column, parent) in [
                ("response_headers", "fetch_id", "fetches"),
                ("redirects", "fetch_id", "fetches"),
                ("sitemap_entries", "sitemap_id", "sitemaps"),
                ("robots_rules", "robots_file_id", "robots_files"),
            ] {
                self.execute(&format!("DELETE FROM {table} WHERE {column} IN (SELECT id FROM {parent} WHERE crawl_id IN ({chosen}))"), &bind)?;
            }
            for table in ["crawl_page_chunks", "page_metadata", "headings", "images", "directives", "canonicals", "content_fingerprints", "custom_extraction_values", "custom_search_values"] {
                self.execute(&format!("DELETE FROM {table} WHERE url_id IN ({urls})"), &bind)?;
            }
            for table in ["fetches", "url_discoveries", "url_claims", "links", "resource_refs", "sitemaps", "robots_files", "issue_occurrences", "crawl_events", "exports", "crawl_settings", "urls"] {
                self.execute(&format!("DELETE FROM {table} WHERE crawl_id IN ({chosen})"), &bind)?;
            }
            self.execute("DELETE FROM crawls WHERE ?1 IS NULL OR id=?1", &bind)?;
            Ok(json!({"count":selected.len(),"crawlId":crawl}))
        })
    }
}
