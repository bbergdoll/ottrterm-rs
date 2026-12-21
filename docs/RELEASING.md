# CI and releases

Development, CI and releases run on a private Gitea server. GitHub is the public copy: it
gets the code and files of each release, and nothing in between.

| Workflow | Runs on | Does |
|---|---|---|
| `.gitea/workflows/build.yml` | pushes to `main`, pull requests | Tests and builds Windows, Linux and macOS, and keeps the results as artifacts |
| `.gitea/workflows/release.yml` | `v*` tags | Builds every platform, then publishes the release on Gitea and GitHub |

## Making a release

The release workflow doesn't run the tests, so wait for CI to pass on `main` first. Set
the version in `Cargo.toml` (and run `cargo build` to update `Cargo.lock`), merge to
`main`, then:

```sh
git tag -a v0.2.0 origin/main -m "OttrTerm 0.2.0"
git push origin v0.2.0
```

Nothing is published unless every platform builds. The release stops if:

- the tag does not match the version in `Cargo.toml`, or is not on `main`;
- GitHub's `main` has commits that are not here. Nothing is ever force-pushed, so don't
  merge on GitHub; bring contributions into `main` here instead;
- a file, the tag, or a commit new to GitHub contains one of the `PRIVATE_HOSTS`;
- the macOS app or its disk image can't be signed and notarized.

The Linux files are a `.tar.gz`, a `.deb` and an `.rpm`, all with the same program. CI builds
the packages on every push to `main` and every pull request too, so a packaging problem shows
up before the tag. The packages are not signed; `SHA256SUMS.txt` covers them.

Both workflows build with `scripts/ci/strip-build-paths.sh`, which keeps the runner's
folders and user name out of the binaries, and fail if any are left.

If it fails because of a login, token or runner, fix that and use **Re-run all jobs**. If
the code has to change, bump the version and make a new tag.

## Repository settings

In Settings › Actions:

| Kind | Name | Value |
|---|---|---|
| Secret | `GH_RELEASE_TOKEN` | A fine-grained GitHub token for this repository only, with Contents and Workflows read and write |
| Secret | `PRIVATE_HOSTS` | Names that must not reach GitHub (server and network names, IP addresses, private email addresses), separated by spaces |
| Variable, optional | `MACOS_SIGNING_IDENTITY` | The certificate to use, if the Mac has several Developer ID ones |
| Variable, optional | `NOTARY_PROFILE` | The notarization profile saved on the Mac. Default: `tdmsee-notary`, shared with another project |
| Secrets, optional | `MSIX_CERT_BASE64`, `MSIX_CERT_PASSWORD` | A certificate that signs the MSIX CI builds |

## Runners

Gitea runners in host mode, labelled `[self-hosted, Linux, X64]`,
`[self-hosted, Windows, X64]` and `[self-hosted, macOS, ARM64]`. Each needs Git and
Node.js 24 or later, and:

- **Linux** (Debian/Ubuntu): `curl`, `python3`, and passwordless `sudo` until
  `scripts/ci/install-linux-deps.sh` has installed the build libraries and `rpm`. The Linux
  files only run on systems with a glibc at least as new as this runner's, so upgrading it
  drops older distributions (see [DEVELOPMENT.md](DEVELOPMENT.md#linux)).
- **Windows**: the Visual Studio C++ build tools, the Windows SDK, and Git for Windows.
- **macOS**: Xcode with its Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`).
  For releases it also needs Python 3.11 or newer (`brew install python`), which lays out
  the disk image's window, a **Developer ID Application** certificate in the login
  keychain, and a notarization profile:

  ```sh
  xcrun notarytool store-credentials PROFILE --apple-id you@example.com --team-id TEAMID
  ```

  Run the runner as a LaunchAgent for that user and stay logged in, so that the keychain
  is unlocked.
