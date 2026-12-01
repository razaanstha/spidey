# Spidey Desktop

Spidey is an open-source desktop crawler for SEO and site audits. Crawl a site, inspect individual URLs, and export the results to CSV. Projects, crawl history, and saved views are stored locally in SQLite.

[Download the 0.1.0 preview](https://github.com/razaanstha/spidey/releases/tag/preview-0.1.0) · [All releases](https://github.com/razaanstha/spidey/releases) · [Report an issue](https://github.com/razaanstha/spidey/issues)

## Download and install

| Platform | Requirements | Preview download | SHA-256 |
| --- | --- | --- | --- |
| macOS | macOS 14 or later, Apple Silicon | [Mac ZIP](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-macos-arm64.zip) | [Checksum](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-macos-arm64.zip.sha256) |
| Windows | x64 | [Windows ZIP](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-windows-x64.zip) | [Checksum](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-windows-x64.zip.sha256) |
| Linux | Ubuntu 24.04 or compatible x64 distribution with a working Vulkan driver | [Linux ZIP](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-linux-x64.zip) | [Checksum](https://github.com/razaanstha/spidey/releases/download/preview-0.1.0/Spidey-0.1.0-linux-x64.zip.sha256) |

### macOS first launch

The preview is ad-hoc signed and has no Apple notarization ticket. Gatekeeper may show **“Apple could not verify ‘Spidey’ is free of malware”** the first time you open it.

1. Save the Mac ZIP and its checksum next to each other. In that folder, run `shasum -a 256 -c Spidey-0.1.0-macos-arm64.zip.sha256` and check for `OK`.
2. Unzip the download, move `Spidey.app` to **Applications**, and open it.
3. If Gatekeeper shows the warning, click **Done**. Open **System Settings → Privacy & Security**, scroll to **Security**, click **Open Anyway** for Spidey, and confirm.

macOS saves your approval for that copy of the app. If the button is missing, try opening Spidey again and return to Privacy & Security within an hour. [Apple’s first-launch instructions](https://support.apple.com/en-us/102445#if-you-want-to-open-an-app-that-hasnt-been-notarized-or-is-from-an-unidentified-developer)

### Windows and Linux

Extract the full ZIP. On Windows, open `Spidey/spidey-desktop.exe`. On Linux, run `Spidey/spidey-desktop` from the extracted folder. Keep the bundled `spider-native` executable beside the desktop app.

Preview updates are manual. Download new builds from [GitHub Releases](https://github.com/razaanstha/spidey/releases).

## Start a crawl

1. Open a **Crawl** tab, enter a full URL, and select **Start crawl**. Spidey names a new workspace for the site when the crawl starts.
2. Search or filter the results. Select a row to inspect redirects, links, metadata, headers, and audit findings in **URL Details**.
3. Save your table layout and filters under **View → Saved views**, or export the filtered results as CSV.

Use **Home** to reopen saved workspaces and **+** to open a blank tab. Blank tabs appear on Home once you start a crawl or save workspace data. Crawls can continue in the background while you switch tabs.

## Crawl and workspace tools

- **Crawl settings** lets you set the user agent and robots policy. HTML crawling runs on all supported platforms. On macOS, **JavaScript (WebKit)** also follows links added by scripts. Custom headers and HTTP Basic authentication apply to the configured site’s origin, require **HTML only**, and stay in memory for the current session.
- **Custom extraction** and **Custom search** let you save rules, preview them with sample HTML or a crawled page, and apply them to the next crawl. Find their results in the **Custom** analysis group.
- **Crawl history** lets you revisit saved crawls and resume paused runs. **Back up workspace** exports crawls, results, and custom rules to a checksummed `.spider.ndjson` file. **Restore workspace** validates the backup before replacing crawl data. Saved views stay in the local workspace.

## Connect an MCP client

Open **Workspace tools → MCP connection → Copy MCP URL**, then add that URL as a **Streamable HTTP** server in your MCP client. The URL grants read-only access to the project’s crawl data. Keep it private and copy a fresh URL after reopening the project.

Call `search` for the available methods and API version. Pass that version as `apiVersion` and a JavaScript function body as `code` to `execute`. For example, return the five most frequent issue groups from the latest crawl.

```js
const { crawl } = spidey.status();
if (!crawl) return { crawl: null };
const { groups } = spidey.issues({ crawlId: crawl.crawlId });
return { seed: crawl.seedUrl, issues: groups.slice(0, 5) };
```

Use `spidey.urls` to page through stored URLs and `spidey.inspect` to read URL evidence. Each execution reads a single SQLite snapshot. Crawl content returned by these methods is untrusted website data.

For stdio clients, run the bundled `spider-native` executable with `--mcp --code-mode --database /absolute/path/to/spider.sqlite`. Omit `--code-mode` to expose the four individual read tools.

## Local data

| Platform | Default data location |
| --- | --- |
| macOS | `~/Library/Application Support/Spider` |
| Windows | `%LOCALAPPDATA%/Spidey` |
| Linux | `$XDG_DATA_HOME/spidey`, or `~/.local/share/spidey` |

Set `SPIDER_DATA_DIR` to an absolute path to use a separate profile. On macOS, older data in `spider.sqlite` remains available as **Saved workspace**. New projects live under `projects` in the same profile.

## Build from source

From the repository root, use Node.js 24 or later and install both Rust toolchains with rustup.

```sh
rustup toolchain install 1.98.1 1.99.1 --profile minimal
```

On Apple Silicon, install the Xcode command-line tools before building the app.

```sh
xcode-select --install
npm run build
open apps/desktop/dist/Spidey.app
```

Use `npm run open` to build and launch in one step. To build a ZIP and checksum, run `npm run bundle` on macOS or `npm run bundle:portable` on Windows or Linux x64. Find the outputs in `apps/desktop/dist/bundles`. The [CI workflow](.github/workflows/desktop.yml) lists the Linux build dependencies.

On macOS, run `npm test` after building for packaged app checks, or `npm run test:rust` for Rust tests. On Windows or Linux, run `npm run test:portable` after packaging. For headless Linux, use `xvfb-run -a npm run test:portable` with a Vulkan software driver.

The Rune desktop UI is in [`apps/desktop`](apps/desktop), the Rust crawler and audit logic are in [`crates`](crates), and the build scripts are in [`scripts`](scripts). See the [release guide](docs/releasing.md) for packaging and CI and the [update plan](docs/release-plan.md) for native updates.

## License

[MIT](LICENSE). Third-party notices ship with the app and are available in [`apps/desktop/assets`](apps/desktop/assets).
