# Prepare a Spidey Desktop release

The workflow builds and tests the Apple Silicon macOS 14+ bundle. It runs on pull requests, pushes to `main`, and manual dispatches. Download the ad-hoc-signed ZIP and checksum from the workflow run's **Artifacts** section for testing. Version tags also run the separate Developer ID signing job and populate a GitHub Release draft.

## Local bundle

Run these commands on an Apple Silicon Mac with Node 24, the Rust toolchains in the README, and Xcode command-line tools.

```sh
npm run bundle
cd apps/desktop/dist/bundles
shasum -a 256 -c Spidey-0.1.0-macos-arm64.zip.sha256
```

The version and build number come from `version` and `spideyBuild` in `package.json`. The uncompressed app remains under `apps/desktop/dist/Spidey.app`.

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
3. Approve the signing job. After notarization and the packaged smoke test, the workflow creates a draft and attaches the notarized ZIP and its checksum. Beta tags create prerelease drafts.
4. Verify the download on a clean Mac, review the release notes, and publish the draft. A retry preserves existing draft assets and published releases.

The workflow prepares downloadable releases. In-app updates via Sparkle and the signed update feed are tracked in the [release and update plan](release-plan.md). The setup currently packages Apple Silicon builds.

[GitHub release management](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository)
