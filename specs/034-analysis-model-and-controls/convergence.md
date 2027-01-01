# Convergence: Analysis Model, Terminology and Activity Controls

**Date**: 2026-12-31
**Device**: Fossibot F102, signed arm64 APK `0.2.2` build `g0fd4ba2` (code commit
`0fd4ba2`)

## Validation performed

- Installed the signed arm64 release APK (`a755d023…637b0781`, certificate
  `f6c15917…7478b`) and started Party Player with the existing 12 158 local tracks
  (10 908 SD-card + 1 250 internal).
- Folder rescans: SD-card rescan (10 908 files) and internal folder rescan ran without
  ANR, crash, `Input dispatching timed out` or `Skipped … frames` in logcat; app memory
  stayed around 409 MB PSS. Activity bar stayed interactive and its click opened Music
  folders during scanning.
- No Reanalyze controls were present in Music folders or collection actions; only the
  bounded on-demand DJ window (`Analyzing current track…`) ran for a queued track.
- Tag reading controls: temporarily added 5 000 tiny 0.1 s silent WAV files under
  `/sdcard/Music/_pp_validation_tmp` to create pending metadata (4 968 tags pending).
  - Pause froze progress at 12 446 / 17 158; metadata worker CPU dropped to 0 % and the
    bar showed `Tag reading paused`.
  - Resume advanced progress again (12 462).
  - Stop froze progress at 12 606 / 17 158, showed `Tag reading stopped`, left only the
    Resume action and kept worker CPU at 0 %.
  - Resume after Stop advanced progress again (12 622).
  - The temporary files were deleted and the internal folder rescanned back to 1 250
    tracks / 1 250 tags read; the library returned to 12 158 tags read with no pending
    metadata and no activity bar.
- Playback / xrun: played a local 4:16 track end-to-end (system media volume set to 0
  during the test, restored afterwards). AAudio opened and started normally, logcat had
  no xrun/underrun/error entries, and Settings → Audio diagnostics reported state `Idle`,
  duration `4:16`, `XRUNs 0`.
- Support page shows the GitHub Sponsors channel (`oopen`) with its external-link
  action.

## Notes

- Playback diagnostics display app output volume rather than the system media stream
  index; the notification/audio path was verified via `XRUNs 0` and AAudio logcat.
- The Pause/Resume/Stop tag-reading tests used temporary files; no user audio or
  library metadata was altered after cleanup.
