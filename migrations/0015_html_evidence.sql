-- Null preserves unknown evidence for crawls collected before protocol 25.
ALTER TABLE page_metadata ADD COLUMN html_evidence TEXT CHECK(html_evidence IS NULL OR json_valid(html_evidence));
