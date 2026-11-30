-- A saved definition can be deleted while its historical crawl results remain.
-- Freeze labels for any earlier imported results that predate crawl rule snapshots.
INSERT INTO crawl_settings (crawl_id, settings_json)
SELECT c.id, json_object('customRuleMetadata', json_group_array(json(rule)))
FROM crawls c
JOIN (
  SELECT DISTINCT u.crawl_id, json_object('id', d.id, 'name', d.name, 'kind', 'extraction', 'ordinal', d.ordinal) AS rule
  FROM custom_extraction_values v JOIN custom_extractors d ON d.id=v.extractor_id JOIN urls u ON u.id=v.url_id
  UNION ALL
  SELECT DISTINCT u.crawl_id, json_object('id', d.id, 'name', d.name, 'kind', 'search', 'ordinal', d.ordinal, 'expectation', d.expectation)
  FROM custom_search_values v JOIN custom_search_rules d ON d.id=v.rule_id JOIN urls u ON u.id=v.url_id
) legacy ON legacy.crawl_id=c.id
WHERE true
GROUP BY c.id
ON CONFLICT(crawl_id) DO UPDATE SET settings_json=json_set(crawl_settings.settings_json, '$.customRuleMetadata', json(excluded.settings_json->'$.customRuleMetadata'))
WHERE json_valid(crawl_settings.settings_json)
  AND json_type(crawl_settings.settings_json, '$.customRules') IS NULL
  AND json_type(crawl_settings.settings_json, '$.customRuleMetadata') IS NULL;

CREATE TABLE custom_extraction_values_history (
  extractor_id TEXT NOT NULL,
  url_id TEXT NOT NULL REFERENCES urls(id),
  value TEXT,
  match_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(extractor_id, url_id)
);
INSERT INTO custom_extraction_values_history SELECT * FROM custom_extraction_values;
DROP TABLE custom_extraction_values;
ALTER TABLE custom_extraction_values_history RENAME TO custom_extraction_values;
CREATE INDEX idx_custom_values_url ON custom_extraction_values(url_id);

CREATE TABLE custom_search_values_history (
  rule_id TEXT NOT NULL,
  url_id TEXT NOT NULL REFERENCES urls(id),
  match_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(rule_id, url_id)
);
INSERT INTO custom_search_values_history SELECT * FROM custom_search_values;
DROP TABLE custom_search_values;
ALTER TABLE custom_search_values_history RENAME TO custom_search_values;
CREATE INDEX idx_custom_search_values_url ON custom_search_values(url_id, rule_id);
