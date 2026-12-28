# Host guide

This guide covers running a party from the **Master** app: starting guest access,
searching for music, managing the queue and configuring Auto-DJ.

## Before the party

- Connect the computer to the venue Wi-Fi or hotspot.
- Connect speakers or headphones and check the output volume.
- Allow Party Player through the firewall if devices on the local network cannot open the
  invite link.
- Open **Settings → App updates** and check for the latest version.

## Start the party

1. Open the **Share** workspace.
2. Choose **Start party**. The Master starts its embedded guest server, advertises a
   local network address and opens the optional OpenTunnel remote route.
3. A QR code appears in the invite card. The OpenTunnel QR is selected by default when
   remote access is active; switch the LAN/Tunnel selector to show the local network QR.
4. Guests scan the QR or open the shared link. The raw invite URL is never printed; use
   **Share** or **Copy** to send it.
5. To restart guest access, use **Restart party**. **Stop party** closes guest access
   and tears down the remote route.

The party screen is available from **Share → TV screen** or by opening `/screen` on a
second display. It shows now playing, up next, lyrics, presence, the clock and the QR
invite in a read-only layout.

## Search and add music

The **Search** workspace is the home screen.

- Type a song, artist or mood, choose a provider filter if needed and select a result
  to add it to the queue.
- Search suggestions and history are available from the search bar.
- **Search duration filter** in Settings hides results at or above the configured
  limit and hides results with unknown duration (for example live streams). It applies
  to both Master and guest searches.
- **ReccoBeats enrichment** in Settings can be enabled or disabled; it is optional,
  cached and failure-tolerant.

Long titles are shortened to the 120-character proposal limit. Duplicate or failed
additions show clear feedback.

## The fair queue

Pending tracks are grouped into **sliding rounds**:

- Each participant can have one pending track per round, with unlimited future rounds.
- A newcomer joins the active round before already queued future rounds.
- Host moderation can remove a queued title and free that participant's slot.
- Tracks inside each round are ordered by BPM, style and energy compatibility, starting
  from the previous round's last track.
- **Up next** shows round separators, BPM/style badges and live cache/analysis status.
- **History** stores previous tracks with outcomes and lets you replay a cached track.

Use the remove button on a queue row to moderate the queue. Host overrides are recorded
in the party history.

## Playback controls

- The sticky **Now Playing** dock shows artwork, waveform, progress, play/pause, skip,
  volume and an expand button.
- **Expand** opens the full player with large artwork, waveform, transport and lyrics.
- Press `Space` to play/pause, `S` to skip, `Ctrl/Cmd+K` or `/` to focus search, `M` to
  toggle mute and `Esc` to close dialogs. Some shortcuts depend on the focused control.
- Seeking works during normal playback and during active Auto-DJ transitions; seeking
  cancels the current mix and replans from the new position.

## Skip voting and moderation

- A guest pressing **Skip** casts an automatic **Yes** vote on the current track;
  **Keep** casts **No**. Absence counts as keep.
- A skip motion passes on a strict majority of eligible online participants.
- Each participant gets one final vote per track, and there is one motion per track.
- The host **Skip** button is an immediate host override, while **Remove** on a queue
  row moderates up-next tracks.
- A passed skip cancels any active download without counting the track as played.

## Auto-DJ

Open **Settings → Auto-DJ** and choose a profile:

- **Smart** (default) chooses the best available transition from analysis data.
- **Smooth** uses fades and crossfades only.
- **Off** plays full tracks with standard fades.

Smart analysis combines BPM, beat/downbeat timing, style tags, energy, vocal presence,
key (Camelot) and loudness. The Director can plan fade out/in, beat-aligned fades,
bar-aligned crossfades, bass-swap crossfades, filter fades, downbeat cuts, long blends
and echo-out transitions. If analysis or the next track is not ready, it falls back to a
plain timed fade — playback is never blocked and no time-stretch is used.

The upcoming transition is shown with the next track in Now Playing/Up next and can be
overridden for the next handoff. Auto-DJ also displays mix markers on the waveform.

## Lyrics

Press `L` or use the captions button to open lyrics. Lyrics come from LRCLIB, are cached
locally and attributed to LRCLIB. Synchronized LRC lyrics highlight the active line and
auto-scroll; click a line to seek. Instrumental breaks appear as `♪` markers. Plain
lyrics appear when no synced version exists, and clear empty/offline states are shown.

## Room and guests

- **Room** consolidates join requests, join policy and moderation.
- Choose who can join: open, approval required or closed.
- Online presence uses live guest connections; disconnected guests disappear after a
  short grace period without losing their session or queued tracks.
- Remove a guest from the Room panel; host overrides are attributed in history.

## Party screen

Open **Share → TV screen** or open `/screen` in a browser on a TV/second display.
The party screen is read-only and mirrors the Master presentation: hero artwork,
waveform, up next with rounds and badges, lyrics, presence, clock and a large QR invite
with LAN/Tunnel selector. Click the page or press fullscreen for presentation mode; the
cursor hides automatically.

## Data and privacy

Party Player stores settings, history, likes, cache, lyrics and analysis locally. It
does not send telemetry or create accounts. Guest invites use a token in the URL
fragment exchanged for a revocable session; the token is never logged.

To reset local data, close the app and remove its application data directory, or remove
the app data from the device settings.
