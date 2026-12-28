# Security Policy

## Supported versions

Security fixes are provided for the latest published release line. Older releases may
require a manual upgrade to the latest version.

## Reporting a vulnerability

Please do not open a public issue for security vulnerabilities.

Use GitHub's private vulnerability reporting:

<https://github.com/oOpen/party-player/security/advisories/new>

Include a description of the issue, affected version, reproduction steps, potential
impact and any suggested mitigation. Never include private signing keys, passwords,
session tokens or personal data in a report.

Maintainers will acknowledge the report, investigate it privately and coordinate a fix
and disclosure timeline with the reporter.

## Security model and scope

Party Player is local-first:

- The Master desktop application is the single authority for party state, media
  resolution and playback.
- Guests join through a browser served by the Master; the guest listener must never
  expose host/admin operations.
- Remote access uses an opt-in OpenTunnel HTTPS/WSS route and is torn down with the
  party.
- No telemetry is collected.

In-scope examples include authentication or session bypasses, guest-to-host privilege
escalation, unsafe tunnel header trust, arbitrary file access, updater signature or
checksum verification bypasses, and secret leakage in logs or release artifacts.

## Signing keys and repository hygiene

- Release signing keys, Android keystores, passwords and GitHub Actions secret values
  are never committed to this repository.
- Local signing material stays outside the repository and is supplied explicitly to
  local commands when needed; no default private path is stored in the codebase.
- Signing secrets are stored only as GitHub Actions secrets and injected at build time.
- Dependabot alerts, security updates, secret scanning and push protection are enabled
  for the public repository.
- If you believe a signing key or token was exposed, report it privately immediately.
