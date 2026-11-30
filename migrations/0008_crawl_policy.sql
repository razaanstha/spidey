-- Existing crawls keep robots protection and lose their URL-count ceiling.
UPDATE crawl_settings
SET settings_json = json_set(settings_json, '$.maxUrls', NULL, '$.limited', json('false'), '$.robotsMode', COALESCE(json_extract(settings_json, '$.robotsMode'), 'respect'));
