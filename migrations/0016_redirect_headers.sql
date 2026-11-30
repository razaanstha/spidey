-- Old hops have unknown headers. NULL must not be interpreted as a response
-- that was observed without a particular security header.
ALTER TABLE redirects ADD COLUMN headers_json TEXT CHECK(headers_json IS NULL OR json_valid(headers_json));
