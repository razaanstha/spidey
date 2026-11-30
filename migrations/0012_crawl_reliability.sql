CREATE TABLE crawl_page_chunks (
  url_id TEXT NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
  claim_token TEXT NOT NULL,
  chunk_index INTEGER NOT NULL CHECK(chunk_index >= 0),
  data TEXT NOT NULL,
  PRIMARY KEY(url_id, claim_token, chunk_index)
);

UPDATE page_metadata SET indexability = 'non_indexable', indexability_reason = 'HTTP ' || (
  SELECT f.status FROM fetches f WHERE f.url_id = page_metadata.url_id ORDER BY f.attempt DESC, f.rowid DESC LIMIT 1
) WHERE indexability = 'indexable' AND (
  SELECT f.status FROM fetches f WHERE f.url_id = page_metadata.url_id ORDER BY f.attempt DESC, f.rowid DESC LIMIT 1
) NOT BETWEEN 200 AND 299;

-- Scope persists across comma-separated directives in one header field.
-- Numeric/image-preview directives contain colons but do not change bot scope.
WITH tokens AS MATERIALIZED (
  SELECT h.rowid AS header_id, h.fetch_id, CAST(t.key AS INTEGER) AS position,
    trim(t.value, ' ' || char(9) || char(10) || char(13)) AS token
  FROM response_headers h,
    json_each('[' || replace(json_quote(lower(h.value)), ',', '","') || ']') t
  WHERE lower(h.name) = 'x-robots-tag'
), directives AS MATERIALIZED (
  SELECT *,
    CASE WHEN instr(token, ':') > 0 THEN trim(substr(token, 1, instr(token, ':') - 1)) END AS prefix,
    CASE WHEN instr(token, ':') > 0 THEN trim(substr(token, instr(token, ':') + 1)) ELSE token END AS rule
  FROM tokens
), noindex_urls AS MATERIALIZED (
  SELECT DISTINCT f.url_id
  FROM directives d JOIN fetches f ON f.id = d.fetch_id
  WHERE d.rule IN ('noindex', 'none')
    AND (d.prefix IS NULL OR d.prefix NOT IN ('unavailable_after', 'max-snippet', 'max-image-preview', 'max-video-preview'))
    AND coalesce((
      SELECT scope.prefix FROM directives scope
      WHERE scope.header_id = d.header_id AND scope.position <= d.position
        AND scope.prefix NOT IN ('unavailable_after', 'max-snippet', 'max-image-preview', 'max-video-preview')
      ORDER BY scope.position DESC LIMIT 1
    ), 'googlebot') = 'googlebot'
    AND f.id = (
      SELECT latest.id FROM fetches latest WHERE latest.url_id = f.url_id
      ORDER BY latest.attempt DESC, latest.rowid DESC LIMIT 1
    )
)
UPDATE page_metadata SET indexability = 'non_indexable', indexability_reason = 'X-Robots-Tag noindex'
WHERE indexability = 'indexable' AND url_id IN (SELECT url_id FROM noindex_urls);
