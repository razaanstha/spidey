# Prepare a Spidey Desktop release

The workflow builds and tests three packages for each version, targeting macOS 14+ on Apple Silicon, Windows x64, and Linux x64 on Ubuntu 24.04 or compatible systems. It runs on pull requests, pushes to `main`, and manual dispatches. Download the ZIP for your OS and its checksum from the workflow run's **Artifacts** section. The macOS test build is ad-hoc signed. The Windows and Linux test ZIPs contain portable executables. Version tags also run the separate Developer ID signing job and populate a GitHub Release draft.

## Local bundle

Run these commands on an Apple Silicon Mac with Node 24, the Rust toolchains in the README, and Xcode command-line tools.

```sh
npm run bundle
cd apps/desktop/dist/bundles
shasum -a 256 -c Spidey-0.1.0-macos-arm64.zip.sha256
```

The version and build number come from `version` and `spideyBuild` in `package.json`. The uncompressed Mac app remains under `apps/desktop/dist/Spidey.app`.

On Windows x64 or Linux x64, run `npm run bundle:portable` with the same Rust and Node toolchains. Run `npm run test:portable` on a desktop session, or use `xvfb-run -a npm run test:portable` on headless Linux with a Vulkan software driver installed. Extract the complete ZIP before launching `Spidey/spidey-desktop.exe` on Windows or `Spidey/spidey-desktop` on Linux. Keep `spider-native` beside the app. Each archive contains the version and license notices. For Linux, use the system Vulkan loader and a graphics driver. Native file dialogs use the desktop's XDG portal.

## GitHub setup

In the standalone GitHub repository, create an environment named `macos-release`. Restrict it to release tags matching `v*` and configure maintainers to approve its job. Protect those tags so maintainers create them from reviewed commits. Enable immutable releases for published assets if available.

Set these environment secrets.

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE_BASE64` | Base64-encoded Developer ID Application certificate and private key in a password-protected `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | Password for the `.p12` |
| `APPLE_NOTARY_KEY_BASE64` | Base64-encoded App Store Connect team API private key file |

Set these environment variables.

| Variable | Value |
| --- | --- |
| `APPLE_SIGN_IDENTITY` | Developer ID Application certificate name or SHA-1 identity |
| `APPLE_NOTARY_KEY_ID` | App Store Connect team API key ID |
| `APPLE_NOTARY_ISSUER` | App Store Connect issuer ID |

The signing job imports the certificate into a temporary runner keychain and deletes the keychain and API key file when it exits. Local builds and pull requests run without signing credentials.

[GitHub deployments and environments](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) · [Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

## Cut a release

1. Set the version and increase `spideyBuild` in `package.json`. Merge the release commit into the default branch. For beta releases, use a version such as `0.2.0-beta.1`.
2. Push a matching tag such as `v0.2.0-beta.1`. The workflow requires the tagged commit to be on the default branch.
3. Approve the signing job. After notarization and the packaged smoke test, the workflow creates a draft and attaches the notarized Mac ZIP, the Windows and Linux portable ZIPs, and all three checksums. Beta tags create prerelease drafts.
4. Verify each download on its supported OS, review the release notes, and publish the draft. A retry preserves existing draft assets and published releases.

The workflow prepares downloadable releases. In-app updates via Sparkle and the signed update feed are tracked in the [release and update plan](release-plan.md). Windows and Linux crawl HTML. JavaScript rendering uses the Mac WebKit helper. Windows installer signing and package manager distribution are separate steps for a production release.

[GitHub release management](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository)
