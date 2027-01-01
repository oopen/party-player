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
2. Choose **Start party**. The Master starts its embedded guest server, preferring the
   saved port `43123`, advertises a local network address and opens the optional OpenTunnel
   remote route using the port actually bound.
3. A QR code appears in the invite card. The OpenTunnel QR is selected by default when
   remote access is active; switch the LAN/Tunnel selector to show the local network QR.
4. Guests scan the QR or open the shared link. The raw invite URL is never printed; use
   **Share** or **Copy** to send it.
5. To restart guest access, use **Restart party**. Running guest and screen sessions are
   preserved and reconnect automatically once the server is back. **Stop party** closes
   guest access and tears down the remote route; active guests receive an explicit
   `party-stopped` close and must join again after the host restarts the party.
6. Closing and reopening the app resumes the current session automatically: the Room
   members and pending joins, the current track and the exact Up next queue order are
   restored, and guests reconnect with their existing session. Use **Start new room** in
   the Party runtime controls to clear all participants, revoke guest sessions and empty
   Up next; your host name, library, likes, history and settings stay.
7. If the preferred port is unavailable, the party still starts on another port and the
   Master shows a warning asking you to reshare the new link/QR. The saved preferred port is
   kept and retried on the next start; use **Reset preferred port** in the host access
   controls if needed. If the OpenTunnel public URL changes after a restart, old tunnel
   links stop reaching the party, so reshare the new tunnel link/QR; LAN links follow the
   bound port.

The party screen is available from **Share → TV screen** or by opening `/screen` on a
second display. It shows now playing, up next, lyrics, presence, the clock and the QR
invite in a read-only layout.

## Search and add music

The **Search** workspace is the home screen.

- Type a song, artist or mood, choose a provider filter if needed and select a result
  to add it to the queue. Click an artist name or an artist suggestion to filter the
  results to that artist; remove the artist chip to return to the full result set.
- Use **ArrowDown/ArrowUp** in the search field to preview suggestions in place; ArrowUp
  past the first suggestion (or Escape/blur) restores the term you typed. Enter selects
  the highlighted suggestion without submitting a previewed query early. Suggestions
  merge the same artist across local library, history, SoundCloud and YouTube into one
  row showing every available provider, and the list expands to fit the viewport without
  unnecessary clipping.
- Follow an artist from an artist filter/results header with **Follow**. **Followed
  artists** stays visible in Search (with a compact hint when empty), keeps a persisted list
  with cached latest tracks, refreshes automatically at startup at most once per day, and
  offers a **Refresh** button for manual updates; follow toggles and cards let you reopen an
  artist or unfollow it. Subscriptions are saved in app data immediately so folder changes,
  restarts or cache cleanup do not remove them.
- Paste a YouTube or SoundCloud track link into the search field (or share it to Party
  Player on Android / pass it to the desktop binary) to resolve the track and add it to
  the queue. Only allowlisted YouTube/SoundCloud hosts are accepted; the resolved row has
  an **Open link** action that opens the provider externally (xdg-open/browser on desktop,
  default app on Android).
- Search suggestions and history are available from the search bar. Typing also surfaces
  matching titles from **Sounds & collection**; selecting one queues it directly.
- **Search duration filter** in Settings hides results at or above the configured
  limit and hides results with unknown duration (for example live streams). It applies
  to both Master and guest searches.
- **ReccoBeats enrichment** in Settings can be enabled or disabled; it is optional,
  cached and failure-tolerant.

Long titles are shortened to the 120-character proposal limit. Duplicate or failed
additions show clear feedback. Scrolling near the bottom of search results automatically
loads more pages. Search rows and collection suggestions show a **Cached** badge for
already cached music and a **Local** badge for local-folder tracks. Guests can queue
host local-folder tracks shown in search as long as the file remains available in your
Sounds collection; no filesystem path is shared with guests.

Format/quality badges use a visual scale from **red → orange → yellow → green**
(neutral grey when unknown), computed from codec/container, bitrate and, when available,
bit depth and sample rate (for example `FLAC · 24-bit · 96 kHz` or `Opus · 160 kbps`).
The text is always present alongside the colour for accessibility. The same shared
search workspace, artist selection, album grouping, badges and quality scale are used on
Master and Guest; host-only actions such as removing queued tracks remain Master-only.

Some SoundCloud tracks only expose a short preview snippet instead of a full stream.
Party Player rejects those previews with a clear message instead of caching or playing a
30-second clip as the full track; stale cached previews are cleaned up automatically on
the next play attempt.

## Sounds and local music

The **Sounds** workspace collects cached tracks from YouTube/SoundCloud and music
folders on the host device in one library.

- **Music folders** in the Sounds header opens the folder manager dialog: add folders
  with the multi-folder picker, enter a path manually, rescan or remove folders without
  cluttering the library. Clicking the activity bar below the header also opens this
  dialog. Folders are scanned recursively for common audio formats
  (MP3, M4A/M4B/MP4 AAC/ALAC, AAC, FLAC, WAV PCM/ADPCM, CAF, OGG/OGA Vorbis/Opus, Opus,
  WebM, MKV with supported codecs). Embedded tags (title, artist, album, album artist,
  genre, year, track/disc, format) are read, with filename `Artist - Title` fallback.
- Adding or rescanning folders runs in a low-priority background queue: the folder
  manager closes immediately after selection, folders show queued/scanning status, and
  you can reopen it to add more folders while earlier scans continue. Large folders
  (including thousands of tracks on an Android SD card) are enumerated in batches with
  no 10 000-track cap; the folder card shows how many tracks have been discovered while
  scanning.
- On Android, the folder picker uses the system Storage Access Framework (SAF) on
  internal storage and SD cards, keeping persistent read access without copying files.
  Folder cards label the storage medium (Internal storage or SD card) so two folders
  named `Music` stay distinguishable. Library rows show the detected container/codec,
  bitrate, bit depth and sample rate in the coloured quality badge. SAF tracks are read
  directly through their system descriptors; no audio is copied into app storage.
- The library uses four clear concepts:
  - **File scan** finds audio files in a folder without opening them.
  - **Tag reading** automatically reads lightweight tags (title, artist, album, duration,
    genre, year, format) in the background. A global progress bar below the header shows
    progress without blocking navigation or audio; large libraries update in small
    incremental batches. Reads that fail keep the filename fallback, and a folder or
    track can be used immediately. You can **Pause**, **Resume** or **Stop** tag reading
    from the activity bar; pending tags stay queued and resume later. Tag reading keeps
    running while music is playing or paused, and only pauses on battery/power-saver if
    the battery policy is enabled.
  - **DJ analysis** computes BPM, beatgrid, key, style tags, energy, vocal score, loudness
    and waveform **on demand only**: for the current track and the next two queued
    tracks. Imported or unqueued tracks stay **On demand**; there is no full-library
    background analysis and no manual full-library reanalysis button. Completed tracks are **DJ-ready**
    and cached; failed tracks retry when they re-enter the current/queued window.
  - If an older build left background DJ jobs behind, they are cleaned up automatically;
    any residual job is shown as `Background DJ analysis · N tracks` with a **Stop**
    button that clears it without touching playback or DJ-ready tracks.
- Pausing playback never pauses tag reading or DJ analysis, and stopping, skipping or
  removing playback immediately releases any pending work. Analysis runs below
  playback/UI priority with bounded CPU threads; interrupted tracks are retried instead
  of being saved as partial results. The activity bar shows the active phase, progress
  and pause reasons; clicking it opens the **Music folders** dialog.
- The native multi-folder picker is available on desktop (path entry remains available)
  and on Android via the system folder picker (internal storage or SD card). If a
  provider cannot grant persistent folder access, Party Player asks you to choose a
  folder from device storage instead of claiming access was revoked.
- **Rescan** refreshes a folder after files were added or removed. There is no manual
  full-library or per-track reanalysis action: queue a track to analyze it on demand.
- Search by title, artist, filename or folder, filter by source (all/cached/folders),
  style and artist, and sort by title, artist, duration, BPM or recent additions.
- **Queue** adds a row to the normal fair queue. Local files use an opaque library ID;
  guest devices never see filesystem paths. Cached tracks remain queueable offline.
- Removing a folder from Sounds only removes it from the library; files on disk are
  untouched. Party Player never writes analysis or waveform files into your music
  folders.

## The fair queue

Pending tracks are grouped into **sliding rounds**:

- Each participant can have one pending track per round, with unlimited future rounds.
- A newcomer joins the active round before already queued future rounds.
- Host moderation can remove a queued title and free that participant's slot.
- Tracks inside each round are ordered by BPM, style and energy compatibility, starting
  from the previous round's last track.
- **Up next** shows round separators, BPM/style metrics, and a per-track analysis
  progress bar with stage markers (Waveform, BPM, Style, Details, Done) while work is in
  progress; completed analyses collapse to a compact **DJ-ready** marker, with cache/
  prefetch status and retry when analysis fails.
- **History** is its own workspace: previous tracks appear once with their latest play
  first, older repeats are collapsed, search filters the unique list, and cached tracks
  can be replayed offline.
- The right-hand Up next column contains only the queue; History no longer shares it.

Use the remove button on a queue row to moderate the queue. Host overrides are recorded
in the party history.

## Playback controls

- The sticky **Now Playing** dock shows artwork, waveform, progress, play/pause, skip,
  volume and an expand button.
- **Expand** opens the full player with large artwork, waveform, transport and lyrics.
- On desktop, start typing any letter or number outside an input to focus the search
  field and type there directly.
- Press `Space` to play/pause, `Ctrl/Cmd+K` or `/` to focus search, and `Esc` to close
  dialogs. Some shortcuts depend on the focused control.
- Seeking works during normal playback and during active Auto-DJ transitions; seeking
  cancels the current mix and replans from the new position.

## Skip voting and moderation

- A guest pressing **Skip** casts an automatic **Yes** vote on the current track;
  **Keep** casts **No**. Absence counts as keep. Connected guests receive a small
  notification naming the requester with quick Skip/Keep actions when a vote opens.
- A skip motion passes on a strict majority of eligible online participants.
- Each participant gets one final vote per track, and there is one motion per track.
- The host **Skip** button is an immediate host override, while **Remove** on a queue
  row moderates up-next tracks.
- A passed skip cancels any active download without counting the track as played.

## Auto-DJ

Open **Settings → Auto-DJ** and choose a profile:

- **Smart** (default) chooses the best available transition from analysis data,
  including early intro/outro cuts and handoffs aligned to the detected outro cue.
- In **Smart**, the Transition sheet also selects the mix mode: **Balanced** (default,
  conservative effect gates) or **Bold** (prefers bigger effects when the safety gates
  pass). The sheet lists all ten styles including Reverb blend and Riser build.
- **Smooth** uses fades and crossfades only and keeps the conservative behavior.
- **Off** plays full tracks with standard fades.

Smart analysis combines BPM, beat/downbeat timing, style tags, energy, vocal presence,
key (Camelot) and loudness. New analyses and cached tracks with an existing energy curve
detect long intros and outros and refine intro/outro cues automatically (cached tracks
are refined in memory without rewriting files or forcing reanalysis). For Smart only,
early cuts can trim up to 90 seconds (or 50%) of the outgoing outro and up to 60 seconds
(or 40%) of the incoming intro, but only on trusted, downbeat-aligned cues and never
before the minimum played portion of the song (at least 90 seconds and 55% of the track
when it is long enough). If a cue is missing, uncertain or off-grid, Smart falls back to
its previous conservative behavior or a plain timed fade; short tracks with no safe room
are not cut early.

When a reliable outro cue is available, Smart's downbeat-based styles (including
**Echo out**) start at a downbeat near that cue instead of waiting for the final seconds
of the track. A later phrase boundary near the end no longer overrides a clearly earlier
cue-aligned handoff. If analysis or the next track is not ready, or a planned handoff
window has already passed (for example after seeking), Smart replans to the next valid
future downbeat or falls back to a timed fade — playback is never blocked and no
time-stretch is used. **Smooth** and **Off** do not use these aggressive Smart cuts.

The upcoming transition is shown with the next track in Now Playing/Up next and can be
overridden for the next handoff. Auto-DJ also displays mix markers on the waveform.

### Automatic queue fill

Automatic queue fill is separate from Auto-DJ transitions:

- Nothing is added automatically when the app launches on an empty queue.
- Once you start playback of a queue/playlist, the feature arms; when that queue finishes
  it adds exactly one track from your most-liked artists (or playback history), avoiding
  the last 20 played tracks. While enabled, it keeps filling each time the queue drains.
- Use **Add a track automatically** in the empty queue panel or
  **Settings → Automatic queue fill** to add one track on demand. A manual track or
  removal always wins over a pending auto-filled track.

### Host identity

In **Settings → Host identity**, only the **Host display name** is editable. The badge
label is permanently **Host** on Master, Guest, TV, notifications and audit; older
custom labels are ignored.

## Lyrics

Use the captions button or expand Now Playing to open lyrics. Lyrics come from LRCLIB, are cached
locally and attributed to LRCLIB. Synchronized LRC lyrics highlight the active line and
auto-scroll; click a line to seek. Instrumental breaks appear as `♪` markers. Plain
lyrics appear when no synced version exists, and clear empty/offline states are shown.

## Notifications

The bell in the Master header opens the notification center. Notifications are generated
from authoritative party events, not screen refreshes, for guest joins/requests, approved
joins, guests going offline, quitting or being removed, skip votes and track likes.

- Toasts appear while the Master is active; related events (such as repeated likes on one
  track or several guests going offline together) are grouped with a count.
- Unread counts, timestamps, category filters, mark-all-read and clear work in the panel.
  History is stored locally and stays Master-only.
- **Settings → Notifications** lets you enable or disable guest presence, skip-vote and like
  categories, or mute all notification toasts. Muted categories still keep history, marked
  as muted, unless you turn them off.
- Transient WebSocket reconnects and brief network blips do not create notifications.

## Room and guests

- **Room** consolidates join requests, join policy and moderation.
- Choose who can join: open, approval required or closed.
- Online presence requires a live heartbeat-verified WebSocket connection. A guest whose
  phone sleeps, browser is closed or Wi-Fi drops is shown offline immediately and remains
  in Room indefinitely, with their session cookie and Up next tracks preserved so they can
  return at any time without scanning a new QR code.
- Guests can use **Leave party** in Room to leave the guest list deliberately. Their pending
  queue entries stay in Up next and their session cookie remains valid so they can rejoin
  under the current join policy later. Leaving does not stop the music currently playing,
  even if that guest proposed the track.
- Remove a guest from the Room panel; host overrides are attributed in history. Removed
  guests and revoked sessions are disconnected immediately.
- **Host access controls** in the Share workspace let you **Rotate invite link** (old links
  and QR codes stop working and new ones are broadcast to the party screen) and **Revoke
  all guest sessions** (active guests are disconnected and must scan a new code).

## Party screen

Open **Share → TV screen** or open `/screen` in a browser on a TV/second display.
The party screen is read-only and mirrors the Master presentation: hero artwork,
waveform, up next with rounds and badges, lyrics, presence, clock and a large QR invite
with LAN/Tunnel selector. Click the page or press fullscreen for presentation mode; the
cursor hides automatically.

## Data and privacy

Party Player stores settings, history, likes, cache, lyrics, analysis, the Sounds
collection index, notification history, the persisted room/Up next session (in the local
SQLite database) and guest-server state locally. Guest-server state includes the invite
token, signed guest sessions, signing secret, preferred port and server instance id so
guests can reconnect after restarts; on Unix these files are user-only readable and
tampered state is discarded safely. It does not send telemetry or create
accounts. Folder paths stay on the Master device; guest track references contain only
provider, opaque ID, title and public metadata. Guest invites use a token in the URL
fragment exchanged for a signed revocable session; tokens, sessions and signing secrets are
never logged.

To reset local data, close the app and remove its application data directory, or remove
the app data from the device settings.
