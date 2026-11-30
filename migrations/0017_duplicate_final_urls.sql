-- Remove historical duplicate findings supported only by redirect aliases or stale bodies.
DELETE FROM issue_occurrences AS occurrence
WHERE occurrence.rule_id='content.duplicate' AND occurrence.rule_version='1'
  AND NOT EXISTS (
    SELECT 1 FROM urls own
    JOIN content_fingerprints own_hash ON own_hash.url_id=own.id
    JOIN fetches own_fetch ON own_fetch.id=(SELECT id FROM fetches WHERE url_id=own.id ORDER BY attempt DESC,rowid DESC LIMIT 1)
    JOIN content_fingerprints other_hash ON other_hash.content_hash=own_hash.content_hash AND other_hash.algorithm=own_hash.algorithm
    JOIN urls other ON other.id=other_hash.url_id AND other.crawl_id=own.crawl_id
    JOIN fetches other_fetch ON other_fetch.id=(SELECT id FROM fetches WHERE url_id=other.id ORDER BY attempt DESC,rowid DESC LIMIT 1)
    WHERE own.id=occurrence.url_id AND own.crawl_id=occurrence.crawl_id
      AND COALESCE(other.final_url,other.normalized_url)<>COALESCE(own.final_url,own.normalized_url)
      AND own_fetch.body_state='complete' AND other_fetch.body_state='complete'
  );
