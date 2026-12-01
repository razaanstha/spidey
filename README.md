# Spidey Desktop

Spidey is a native SEO crawler for macOS, Windows, and Linux. It uses Rune for the workspace, Rust for crawling and analysis, and SQLite for local project data. The crawler connects directly over HTTP and HTTPS. **Test connection** checks the current URL from the native crawler.

## Build and open on macOS

Install the Xcode command-line tools (`xcode-select --install`), rustup, and Node.js 24 or later. Run these commands from the repository root.

```sh
rustup toolchain install 1.98.1 1.99.1 --profile minimal
npm run build
open apps/desktop/dist/Spidey.app
```

`npm run open` builds and launches the app. The bundle contains the Rune UI, the native crawler, and the WebKit renderer. It is ad-hoc signed for local use. Cargo fetches dependencies from crates.io, the pinned Rune Git revision, and the crawler's WASIX registry mirror. The app uses native macOS binaries at runtime.

Spidey opens a blank Crawl tab whenever you have no projects, including after deleting the last workspace. Use **+** or **⌘T** to open another blank tab. A new tab appears on **Home** after you start a crawl, save crawl settings, a view or a rule, or restore a backup. Enter a URL and select **Start** to name the workspace for the site and begin crawling. Home also lets you enter a domain or URL and select **Open workspace**. Entering another URL on the same host and port from Home reuses that workspace and fills the crawl URL. Every project gets its own tab, crawl history, custom rules, and saved views. You can switch tabs or close a tab while its crawl runs in the background. Tabs for saved workspaces are remembered across app launches. Use **Control–Tab** to cycle through tabs and **⌘1** for Home. Drag to reorder project tabs, open the titlebar dropdown to jump to an overflowed tab, or right-click a tab for close options.

Existing crawls, saved views, or custom rules from older versions appear as Saved workspace using the original `~/Library/Application Support/Spider/spider.sqlite` path. New projects live in the `projects` subdirectory of that profile. Set `SPIDER_DATA_DIR` to an absolute directory to use a separate desktop profile.

## Workspace tools

- **Back up workspace** saves the current project as a checksummed `.spider.ndjson` file containing crawls, results, and custom rule definitions. Spidey and the web app use the same workspace file format.
- **Restore workspace** opens the file and asks before replacing the active project’s crawl data and rule definitions. Validation and replacement run in a single SQLite transaction. An invalid backup leaves the current workspace intact.
- **View → Saved views** saves a table, search, filters, sorting, and columns. Views survive relaunch and stay local to the desktop workspace when you restore a backup.
- **Custom extraction** and **Custom search** use the Rust rule evaluator. Edit, duplicate, or delete saved rules from the rule list. Under **Sample preview**, use the built-in example, paste HTML, or select a previously crawled page to preview its current response. Start a new crawl to apply the current definitions to HTML pages. Open **Custom** in the analysis group picker to filter or export the stored results.
- **Crawl settings → Rendering** defaults to **HTML only**. Select **JavaScript (WebKit)** to render successful HTML responses and follow links found in either the original or rendered page. **Save settings** remembers the selection for the project. Each crawl keeps its starting mode when paused and resumed. Pause and resume JavaScript crawls from Crawl history.
- **Save settings** stores the crawler user agent, robots policy, and rendering mode in the project. Extra request headers and HTTP Basic authentication stay in memory for the current session, apply only to the configured site’s origin, and require **HTML only**. Re-enter them after relaunch to resume a protected crawl.
- **Crawl history** can delete individual saved crawls. From **Home**, each project's action menu can clear its favicon cache or clear all its saved crawl data. Deleting crawl data requires confirmation and preserves saved views and custom rules.

## Connect an MCP client

In Spidey, open **Workspace tools → MCP connection → Copy MCP URL**. Paste the URL into your local MCP client's Streamable HTTP server settings. The URL grants read-only access to the open project's crawl data and stays valid for the life of its crawler process. Copy a fresh URL after reopening the project.

Call `search` to discover the methods, schemas and API version. Pass that version as `apiVersion` and a JavaScript function body as `code` to `execute`. The example below returns the five most frequent issue groups from the latest crawl.

```js
const { crawl } = spidey.status();
if (!crawl) return { crawl: null };
const { groups } = spidey.issues({ crawlId: crawl.crawlId });
return { seed: crawl.seedUrl, issues: groups.slice(0, 5) };
```

Scripts can also page through stored URLs with `spidey.urls` and inspect extracted evidence with `spidey.inspect`. Each execution starts a fresh local JavaScript context and reads from a single SQLite snapshot. The runtime exposes the four read methods, caps executions at 16 reads and 128 KiB of output, and applies time and memory limits. Website text returned by the methods is untrusted.

For stdio clients, launch the bundled `spider-native` binary with `--mcp --code-mode --database` followed by the absolute path to the project's SQLite file. The `--mcp --database` form exposes the four individual read tools.

## Verify and develop

Run `npm test` after building to exercise the packaged crawler, MCP, CSV exports, backup rollback, and workspace UI on local fixtures. The backup compatibility test uses the browser archive codec and migration snapshot in `apps/desktop/tests/fixtures`. Run `npm run test:rust` for crawler, storage, and renderer unit tests.

The native app and packaging live in `apps/desktop` and `scripts`. The crawler, audit rules, and protocol live in `crates`. Append schema changes under `migrations` and update the schema version and compatibility fixture. The analysis labels, SQL snapshots, and visual fixtures live in `packages/workspace`. Update `result-catalog.json` and `native-catalog.generated.json` together for changes to built-in results. The native catalog is a checked-in snapshot from Crawl by Lunover and is maintained here alongside the desktop queries.

Drag a column divider to resize, or focus it and use the arrow keys. Double-click the divider or press Home on it to reset the width. Widths are saved per project. Project tabs and Home use cached site favicons when available.

URL Details shows the selected response, redirect hops, extracted page metadata, links, resources, image references, identical responses, response headers, cookie attributes, and stored issues. Cookie values are omitted from the Cookies table. Images show status, type, and size where the crawl fetched the image. For JavaScript crawls, Page Metadata shows the WebKit version, how many links appeared only after rendering, and original values when the title, description, H1, or canonical changed. Source snapshots, structured-data validation, Lighthouse, full accessibility audits, spelling and grammar, and n-grams require additional collectors.

The renderer reuses the original document response in an ephemeral WebKit session. It captures the DOM 500 ms after page load, with a 12-second rendering deadline and a 4 MiB limit on original and rendered HTML. A rendering failure leaves the raw crawl result and records the reason in Page Metadata. Crawler robots rules apply to URLs in the crawl queue. Requests initiated inside WebKit use WebKit's own page and resource policies.

The results table scrolls through the full filtered result set. SQLite serves bounded batches near the viewport, and open tabs keep their own scroll positions. Run `npm run test:scale` against the signed bundle to verify deep scrolling and tab switching with 45,000 local fixture rows and print Rune’s frame timings.

The desktop binary accepts Rune’s `--snap`, `--tree`, and `--script` tooling. For a deterministic populated workspace, use `--scene inspector` with a snapshot or tree capture. It loads the bundled visual fixture.

## Platform downloads

GitHub Actions builds test downloads for macOS 14+ on Apple Silicon, Windows x64, and Linux x64. Windows and Linux use portable ZIPs. Their crawls use the original HTML. JavaScript rendering uses the WebKit helper included in the Mac build.

Crawl data lives in the current user's application data folder. Windows uses `%LOCALAPPDATA%/Spidey`. Linux uses `$XDG_DATA_HOME/spidey` or `~/.local/share/spidey`. macOS uses the existing Spider profile described above.

Run `npm run bundle` on macOS or `npm run bundle:portable` on Windows or Linux to build a versioned test ZIP and SHA-256 checksum. Version tags prepare a GitHub Release draft after the platform checks and Mac notarization. [Build requirements and release setup](docs/releasing.md)

## License

The project uses the MIT license. Notices for the Rune palette, icons, fonts, and scripting runtime ship in the app bundle and are kept in `apps/desktop/assets`. [MIT license](LICENSE)
