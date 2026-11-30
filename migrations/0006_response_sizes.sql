ALTER TABLE fetches ADD COLUMN size_state TEXT NOT NULL DEFAULT 'measured' CHECK(size_state IN ('measured', 'declared', 'partial', 'unknown'));
ALTER TABLE fetches ADD COLUMN body_state TEXT NOT NULL DEFAULT 'complete' CHECK(body_state IN ('complete', 'skipped', 'truncated'));
UPDATE fetches SET size_state = 'unknown', body_state = 'skipped' WHERE status IS NULL;
