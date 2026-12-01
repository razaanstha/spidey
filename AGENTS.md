# Spidey Desktop engineering rules

- Rune renders the native desktop workspace. The Rust crawler owns local SQLite data and communicates with the UI over private stdio.
- Fetch result rows in bounded batches. Keep crawl, rendering, and database work outside the UI thread.
- Target website content is untrusted. Render extracted text only in the workspace.
- Every database change requires a migration. Every protocol change requires a version.
- Every audit rule requires a deterministic fixture. Every Screaming Frog parity claim requires registry evidence and tests. Do not claim affiliation.
- Add tests when they verify meaningful behavior or prevent a real regression.
