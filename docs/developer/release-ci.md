# Release and CI

## Branching and versioning

Party Player follows git-flow:

- `main` holds released code;
- `develop` integrates features;
- work happens on `feature/<id>-<slug>`, `bugfix/*`, `release/*` or `hotfix/*`;
- merge with `--no-ff` after CI is green and delete finished branches.

Application version is stored consistently in `Cargo.toml` (workspace), the Master
Tauri `Cargo.toml`, root and Master `package.json`, `tauri.conf.json`,
`Cargo.lock` and Android `tauri.properties`. Use:

```bash
just release-bump 0.1.2
just check-versions
```

Android `versionCode` is derived from the semantic version; review `just check-versions`
before tagging. Never rewrite Git history or force-push release branches/tags without an
explicit maintainer decision.

## CI workflow

`.github/workflows/ci.yml` runs on pushes to `main` and `develop` (feature branches are
validated through pull requests to `develop`, avoiding duplicate push+PR runs) and on pull
requests to `main`/`develop`. A conservative `changes` job skips heavy work only for
docs/spec-only PRs; the `web` job runs `just build-web` once and uploads `master-frontend`
(`apps/master/build`) and `guest-web` (`build/guest`). Downstream jobs download both
artifacts:

- **rust:** Linux dependencies, `just check-rust`, `just test-rust` (party-server embeds
  `build/guest` at compile time);
- **js:** `just check-js`, `just test-js`, `just check-web-build`, `just check-scripts`,
  `just check-funding`, `just check-versions`, `just check-docs`, `just check-workflows`;
- **tauri:** Linux dependencies and `just build-tauri-debug` with `PARTY_PREBUILT_WEB=1`.

Composite actions under `.github/actions/` cache apt/Rust/Node/pnpm/Gradle dependencies;
`just check-workflows` runs pinned `actionlint` 1.7.7. The release workflow likewise has a
single frontend job that builds both web artifacts (`master-frontend-release` and
`guest-web-release`) and downloads them into every desktop/Android matrix job with
`PARTY_PREBUILT_WEB=1`, so no matrix job rebuilds the frontend. Tag publishing reuses the
verified `main` matrix artifacts after verifying provenance/ancestry instead of rebuilding.

CI has read-only repository permissions and cancels superseded runs on the same ref.
Workflow actions are pinned to commit SHAs with version comments and kept current by
Dependabot.

## Release matrix

`.github/workflows/release.yml` runs on pushes to `main`, on version tags `v*` and
manually via `workflow_dispatch`. Merging to `main` starts the full build matrix to
validate every target and stage artifacts without publishing; manual dispatch does the
same. Only tag refs run the `publish` job. Wait for the CI workflow (and the `main` matrix
run) to be green before creating and pushing a release tag.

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
`g<short-sha>` for manual/branch builds:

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

## Assembly and publishing flow

1. Matrix jobs build and stage artifacts, then upload GitHub Actions artifacts.
2. The publish job downloads all artifacts into `dist/`, then runs
   `just release-assemble <suffix> <commit>`:
   - rejects forbidden/duplicate assets;
   - validates all required files;
   - generates the release manifest, signed updater `latest.json` and
     `SHA256SUMS-<suffix>`;
   - runs `scripts/verify-release.mjs`.
3. `just release-publish <tag>` creates or updates the GitHub release and uploads all
   assets with `gh release upload --clobber`.
4. `just release-dispatch-site <tag>` sends a repository dispatch to
   `oOpen/oopen.github.io` when `SITE_DISPATCH_TOKEN` is configured.

Local dry checks:

```bash
just release-suffix
just release-verify <suffix> release-assets
just release-bump <version>
```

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
