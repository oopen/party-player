# Party Player

**Good music, fair turns.**

[![CI](https://github.com/oOpen/party-player/actions/workflows/ci.yml/badge.svg)](https://github.com/oOpen/party-player/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/oOpen/party-player)](https://github.com/oOpen/party-player/releases/latest)
[![License](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20Android-2f855a)](#download)

Party Player turns one computer into the heart of a collaborative party playlist.
The **Master** app plays music through your speakers, serves a zero-install guest web app
over the local network, and optionally opens a secure remote route so friends can join
from anywhere.

Guests scan a QR code, search YouTube or SoundCloud, add tracks to a fair queue, vote to
skip only the current song, and follow the party from their phone. No accounts, no
installs and no cloud backend.

![Party Player Master console](docs/assets/screenshots/master-console.webp)

## Why Party Player?

- **Fair by design** — sliding rounds give each person a fair turn; one title per
  participant per round with host moderation and transparent ordering.
- **Zero-install guests** — join from any phone browser with a QR code; the Master serves
  the guest UI and real-time WebSocket updates directly.
- **Smart Auto-DJ** — BPM, style, energy and harmonic analysis drive beat-aligned,
  bass-swap, filter or long-blend transitions with a safe fade fallback.
- **SoundCloud + YouTube** — built-in providers, search suggestions, duration filtering,
  artwork, lyrics from LRCLIB and persistent playback history.
- **Lyrics everywhere** — synchronized lyrics on the Master, guest view and party screen.
- **A real party screen** — a read-only TV/kiosk view mirrors now playing, queue,
  lyrics, QR invite and presence.
- **Private by default** — local-first, no telemetry, no accounts; remote access is
  opt-in and closes with the party.
- **Up-to-date everywhere** — signed desktop self-updates and verified Android APK
  updates with explicit user confirmation.

| Guest web app | Party screen |
| --- | --- |
| ![Guest search on mobile](docs/assets/screenshots/guest-search.webp) | ![Party screen](docs/assets/screenshots/party-screen.webp) |

## Download

Get the latest signed release from
[GitHub Releases](https://github.com/oOpen/party-player/releases/latest):

| Platform | Artifacts |
| --- | --- |
| **Linux** (amd64, arm64) | standalone binary and AppImage |
| **Windows** (x64, arm64) | standalone `.exe` and NSIS installer |
| **Android** (arm64-v8a, armeabi-v7a, x86_64, x86) | release APK per ABI |

Apple builds are not part of the current release matrix.
See [Installation](docs/users/install.md) for step-by-step instructions and
[Updates](docs/users/updates.md) for update behavior.

## How it works

1. **Start the party** on the Master app. It opens the guest server, local network QR
   invite and optional OpenTunnel remote route.
2. **Guests scan and search.** They propose music from YouTube or SoundCloud; the Master
   resolves, analyzes and caches tracks.
3. **The queue plays fairly.** Auto-DJ mixes compatible tracks, guests vote on the
   current track, and the party screen keeps everyone in sync.

New here? Read the [Host Guide](docs/users/host-guide.md) and
[Guest Guide](docs/users/guest-guide.md), or browse the
[GitHub Wiki](https://github.com/oOpen/party-player/wiki).

## Support Party Player

Party Player is free and local-first. Official funding channels are currently pending;
when maintainers configure them, the Master app shows them on its **Support** page
alongside non-financial ways to help. You can support the project today by sharing it,
starring the repository, reporting bugs, joining discussions and improving code,
documentation or translations. The Master also has a **Contributors & Sponsors** page
for public contributors and opt-in sponsors.

See [Support and contributors](docs/users/support.md) for the in-app pages, privacy
details and optional reminder controls, and [SUPPORT.md](SUPPORT.md) for community
support channels.

## Documentation

- **For everyone:** [documentation index](docs/README.md) and
  [user guides](docs/users/)
- **For contributors:** [CONTRIBUTING.md](CONTRIBUTING.md) and
  [developer guides](docs/developer/)
- **Community standards:** [Code of Conduct](CODE_OF_CONDUCT.md)
- **Security:** [SECURITY.md](SECURITY.md)
- **Support:** [SUPPORT.md](SUPPORT.md) and
  [Support and contributors](docs/users/support.md)

## Development

Party Player is a Rust workspace plus a Tauri 2 + SvelteKit Master app. The project uses
**Spec Kit** (mandatory for features), git-flow and a single command entry point:
the [`justfile`](justfile).

```bash
just env-doctor    # check host prerequisites
just check-all     # formatting, lint, docs, versions and offline tests
just test-all      # Rust and JavaScript tests
just dev-native    # run the Tauri Master with Vite HMR
```

Start with [docs/developer/setup.md](docs/developer/setup.md), then follow
[docs/developer/spec-kit.md](docs/developer/spec-kit.md) before opening a feature pull
request.

## License and credits

Party Player is free software licensed under the
**GNU Affero General Public License v3.0 or later** (`AGPL-3.0-or-later`).
See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Source code and releases: <https://github.com/oOpen/party-player>.
