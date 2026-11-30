UPDATE crawl_settings
SET settings_json = json_set(settings_json, '$.javascriptRendering', json('false'))
WHERE CASE WHEN json_valid(settings_json) THEN json_type(settings_json, '$.javascriptRendering') IS NULL ELSE 0 END;
