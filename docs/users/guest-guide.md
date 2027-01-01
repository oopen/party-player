# Guest guide

Party Player guests use a normal phone browser — no app install, no account and no
download required.

## Join a party

1. Scan the QR code shown by the host or the party screen, or open the shared invite
   link.
2. Enter a display name.
3. If the host requires approval, wait until your join request is accepted. Otherwise
   you join immediately.

Your nickname is remembered for the next time you join. If the connection drops, the
host restarts the party or the host reopens the app, the room and Up next queue resume:
the guest page keeps what it was showing, shows **Reconnecting…**, and rejoins
automatically with exponential backoff. Your session and queued tracks are preserved. Only
an explicit **Leave party**, a revoked session, the host starting a new room or the host
stopping the party ends your active guest view; after an explicit leave your queued tracks
stay in Up next and your session cookie remains valid for rejoining under the current join
policy. A phone waking from sleep or a brief Wi-Fi drop reconnects on its own.

If the host restarts the party on a different port or tunnel URL, old links may stop
working. Reopen the code or link the host shares again; your existing session usually
still resumes without joining again.

## Search and propose music

Use the **Search** tab:

- Type a song, artist or mood, pick a provider filter if you want, and choose a result
  to add it to the queue.
- Search uses the same shared workspace, logic and controls as the Master: suggestions
  scroll fully within the viewport and show artist icons, provider and Cached/Local
  badges; ArrowDown/Up previews suggestions in the input and restores the typed term
  when returning to the top; provider filter chips with counts, duration filter,
  clickable artists with a removable artist chip, album grouping, infinite
  scroll/Load more and the same colour-coded quality badges are included. The waveform
  in the player bar/sheet and TV screen is the same shared component used by Master.
- Paste a YouTube or SoundCloud track link to resolve and add it. The resolved row can
  open the provider link externally.
- The host can enable a **search duration filter**; results above the limit and live
  results with unknown duration are hidden and apply to everyone.
- Long titles are shortened to fit the queue.
- Scrolling to the bottom of search results loads more results automatically. Results
  already cached on the host show a **Cached** badge; local-folder tracks show **Local**
  and can also be added to the queue when the host's collection still has the file.
  Quality/format badges use a red→orange→yellow→green scale based on codec, bitrate
  and bit depth/sample rate (grey when unknown) with readable text labels.
- When someone opens a skip vote, other guests receive a small notification naming them
  with quick **Skip** / **Keep** actions.

After proposing a track, you appear in the fair queue and the lobby updates instantly.

## Queue and fair rounds

Open the **Queue** tab to see:

- the current round and upcoming rounds;
- your pending track and everyone else's;
- BPM/style badges and cache status;
- the fair ordering chosen by the host.

Each participant can have one pending track per round; you can add more for later
rounds. A late newcomer joins the active round first, and the host can moderate the
queue.

## Now playing

The fixed player bar shows the current track, artwork, progress and skip controls.
Tap the artwork or player to open the full-screen guest player sheet (shared with the
Master Now Playing deck) with:

- large artwork/backdrop and read-only waveform/progress;
- track metadata, like button and skip-vote controls;
- Escape / Android back closes the sheet and restores focus.

Guests do not fetch or display lyrics; the read-only TV screen shows synchronized lyrics
when available, with highlighting and a plain/fallback state. Instrumental breaks are
shown as `♪` markers on the TV screen.

The Guest/TV web apps are built Svelte bundles served by the host. On HTTPS (including
OpenTunnel) the guest shell installs as a PWA with a generated service worker that
precaches the app shell/assets and bounds thumbnail caching; API/session/WebSocket data is
never cached. On plain LAN HTTP the app still works normally but service-worker
installation is skipped by browsers.

## Skip voting

- Press **Skip** to open or join a vote on the current track. Your click counts as a
  **Yes** vote.
- Press **Keep** to vote **No**. Not voting counts as keep.
- A skip passes only with a strict majority of eligible online participants.
- Each person gets one final vote per track; the vote applies only to the currently
  playing track.

## Likes and room

- Tap the heart to like a track; likes are shared across Now Playing, queue, history
  and the party screen.
- The host is shown with their chosen display name and the permanent **Host** badge.
- Open the **Room** tab to see who is online, the join policy and the TV screen link.
- If a join is pending, the host sees it in the Room panel and can approve or reject it.
- If you only lose connection, you stay visible as offline indefinitely and your queued
  tracks stay in Up next; reconnect or reopen the link to resume with the same session.
- Use **Leave party** in Room to leave the guest list deliberately. Your queued tracks stay
  in Up next and your session cookie remains valid so you can rejoin later according to the
  host's join policy. The host can still remove a guest and their queue explicitly.

## Party screen (TV)

If a TV or second screen is available, the host can open the party screen. It restores
the classic read-only presentation: now-playing hero card with track facts and presence
footer, lyrics panel, invite panel with a scannable LAN/tunnel QR code and copy/share
controls, up-next queue on the right (stacked and scrollable on small screens), header
Live/Reconnecting status, fullscreen control and footer (reconnection warning only when
needed). The screen is read-only.

## Privacy and tips

- Your device talks only to the host's Master app; Party Player has no cloud account
  and no telemetry.
- The invite token stays in the URL fragment and is exchanged for an `HttpOnly`, signed,
  revocable session cookie. The host can rotate the invite link or revoke all guest
  sessions at any time; revoked guests must scan a new code.
- Use the same Wi-Fi as the host for the LAN link. If you are remote, use the OpenTunnel
  invite shown by the host.
- If the invite does not load, confirm you are on the venue network or ask the host for
  the remote link and to check their firewall.
