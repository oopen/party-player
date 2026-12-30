# Feature Specification: Background Local Folder Scan and Full SAF Analysis

**Feature Branch**: `feature/028-background-local-folder-analysis`

**Created**: 2026-12-30

**Status**: Draft

**Input**: User request: when adding a local music folder, process scan/analysis in the background without blocking on the Music folders popup so more folders can be added while it finishes; show an analysis progress bar at the top of the UI; and deliver the complete Android SAF analysis (not scan-only) so SAF tracks no longer stay failed.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Add folders without blocking the UI (Priority: P1)

The host selects one or more local music folders (desktop picker/path or Android SAF picker). The Music folders dialog closes as soon as the selection is accepted; scanning, metadata probing and track analysis continue in the background. The host can continue using the app and reopen the dialog to add more folders while previous work is still running.

**Independent Test**: From the empty state and from the Music folders dialog, add folder A then immediately reopen the dialog and add folder B while A is still scanning/analyzing. The UI stays responsive, both folders appear, and both complete without manual intervention.

**Acceptance Scenarios**:

1. **Given** the Music folders dialog is open, **When** the picker/manual path returns valid folder(s), **Then** the dialog closes immediately, the folder(s) appear as queued/scanning, and a toast confirms background work.
2. **Given** folder A is scanning or analyzing, **When** the host adds folder B, **Then** folder B is queued and processed after A without cancelling or blocking the app.
3. **Given** the native picker is cancelled or a path is invalid, **Then** no background task is enqueued and the user receives the existing clear feedback.
4. **Given** two requests target the same folder, **Then** pending scans are deduplicated instead of running twice.
5. **Given** a folder is removed while its scan is queued/running, **Then** the scan is cancelled/ignored and no tracks or folder reappear.

### User Story 2 - Global top progress bar (Priority: P1)

Whenever a local folder scan or local track analysis is active or waiting, a compact, non-blocking progress bar is shown at the top of the Master UI on every workspace tab.

**Independent Test**: Add a large folder, switch between Search/Sounds/Queue tabs, and observe the top progress bar showing scan/analysis progress, queued counts and pause reasons until completion, then disappear.

**Acceptance Scenarios**:

1. **Given** a folder scan is active, **Then** the top bar shows the folder/stage, scan percentage when known or an indeterminate bar on SAF, and queued folder count.
2. **Given** local tracks are pending or analyzing, **Then** the bar shows analyzed/total count, percentage and queued count.
3. **Given** analysis is paused because of playback or battery policy, **Then** the bar remains visible with the pause reason.
4. **Given** all scans and analyses finish, **Then** the bar hides automatically.
5. The bar is accessible (`role="progressbar"` with values, polite status text) and does not block clicks or modal dialogs.

### User Story 3 - Full Android SAF track analysis without copying files (Priority: P1)

On Android, SAF documents are analyzed in the background through their content-resolver descriptor, using the same streaming decoder/models/waveform pipeline as path-based local files. Analysis results and waveforms are stored only in the app database/app data; music files are never copied or modified.

**Independent Test**: Add an Android `Music` folder on internal storage and SD card; tracks transition `pending -> analyzing -> done` (not all `failed`), show BPM/key/style data, and provide waveform data during playback. Playback remains responsive and analysis respects existing pause rules.

**Acceptance Scenarios**:

1. **Given** a SAF folder is scanned, **Then** its audio tracks are enqueued for analysis in `pending` state rather than immediately marked `failed`.
2. **Given** a SAF track is claimed by the analysis worker, **Then** Rust reopens the document descriptor into a seekable reader and runs the same Opus/Symphonia decode, DSP, model and waveform pipeline as local path tracks.
3. **Given** an existing library from the previous version contains SAF tracks `failed` with the legacy "not available for SAF folders yet" error, **Then** they are automatically reset to `pending` and requeued (one-time healing; genuinely corrupt tracks remain failed with their error).
4. **Given** SAF permission is revoked mid-scan or mid-analysis, **Then** the folder/track is marked unavailable, analysis stops cleanly, an actionable warning is emitted, and re-picking the folder resumes work.
5. **Given** a SAF track has a stored analysis waveform, **When** it is played, **Then** the waveform is served from storage instead of forcing "Waveform analysis is not available for SAF folders yet".
6. **Given** manual reanalysis/rescan is requested for a SAF folder/track, **Then** the track is re-enqueued and processed via the same reader pipeline.

### User Story 4 - Settings cleanup (Priority: P2)

The Host identity settings card no longer displays the non-editable "Host badge label / Host / Fixed label for Master, guests and TV" block; only the Master display name and preview remain.

**Independent Test**: Open Settings → Host identity and verify the label info block is gone while the preview still shows the fixed Host badge.

**Acceptance Scenarios**:

1. The Host display name field takes full width; the preview and Save button remain.
2. The `Host` badge remains fixed everywhere; backend/wire behavior is unchanged.
3. Unused label i18n keys are removed.

## Requirements

- **FR-001**: Folder picker/manual add/rescan commands return promptly after enqueue; only the native picker interaction awaits the user. Scanning and metadata probing run on a low-priority background worker.
- **FR-002**: A single serialized scan queue processes desktop and SAF scan/rescan requests FIFO, deduplicates the same folder, supports cancellation on remove, updates `scan_progress`, and emits throttled collection snapshots. Crash recovery/checkpoint behavior is preserved.
- **FR-003**: On successful selection the folder dialog closes immediately; users can reopen it and add more folders while scans/analyses run. Per-folder status shows queued/scanning progress and analysis counts.
- **FR-004**: Global `CollectionActivityBar` appears directly below the persistent header on every tab when scan or analysis work is active/queued; handles scanning, analyzing, paused and indeterminate states; accessible and non-blocking. Remove the duplicate inline Sounds progress panel.
- **FR-005**: `party-analysis` exposes a reader-backed analysis source with reopenable seekable readers and extension/byte-size hints, reusing the exact existing decode/DSP/model/ReccoBeats/waveform pipeline. Existing path API behavior stays unchanged.
- **FR-006**: Android SAF analysis uses the existing `SafPlugin` document descriptor bridge (no file copy); `CollectionJob` supports tree sources; `add_tree_folder`, `reanalyze` and `claim_next_job` enqueue/process SAF tracks instead of forcing failure; analysis results/waveforms are stored in app DB/app data only.
- **FR-007**: Legacy SAF `failed` tracks with the old unsupported-analysis error are healed to pending/requeued at startup or rescan; genuinely changed/corrupt/failed tracks keep clear errors.
- **FR-008**: SAF waveform playback uses stored waveform data; no forced unavailable message when analysis data exists. Permission revocation mid-analysis is handled gracefully.
- **FR-009**: Host identity settings card removes the fixed-badge label block and unused i18n keys; preview, display name editing, fixed Host badge and backend remain unchanged.
- **FR-010**: New UI strings are i18n-ready; docs (`docs/users/host-guide.md`, `docs/users/faq.md`, `docs/developer/architecture.md`) and Spec Kit artifacts are updated. Local validation covers Rust/JS tests, web build, docs/scripts/workflows and Android compilation/APK as available.

## Decisions and Assumptions

- Use one background scan worker plus the existing analysis worker (already low priority/pausable), serialized and decoupled so adding folder B never waits for analysis A.
- No user music files are copied; SAF reader reopening relies on the existing `/proc/self/fd` descriptor bridge and reports revocation/missing errors cleanly.
- Existing analysis priority/pause/battery and foreground/background cooldown policies remain authoritative.
- Legacy SAF failures from the previous release are healed automatically; existing local-path failure behavior is unchanged.
