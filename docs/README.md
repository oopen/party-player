# Party Player documentation

Start with the audience that matches your goal:

## For users

Everything about installing and running a party, without implementation details:

- [Installation](users/install.md) — download and install the Master app on Linux,
  Windows or Android
- [Host guide](users/host-guide.md) — run a party, manage the queue and Auto-DJ
- [Guest guide](users/guest-guide.md) — join from a phone and vote on tracks
- [Updates](users/updates.md) — desktop and Android update behavior
- [Support and contributors](users/support.md) — funding channels, contributor
  recognition, reminders and privacy
- [FAQ](users/faq.md) — networking, privacy, troubleshooting and common questions

The same user guides are mirrored on the
[GitHub Wiki](https://github.com/oOpen/party-player/wiki). Edit the source files under
`docs/users/` (and `docs/wiki/Home.md`), then run `just docs-wiki-sync`.

## For developers and maintainers

Technical documentation lives under [`developer/`](developer/):

- [Setup](developer/setup.md) — prerequisites, toolchains and `just`
- [Versions](developer/versions.md) — stable component versions and upgrade policy
- [Spec Kit workflow](developer/spec-kit.md) — mandatory specification process
- [Architecture](developer/architecture.md) — components, flows, storage and security
- [Playback and Auto-DJ](developer/playback-and-autodj.md) — fair rounds, voting,
  analysis, lyrics and transitions
- [Build](developer/build.md) — native, container, Tauri and Android builds
- [Testing](developer/testing.md) — offline tests, live probes and quality gates
- [Updates](developer/updates.md) — release checks, desktop updater and Android APK flow
- [Funding and support](developer/funding.md) — funding config, supporter update workflow,
  privacy rules and reminder backend
- [Release and CI](developer/release-ci.md) — git-flow, matrix, artifacts, signing,
  Dependabot and Wiki sync
- [Troubleshooting](developer/troubleshooting.md) — common build and environment issues
- [Documentation](developer/documentation.md) — documentation structure and checks

## Project and community

- [Contributing](../CONTRIBUTING.md)
- [Code of Conduct](../CODE_OF_CONDUCT.md)
- [Security Policy](../SECURITY.md)
- [Support](../SUPPORT.md)
- [Agent instructions](../AGENTS.md)
- [License](../LICENSE)
