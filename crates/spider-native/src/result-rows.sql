WITH result_rows AS (
      SELECT u.rowid AS cursorRow, 11 AS hop, u.id, u.state AS urlState, f.status, COALESCE(pm.indexability, 'unknown') AS indexability,
        f.content_type AS contentType, u.depth, __RESULT_URL__ AS url, pm.title,
        pm.meta_description AS description, (SELECT value FROM headings WHERE url_id = u.id AND level = 1 ORDER BY ordinal LIMIT 1) AS h1,
        (SELECT target FROM canonicals WHERE url_id = u.id ORDER BY ordinal LIMIT 1) AS canonical, COALESCE(pm.word_count, 0) AS wordCount,
        ((SELECT COUNT(*) FROM links WHERE target_url_id = u.id) + (SELECT COUNT(*) FROM resource_refs WHERE target_url_id = u.id)) AS inlinks,
        f.response_time_ms AS responseTimeMs, COALESCE(f.size_bytes, 0) AS sizeBytes, COALESCE(f.size_state, 'unknown') AS sizeState, COALESCE(f.body_state, 'complete') AS bodyState,
        (SELECT COUNT(*) FROM issue_occurrences WHERE url_id = u.id) AS issueCount
      FROM urls u LEFT JOIN fetches f ON f.id = (SELECT id FROM fetches WHERE url_id = u.id ORDER BY attempt DESC, fetched_at DESC LIMIT 1)
      LEFT JOIN page_metadata pm ON pm.url_id = u.id WHERE u.crawl_id = ?
        AND (u.state = 'failed' OR f.id IS NULL OR NOT EXISTS (SELECT 1 FROM redirects result_redirects WHERE result_redirects.fetch_id = f.id)
          OR NOT EXISTS (SELECT 1 FROM urls result_owner WHERE result_owner.crawl_id = u.crawl_id
            AND result_owner.normalized_url = COALESCE(u.final_url, u.normalized_url) AND result_owner.id <> u.id))
      UNION ALL
      SELECT u.rowid AS cursorRow, redirect.hop, u.id, u.state AS urlState, redirect.status, 'non_indexable', NULL, u.depth, redirect.from_url,
        NULL, NULL, NULL, NULL, 0,
        CASE WHEN redirect.hop = 1 THEN ((SELECT COUNT(*) FROM links WHERE target_url_id = u.id) + (SELECT COUNT(*) FROM resource_refs WHERE target_url_id = u.id)) ELSE 0 END,
        NULL, 0, 'unknown', 'skipped', 0
      FROM urls u JOIN fetches f ON f.id = (SELECT id FROM fetches WHERE url_id = u.id ORDER BY attempt DESC, fetched_at DESC LIMIT 1)
      JOIN redirects redirect ON redirect.fetch_id = f.id WHERE u.crawl_id = ?
        AND NOT EXISTS (SELECT 1 FROM urls result_owner WHERE result_owner.crawl_id = u.crawl_id
          AND result_owner.normalized_url = redirect.from_url AND result_owner.id <> u.id)
    )
