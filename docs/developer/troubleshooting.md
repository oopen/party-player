# Troubleshooting

Use `just` as the entry point for diagnostics and fixes. Run `just env-doctor` first.

## `just check-rust` / Rust build fails with `alsa-sys` and missing `alsa.pc`

The host lacks ALSA development metadata. Rust recipes load `scripts/host-env.sh`,
which uses system ALSA or bootstraps cached `alsa-lib-devel` metadata. If it still
fails:

```bash
just env-host
just env-doctor
```

On Debian/Ubuntu/Fedora install the Tauri/ALSA development packages with
`just env-linux-deps`. On Fedora hosts without root, ensure `dnf`, `rpm2cpio` and
`cpio` are available for the user cache bootstrap.

## Tauri build fails with missing GTK/WebKit/libsoup headers

Install the Linux development dependencies:

```bash
just env-linux-deps
```

Check `pkg-config --exists gtk+-3.0 webkit2gtk-4.1 libsoup-3.0` or run
`just env-doctor`. Modifying `PATH`/`PKG_CONFIG_PATH` manually is not needed when using
`just` recipes.

## Rust tests or Tauri crate fail because the frontend is missing

The Tauri crate embeds the built static frontend. Build it first:

```bash
just build-web
```

CI does this before Rust checks; locally `just build-web` or `just dev-native` prepares
it.

## `pnpm` or frontend checks fail

Use the pinned pnpm version and frozen lockfile:

```bash
just env-js
just check-js
```

If the lockfile changed intentionally, update it with the pinned package manager and
commit `pnpm-lock.yaml`; never edit it by hand. Node must satisfy the repository engine
requirement (22+, CI uses 26.15.1).

## Android SDK/NDK/JDK errors

Run `just env-android` to bootstrap or locate JDK 21, Android SDK, build-tools, NDK and
Gradle cache. Ensure the Rust Android target is installed for the requested ABI:

```bash
just env-android-targets
```

Then run `just build-android-debug` or target a single ABI. Check `ANDROID_HOME`,
`ANDROID_SDK_ROOT`, `NDK_HOME`, `JAVA_HOME` and `PARTY_TOOLCHAIN_CACHE` if you use a
custom layout. If Gradle reports stale outputs, run `just clean-android` and retry.

## Android release signing errors

- `keys_dir` must be an explicit path or `PARTY_KEYS_DIR`; there is no default.
- Directory permissions should be `700` and private files `600`.
- Export `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and optionally
  `ANDROID_KEY_PASSWORD`; the helper does not read passwords from the repository.
- The keystore path must exist and the alias must match.
- In CI, verify `ANDROID_KEYSTORE_BASE64` and related repository secrets are configured.
- If an installed Android app rejects an update with a signature mismatch, the old APK
  was signed with a different key (for example a debug build). Uninstall it once and
  install a release-signed build.

## Release workflow fails on a missing `.sig`

The desktop build requires updater signing secrets. Verify
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are present in the
repository's Actions secrets. The build must produce `.sig` files next to the AppImage or
NSIS installer; `release-stage-desktop` fails clearly when missing.

## `just release-verify` fails

Check the suffix matches all staged/assembled filenames, that you ran
`release-assemble`, and that `release-assets/` contains all 12 builds, manifests,
signatures and `SHA256SUMS-<suffix>`. Run `just release-assemble` again after changes.

## `just check-docs` rejects a file

The check rejects:

- broken relative Markdown links;
- local source paths (`README`/docs must not contain machine-specific paths);
- references to private signing-key repositories;
- private key blocks or hardcoded signing passwords.

Edit the source documentation; do not bypass the check.

## Wiki sync cannot clone the remote

GitHub creates `<repo>.wiki.git` only after the first Wiki page exists. Open the
repository Wiki page in GitHub, create a first page (for example Home), then rerun
`just docs-wiki-sync`. Ensure your Git credentials have write access to the Wiki
repository.

## `just git-branch-prune` does not delete a branch

The recipe only targets branches already merged into `develop` and skips
`main`/`develop`/the current branch. Run the dry run first:

```bash
just git-branch-prune
just git-branch-prune apply
```

A branch checked out in a worktree or not fully merged will not be deleted.

## Cleanup and stale outputs

```bash
just clean-dist
just clean-android
just clean-build
```

`dist/`, `staging/`, `release-assets/`, `build/` and `target/` are generated and ignored
by Git. Do not commit generated outputs or `docs/website/`.
