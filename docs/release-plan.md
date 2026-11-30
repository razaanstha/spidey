# Spidey Desktop release and update plan

A maintainer pushes a version tag. GitHub Actions builds and verifies the supported packages, publishes one GitHub Release, and publishes the update feed. Installed copies of Spidey discover the new version through the native updater. Spidey checks in the background if the user enables it and asks before installing an update.

The first supported package is **macOS 14+ on Apple Silicon**. The repository builds an ad-hoc-signed local bundle and includes a workflow for preparing a signed release draft. The native updater and feed are planned. The first public preview can ship as a manual download. The first stable release should include the native updater so later stable releases arrive in the app. [Current packaging script](../scripts/build-spidey-desktop.sh)

## 1. Version and channel

- Release from a reviewed commit on the default branch. Use `v0.2.0` for stable and `v0.2.0-beta.1` for an opt-in beta. GitHub marks beta releases as prereleases. Ordinary merges run CI. A protected version tag starts the release workflow.
- Use package.json for the public version and a monotonically increasing spideyBuild number across stable and beta. Validate the tag against that file. Stamp the staged macOS bundle and generate the appcast entry from the same values. Use the numeric version in `CFBundleShortVersionString` and the build number in `CFBundleVersion` and Sparkle's `version`. Show the full public version in About and release notes.
- Use one release and one changelog per tag. Name artifacts by version, OS, and architecture, for example `Spidey-0.2.0-macos-arm64.zip`. Include the minimum OS and any platform-specific feature gaps in the release notes. Keep the existing app identity `com.lunover.spidey` across upgrades.

[GitHub Releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases) · [Sparkle build numbers and channels](https://sparkle-project.org/documentation/publishing/)

## 2. Wire up native macOS updates

- Pin Sparkle 2 and bundle the signed framework in the app. Use a small macOS bridge to start Sparkle's standard updater on the main thread and invoke **Spidey → Check for Updates…** from Rune. Keep the Rust UI's safe-code boundary in place. The normal local build can run without release credentials or a production feed.
- Point official builds at a stable HTTPS appcast URL on GitHub Pages. Keep Stable as the default. A **Receive beta updates** preference adds the Sparkle beta channel. Leaving beta resumes the stable channel and waits for a newer compatible stable build. Display the installed version, release notes, and native update dialogs.
- Embed the public EdDSA key. Sign and verify the appcast and full update ZIP, including verification before extraction. Embed release notes in the signed feed. Include macOS and architecture requirements in the feed so incompatible updates are skipped. Keep private keys in the protected release environment and retain an offline recovery copy of the Sparkle signing key.
- Let users choose when to restart. An update requested during a crawl in any workspace waits until the crawl finishes or the user pauses it. Wait for the durable pause acknowledgement and close the crawler processes through the normal shutdown path before replacing the bundle. Disable silent installs for the first stable release. Verify the behavior with a running crawl in a background tab.
- Keep project data in the existing application-support profile. Use forward SQLite migrations and test them against saved workspaces from the previous release. Before a schema-changing upgrade, take a coherent backup of the affected local databases and project registry while writers are quiesced. Recovery instructions should pair the previous build with its matching pre-upgrade backup.

[Sparkle API](https://sparkle-project.org/documentation/api-reference/) · [Sparkle security settings](https://sparkle-project.org/documentation/customization/)

## 3. Automate the release

[GitHub release setup and first preview](releasing.md)

1. **Validate the tag.** Confirm it matches the version metadata, points to an approved commit, and uses a build number newer than all published builds. On a retry, recover the existing release for that exact tag and build.
2. **Build and test.** On an Apple Silicon runner, build the Rune UI, Rust crawler, and Swift WebKit helper from the same commit with locked dependencies and the declared macOS deployment target. Run the existing Rust and packaged tests. Use an Apple Silicon test host for the native window and upgrade smoke tests if hosted runners lack the needed graphics or window session. A failed required check blocks publication.
3. **Sign and package.** In a protected job, use Developer ID and hardened runtime to sign the helpers, Sparkle framework components, and enclosing app. Submit the archive with `notarytool`, staple the accepted ticket to the app, and re-create the final ZIP. Verify the extracted bundle, Gatekeeper assessment, and stapled ticket. Generate the SHA-256 checksum and Sparkle archive signature from the exact final ZIP.
4. **Publish the release.** Upload the ZIP, checksum, and appcast item metadata to a draft GitHub Release. Publish after the release gates pass. Keep the published archive immutable. Production signing jobs run only for protected release refs and use an ephemeral runner keychain. Contributor CI runs without release credentials or publishing permissions.
5. **Publish the feed.** Confirm the published ZIP downloads and matches the checksum. Generate the signed appcast from compatible published release items and an explicit list of withdrawn builds, keeping the previous compatible stable release available. Validate the feed before deploying it to GitHub Pages after the archive is public. Re-fetch the deployed feed and verify the new item from an installed previous build. Serialize feed deployments. Provide a rerun that reconciles the feed from published assets without rebuilding or replacing them.

If the feed publish fails, users continue to see the last valid feed and the new ZIP is available on GitHub. Restore the last verified feed if a deployment fails validation after it goes live. If a release is bad, withdraw its entry from the appcast and publish a fix under a higher version and build number. For anyone already on a schema-changing build, use the matching pre-upgrade backup if a downgrade is required.

[Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow) · [GitHub protected environments](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) · [GitHub Pages workflow](https://docs.github.com/en/pages/getting-started-with-github-pages/using-custom-workflows-with-github-pages)

## 4. Add platforms after native verification

| Target | Package and update path | Before publishing |
| --- | --- | --- |
| macOS Apple Silicon | Notarized ZIP and Sparkle | Run the signed upgrade rehearsal on macOS 14 and a current macOS version. |
| macOS Intel | Prefer a universal ZIP when available. Use the same Sparkle flow. | Verify every embedded executable and framework supports Intel and run the crawl and update suites on Intel hardware. Preserve eligibility for older Intel builds if support later changes. |
| Windows | Signed installer and WinGet once the package is listed. Direct downloads remain on GitHub Releases. | Port native app integration and data paths. Test clean install and upgrade on Windows. Establish JavaScript rendering support or label that feature unavailable for the port. |
| Linux | Flatpak through an approved repository, with updates through Flatpak. | Test graphics, network and file permissions, persistent data paths, and upgrade. Establish JavaScript rendering support or label that feature unavailable for the port. |

CI adds a job per supported OS and architecture. Each job tests clean install, upgrade from the previous release, and preservation of local data. Package-manager submissions use the same release version. A platform becomes a published target only after its release checks pass.

[GitHub Actions build matrix](https://docs.github.com/en/actions/how-tos/write-workflows/choose-what-workflows-do/run-job-variations) · [WinGet upgrades](https://learn.microsoft.com/en-us/windows/package-manager/winget/upgrade) · [Flatpak updates](https://docs.flatpak.org/en/latest/using-flatpak.html)

## First stable release acceptance

- [ ] Configure the public repository, protected version tags, Pages feed URL, Developer ID and notarization credentials, and Sparkle signing key.
- [ ] Produce a signed preview through CI. Install it from the downloaded archive on a clean Mac and verify the app opens normally.
- [ ] Rehearse two signed builds with a staging appcast. Confirm a previous build discovers and installs the new one, relaunches, and reopens its saved projects with their crawl data and settings.
- [ ] Verify a stable install skips beta and an opted-in install sees it. Verify the updater rejects a tampered ZIP or feed and skips an incompatible minimum OS.
- [ ] Verify the active-crawl restart gate and the database migration backup and recovery path. Simulate a failed feed deploy and retry from the already published package.
- [ ] Publish the first stable build after the rehearsal. Use the next tagged release to verify the production update end to end.
