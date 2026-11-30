CREATE TABLE IF NOT EXISTS custom_extractors (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  name TEXT NOT NULL,
  method TEXT NOT NULL CHECK(method IN ('css', 'xpath', 'regex')),
  expression TEXT NOT NULL,
  attribute TEXT,
  output TEXT NOT NULL DEFAULT 'text' CHECK(output IN ('text', 'html', 'attribute', 'all')),
  ordinal INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE(project_id, name)
);
CREATE TABLE IF NOT EXISTS custom_extraction_values (
  extractor_id TEXT NOT NULL REFERENCES custom_extractors(id),
  url_id TEXT NOT NULL REFERENCES urls(id),
  value TEXT,
  match_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(extractor_id, url_id)
);
CREATE TABLE IF NOT EXISTS custom_search_rules (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  name TEXT NOT NULL,
  method TEXT NOT NULL CHECK(method IN ('text', 'regex')),
  expression TEXT NOT NULL,
  scope TEXT NOT NULL DEFAULT 'html' CHECK(scope IN ('html', 'text')),
  expectation TEXT NOT NULL DEFAULT 'contains' CHECK(expectation IN ('contains', 'does_not_contain')),
  ordinal INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE(project_id, name)
);
CREATE TABLE IF NOT EXISTS custom_search_values (
  rule_id TEXT NOT NULL REFERENCES custom_search_rules(id),
  url_id TEXT NOT NULL REFERENCES urls(id),
  match_count INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(rule_id, url_id)
);
CREATE INDEX IF NOT EXISTS idx_custom_extractors_project ON custom_extractors(project_id, ordinal);
CREATE INDEX IF NOT EXISTS idx_custom_values_url ON custom_extraction_values(url_id);
CREATE INDEX IF NOT EXISTS idx_custom_search_project ON custom_search_rules(project_id, ordinal);
