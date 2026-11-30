-- Sitemap declarations belong to the crawl root, including discovery retried on resume.
CREATE INDEX IF NOT EXISTS idx_discoveries_parent_url ON url_discoveries(parent_url_id,url_id);
UPDATE url_discoveries AS discovery SET parent_url_id=(
  SELECT id FROM urls WHERE crawl_id=discovery.crawl_id AND depth=0 ORDER BY rowid LIMIT 1
) WHERE source='sitemap' AND EXISTS(SELECT 1 FROM urls WHERE crawl_id=discovery.crawl_id AND depth=0);
-- The database worker then reconciles all reachable depths breadth-first in this transaction.
