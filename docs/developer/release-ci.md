# Release and CI

## Branching and versioning

Party Player follows git-flow:

- `main` holds released code;
- `develop` integrates features;
- work happens on `feature/<id>-<slug>`, `bugfix/*`, `release/*` or `hotfix/*`;
- merge with `--no-ff` after CI is green and delete finished branches.

Release versions are derived from the pushed `vMAJOR.MINOR.PATCH` tag at build time by
`scripts/release-version.mjs`. No version-bump branch or commit is required before
tagging. The version is injected into Tauri bundles, Android
`versionName`/`versionCode`, the Rust runtime/updater version, the release manifest and
the SBOM; Android `versionCode` follows `major * 1_000_000 + minor * 1_000 + patch`.

The version manifests (`Cargo.toml`, `Cargo.lock`, `package.json`, Master
`package.json`, `tauri.conf.json`, workspace packages) hold the base development
version and must remain consistent for local builds:

```bash
just check-versions
just release-version
```

`just release-bump x.y.z` is optional for refreshing that development base version; it
is never part of the release path. Development builds show their base version marked
`-dev` plus the branch and short commit (when available) in Settings; release tag
builds show only the tag version. Never rewrite Git history or force-push release
branches/tags without an explicit maintainer decision.

## Git-flow trigger matrix

| Git-flow step | Event | Workflow behavior |
| --- | --- | --- |
| Push `feature/*`, `bugfix/*`, `release/*` or `hotfix/*` | `push` | No CI until a pull request is opened (or a maintainer runs `workflow_dispatch`). |
| Pull request to `develop` | `pull_request` | One CI run for the PR head; new pushes cancel the previous PR run. |
| Pull request to `main` from `release/*`, `hotfix/*` or `develop` | `pull_request` | Same CI checks; `develop -> main` promotion reuses completed successful `develop` push CI for the same SHA. |
| Merge to `develop` | `push` to `develop` | Full CI; docs/spec-only pushes run only the fast repository checks. Shares the promotion concurrency group with an open `develop -> main` PR. |
| Merge to `main` | `push` to `main` | Full CI; docs/spec-only pushes run only the fast repository checks. Never triggers a Release matrix. |
| Release tag | `push` tag `vX.Y.Z` | Release verifies provenance, builds the full matrix with the tag-derived version and publishes from that run. |
| Manual validation | `workflow_dispatch` (CI) | Full CI on the selected branch/commit. |
| Release rehearsal | `workflow_dispatch` (Release, non-tag ref) | Builds its own frontend and full matrix with the development version; never publishes. |

Short-lived branch pushes do not get a separate push CI run, so opening their PR never
produces duplicate `push` + `pull_request` runs. Feature/bugfix/release/hotfix PRs all
receive the required check names:

- `Rust workspace (fmt, clippy, tests)`
- `JavaScript workspace and repository checks`
- `Tauri Linux debug build`

## CI workflow

`.github/workflows/ci.yml` runs on pushes to `main` and `develop`, pull requests to
`main`/`develop`, and `workflow_dispatch`. It has read-only permissions
(`contents: read`, `actions: read`) and a conservative `changes` job:

- **Docs/spec-only changes** (`docs/**` excluding `docs/website/**`, `specs/**` and root
  `*.md`, classified by `scripts/ci-classify-changes.sh`) skip heavy work on pull
  requests and branch pushes; `js` still runs `just check-scripts` and `just check-docs`,
  and all required checks report success. Push classification diffs
  `github.event.before..github.sha`; missing/zero before-SHAs (new branch, force-push)
  fall back to full CI.
- **Develop→main promotion reuse**: for a same-repository `develop -> main` PR, the
  classifier queries GitHub Actions API for a completed successful `ci.yml` push run on
  `develop` for the exact PR head SHA. When present, heavy jobs are skipped with an
  explicit reuse notice while the required checks still report success. If the run is
  missing, failed, cancelled, still in progress or the API call fails, full CI runs.
- **In-flight promotion coalescing**: `push develop` and same-repository `develop -> main`
  PR runs share the `ci-promote-develop` concurrency group. Opening the promotion PR
  while the `develop` push CI is still running cancels the push run and runs full CI
  once instead of building the same SHA twice concurrently. When the push run already
  completed successfully, the PR uses the reuse path above.

The `web` job runs `just build-web` once and uploads `master-frontend`
(`apps/master/build`) and `guest-web` (`build/guest`) with 7-day retention for the
downstream CI jobs. Release jobs build and upload their own frontend artifacts for the
tag/rehearsal run. Downstream CI jobs download both artifacts:

- **rust:** Linux dependencies, `just check-rust`, `just test-rust` (party-server embeds
  `build/guest` at compile time);
- **js:** `just check-js`, `just test-js`, `just check-web-build`, `just check-scripts`,
  `just check-funding`, `just check-versions`, `just check-docs`, `just check-workflows`;
- **tauri:** Linux dependencies and `just build-tauri-debug` with `PARTY_PREBUILT_WEB=1`.

Composite actions under `.github/actions/` cache apt/Rust/Node/pnpm/Gradle dependencies;
`just check-workflows` runs pinned `actionlint` 1.7.7.

### CI concurrency

| Group | Events | Cancellation |
| --- | --- | --- |
| `ci-promote-develop` | `push develop` and same-repository `develop -> main` PRs | `cancel-in-progress: true`; coalesces promotion runs for the same SHA |
| `ci-pr-<number>` | Other pull requests | `cancel-in-progress: true`; new PR commits cancel the previous run |
| `ci-ref-<ref>` | Branch pushes (except `develop`) | `cancel-in-progress: true`; newer branch pushes supersede older ones |
| `ci-dispatch-<ref>` | Manual CI dispatch | `cancel-in-progress: true`, isolated from PR and branch runs |

CI jobs have bounded timeouts (classifier 10 min, web/JS 15 min, Rust/Tauri 30 min).
Tags are not handled by CI; a newer `main` push cancels a superseded `main` CI run, so
tags must target a `main` commit whose CI run completed successfully.

## Release workflow

`.github/workflows/release.yml` is triggered only by:

- `push` of a version tag `vX.Y.Z` (provenance, full matrix build and publish);
- manual `workflow_dispatch` on a non-tag ref (release rehearsal build with the
  development version, no publish).

There is no Release matrix on ordinary `main` merges and no `workflow_run` trigger.
Release builds resolve their version from the tag via `scripts/release-version.mjs`:
desktop and Android builds explicitly pass `--config '{"version":"x.y.z"}'` to the Tauri
CLI (keeping `TAURI_CONFIG` exported for nested tooling) and export `PARTY_PLAYER_VERSION`;
Android additionally derives `versionName`/`versionCode` from the same merged config and
asserts the built APK's `aapt2 dump badging` values match the tag before staging. The
SBOM generator records the tag version. `release-verify` decodes every updater
signature and checks that its embedded signed version matches the tag and
`latest.json.version`, so a bundle built at the base manifest version can never be
published. Development/rehearsal builds use the base manifest version and carry
branch/commit metadata in the Rust app info.

For tag builds, the `verify-source` job requires a plain `vMAJOR.MINOR.PATCH` tag on a
commit reachable from `origin/main` with a completed successful `ci.yml` push run on
`main` for the exact commit SHA. The `frontend` job builds the Master and Guest/Screen
web outputs for the run; desktop, Android and SBOM jobs consume them and upload the
matrix artifacts with 30-day retention. `publish` waits for all matrix jobs, downloads
the same run's `party-player-*` artifacts, assembles/verifies them and publishes the
GitHub release. Release workflow permissions are `contents: read` and `actions: read`;
`publish` additionally grants `contents: write`.

Manual non-tag dispatch builds its own `master-frontend-release` and `guest-web-release`
artifacts and runs the same matrix with `g<short-sha>` filenames; it never publishes.

### Release concurrency

| Group | Events | Cancellation |
| --- | --- | --- |
| `release-tag-<tag>` | Tag push `v*` | `cancel-in-progress: false`; publishing is never cancelled by dispatch runs |
| `release-dispatch-<ref>` | Manual Release dispatch | `cancel-in-progress: true`; isolated from tag runs |

Release jobs have bounded timeouts (verify 10 min, frontend/SBOM 15 min, publish 30 min,
desktop 90 min, Android 120 min) and the desktop/Android matrices keep
`fail-fast: false`.

### Targets and artifact names

| Target name | Runner | Build outputs |
| --- | --- | --- |
| `linux-amd64` | ubuntu-24.04 | standalone binary + AppImage + `.AppImage.sig` |
| `linux-arm64` | ubuntu-24.04-arm | standalone binary + AppImage + `.AppImage.sig` |
| `windows-x64` | windows-latest | `.exe` + NSIS `-setup.exe` + `.sig` |
| `windows-arm64` | windows-11-arm | `.exe` + NSIS `-setup.exe` + `.sig` |
| `android-arm64` | ubuntu-24.04 | `arm64-v8a` APK |
| `android-armv7` | ubuntu-24.04 | `armeabi-v7a` APK |
| `android-x86_64` | ubuntu-24.04 | `x86_64` APK |
| `android-x86` | ubuntu-24.04 | `x86` APK |

Apple builds are intentionally excluded. `deb`/`rpm`/`msi`/`.dmg` are not published.

Artifact names use `<build>-<suffix>.<ext>`, where suffix is the tag on tag builds or
`g<short-sha>` for branch/manual builds:

- `party-player-master-<target>-<suffix>[.exe|.AppImage|.apk]`
- `party-player-master-windows-<arch>-<suffix>-setup.exe`
- `party-player-master-<target>-<suffix>.AppImage.sig` / `-setup.exe.sig`
- `sbom-<suffix>.cdx.json`
- `party-player-<suffix>-release.json`
- `latest.json`
- `SHA256SUMS-<suffix>`

Every build job calls `just` recipes:
`release-build-desktop`/`release-stage-desktop`,
`release-build-android`/`release-stage-android`, and `release-sbom`. The publish job
uses `release-assemble`, `release-publish` and `release-dispatch-site`.

## Tag provenance and publishing flow

1. Merge code to `main`; CI runs the quality gates (docs/spec-only merges run only the
   fast repository checks). Wait for the `main` CI run to succeed.
2. Create and push a plain `vX.Y.Z` tag on that `main` commit. No version-bump branch
   or manifest edit is required.
3. On the tag, `verify-source` checks:
   - the tag matches `vMAJOR.MINOR.PATCH` and the tag commit is reachable from
     `origin/main`;
   - a successful `ci.yml` `push` run on `main` exists for the exact commit SHA.
4. The Release matrix builds frontend, desktop, Android and SBOM artifacts for the tag
   with the injected `x.y.z` version and uploads them in the same run.
5. `publish` downloads that run's `party-player-*` artifacts, runs `just
   release-assemble <tag> <commit>`, `just release-verify`, `just release-publish` and
   `just release-dispatch-site`, then uploads checksums.

If the tag is not on `main`, uses a malformed version, or lacks a successful `main` CI
run, `verify-source` fails with an actionable error. `workflow_dispatch` never
publishes, including when dispatched on a tag ref.

## Local checks

```bash
just check-workflows
just test-js
just release-suffix
just release-version
just release-verify <suffix> release-assets
just release-bump <version>   # optional base dev version refresh
```

`scripts/release-version.mjs` resolves `GITHUB_REF_TYPE=tag`/`GITHUB_REF_NAME` (or
`PARTY_RELEASE_TAG`) to a validated `vX.Y.Z` release version and falls back to the
`package.json` base version for development builds. `scripts/release-suffix.sh`
respects tag builds and otherwise prefers `RELEASE_COMMIT_SHA`, then `GITHUB_SHA`, then
`git rev-parse HEAD`. `scripts/ci-classify-changes.sh`, suffix and build-version
behavior are covered by `scripts/ci-workflow.test.mjs` and
`scripts/release-version.test.mjs` through `just test-js`.

## Signing keys and local arguments

Release builds use GitHub Actions secrets (values are never in the repo):

- desktop updater: `TAURI_SIGNING_PRIVATE_KEY`,
  `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`;
- Android: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
  `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`.

For local signed builds, pass the private signing directory explicitly via the `just`
variable or environment variable; there is no default path and no private path is
stored in the repository:

```bash
just keys_dir="/path/to/private/signing" release-build-desktop ...
just keys_dir="/path/to/private/signing" build-android-release
```

`scripts/keys-env.sh` validates permissions when available, loads the key/keystore path
into the build environment and never prints secret material. Password environment
variables must still be exported separately. Never commit signing files, passwords,
`credentials.txt` or generated `keystore.properties`.

## Dependabot

`.github/dependabot.yml` enables weekly version updates targeted at `develop` for:

- **Cargo** at `/`;
- **npm/pnpm** at `/` (covers the workspace and `apps/master`);
- **GitHub Actions** at `/`.

Minor/patch version updates are grouped; major updates remain separate. Security updates
are enabled in repository settings and are not grouped. Dependabot PRs are maintenance
changes: they must pass CI and are not auto-merged; functional adaptation requires a
Spec Kit spec. Generated Android Gradle files, the pinned `Containerfile` and the Rust
toolchain file are not Dependabot-managed to avoid drift with workflow pins.

## Wiki mirror

User guides are canonical in `docs/users/`, with `docs/wiki/Home.md` as the Wiki home
template. `just docs-wiki-build` builds and validates `build/wiki/`;
`just docs-wiki-sync` checks docs and pushes the generated pages to the repository Wiki
remote. The Wiki repository must exist first (create the first page once in GitHub if
needed). Never edit the Wiki as the source of truth; edit repository docs and sync.

## Repository security settings

Maintainers should keep these GitHub settings enabled:

- Dependabot alerts and Dependabot security updates;
- secret scanning and push protection;
- private vulnerability reporting;
- branch rulesets on `main` and `develop` requiring pull requests, CI checks and
  blocking force-push/deletion;
- automatic deletion of merged branches.

These settings complement the repository files but are configured in GitHub repository
settings, not in source code.
