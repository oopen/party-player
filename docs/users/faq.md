# FAQ

## Do guests need to install an app or create an account?

No. Guests scan the QR code or open the invite link in a browser. Sessions are
party-scoped and revocable; no account is required.

## Does Party Player work without internet?

The party can run on the local network and play tracks that are already cached. Search,
downloading new tracks, lyrics and model/metadata enrichment need internet access.
OpenTunnel remote access also needs internet access.

## Why can't guests on my Wi-Fi open the invite?

- Confirm the Master and guest devices are on the same network.
- Allow Party Player through the host firewall for the local network.
- Try the LAN QR code in the invite card instead of the OpenTunnel QR.
- Some venue networks isolate clients; use a hotspot or the OpenTunnel remote invite.

## What is OpenTunnel?

OpenTunnel is an opt-in relay that gives the party an HTTPS/WSS address for remote
guests. It starts only when the host starts the party and is torn down when the party
stops. The LAN works independently if the tunnel is unavailable.

## Is my data sent to a server or telemetry service?

No. Party state, history, likes, cache, lyrics and analysis stay on the host machine.
Party Player sends no telemetry. The Master contacts media providers and optional
enrichment services only to resolve requested tracks and metadata.

## Which audio quality and formats are used?

Party Player plays the best available stream from the selected provider without lossy
re-encoding. It supports Opus/WebM and AAC/M4A playback with fades and static loudness
gain, plus local MP3, M4A/M4B/MP4 (AAC/ALAC), AAC, FLAC, WAV (PCM/ADPCM), CAF, OGG/OGA
(Vorbis/Opus), Opus, WebM and MKV with supported codecs. Local files expose codec,
bitrate, bit depth and sample rate. Quality badges use a red → orange → yellow → green
scale (grey when unknown) based on format, bitrate and bit depth/sample rate; the text
label is always shown. Auto-DJ never time-stretches tracks.

## Why does the queue stay empty at launch?

Automatic queue fill never adds a track at startup. It arms when you start playback of
your queue and adds one suggested track when the queue finishes (if enabled). You can
also press **Add a track automatically** in the empty queue panel or Settings.

## Why can't a SoundCloud track be played?

Some SoundCloud tracks only offer a short preview snippet instead of a full stream.
Party Player shows a clear preview-only message rather than playing or caching the
30-second clip as the complete track. Existing cached preview files are detected and
cleaned up automatically; seeking on truncated audio is clamped to the real duration or
reported as a clean error.

## How does skip voting work?

A guest clicking **Skip** votes yes automatically; **Keep** votes no. A skip passes on a
strict majority of eligible online participants. Each participant gets one final vote per
track, and only the currently playing track can be skipped. The host can always use the
host override.

## Why does Auto-DJ sometimes use a simple fade?

If analysis for the current or next track is missing, still loading, low-confidence or
incompatible, Auto-DJ falls back to a plain timed fade. This keeps playback reliable and
never blocks the queue. You can choose **Off**, **Smooth** or **Smart** in Settings.

## Where do lyrics come from?

Lyrics are provided by LRCLIB and cached locally. The app tries to match title, artist
and duration strictly so it does not show unrelated lyrics. Instrumental breaks appear
as `♪` markers.

## Why are some long tracks missing from search?

The host's **Search duration filter** is enabled by default with an 8-minute limit. It
hides results at or above the limit and results whose duration is unknown, such as
lives. The host can change or disable it in Settings.

## Why is there no macOS or iOS build?

Apple builds are intentionally not part of the current release matrix. The codebase is
structured around Tauri and the existing supported platforms; community follow-up would
be needed for Apple packaging and signing.

## The Android update fails with a signature error

Early `v0.1.0` Android APKs were debug-signed. Uninstall that copy once and install a
`v0.1.1` or newer release-signed APK. Future updates can then install over the app.

## Where are settings, history and cache stored?

They live in the operating system's per-user application data directory. Removing that
directory (after closing the app) resets settings, history, likes, cache and analysis.

## Can I reuse my own music files?

Yes. Open **Sounds** in the Master app, add one or more music folders (or use a folder
path manually) and queue tracks from the library. Scanning and lightweight tag reading
continue in the background, so you can close the folder dialog and add more folders while
a progress bar at the top of the app follows the work. Large folders (10 000+ tracks on
an Android SD card) are supported in batches without a hard limit. On Android, folders
picked through system storage (SAF) on internal storage or an SD card are read in place
too. Full DJ analysis (BPM, key, style, waveform) happens on demand when a track is added
to the playback queue or becomes the current track, so importing a huge library does not
automatically analyze every track. Party Player reads the files in place, never copies or
modifies them, and stores tags and analysis in its own app data. You can also re-queue
cached YouTube/SoundCloud tracks offline from the same library.

## Party Player is free software — can I modify it?

Yes. It is licensed under AGPL-3.0-or-later. See [LICENSE](../../LICENSE) and
[THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md), and read
[CONTRIBUTING.md](../../CONTRIBUTING.md) before opening a pull request.
