-- Preserve each crawl's request identity across pause, resume, and reload.
UPDATE crawl_settings
SET settings_json = json_set(settings_json, '$.userAgent', 'Spider/0.1 (technical SEO crawler)')
WHERE json_extract(settings_json, '$.userAgent') IS NULL;
