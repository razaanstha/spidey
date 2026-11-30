INSERT OR IGNORE INTO projects(id, name, created_at, updated_at, format_version)
VALUES ('default', 'Spider workspace', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP, 1);
UPDATE crawls SET project_id = 'default' WHERE project_id <> 'default';
UPDATE custom_extractors SET name = project_id || ': ' || name WHERE project_id <> 'default';
UPDATE custom_extractors SET project_id = 'default' WHERE project_id <> 'default';
UPDATE custom_search_rules SET name = project_id || ': ' || name WHERE project_id <> 'default';
UPDATE custom_search_rules SET project_id = 'default' WHERE project_id <> 'default';
DELETE FROM projects WHERE id <> 'default';
