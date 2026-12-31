# Changelog

## Unreleased

### Added

- Add hdr capture path to bt-video (a5af0b7)
- Add support link in updates settings (926659e)
- Add framing and title tools (a93d607)
- Edit ranges on the timeline (b298c92)
- Edit and preview track volume (4a752e9)
- Render per-track volume curves (703324b)

### Fixed

- Fit ultrawide workspaces (32433d3)
- Handle touch and absolute clicks (0588afd)

---

## [v2026.12.25.0](https://github.com/RealWhyKnot/backtrack/releases/tag/v2026.12.25.0) - 2026-12-25

### Changed

- Prewarm gpu, cache clip paths and batch ui (2004eba)
- Gate voice silence and speed up resampler (c465914)
- Decode peaks and thumbnails in-process (3fbd3af)
- Probe mp4 metadata natively (37fd036)

---

## [v2026.12.22.0](https://github.com/RealWhyKnot/backtrack/releases/tag/v2026.12.22.0) - 2026-12-22

### Added

- Press `Alt+F10` to save the last few minutes of play as an MP4.
- Import clips from other recorders and convert them to MP4 with ffmpeg.
- Trim clips, crop the frame and adjust game, app and microphone audio separately.
- Play video on the GPU in the editor.

### Changed

- The library loads clips faster.
- The performance page puts recording stats in one view.
- **deps:** Bump actions/setup-node (84e3e57)
- Coalesce cursor move redraws (5d9f6a7)
- Avoid full repaints during edits (f22c2b1)
- Keep direct video in all modes (bf95c1b)

### Fixed

- Fixed stalls during playback and problems converting imported clips.
- Backtrack now quits cleanly when Windows closes its tray window.
- Keep single-tag log range as array (be530d4)
- Stop idle hover redraws in the editor (d4c3342)
