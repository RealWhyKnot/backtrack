# Changelog

## Unreleased

### Added
- Press `Alt+F10` to save the last few minutes of play as an MP4.
- Import clips from other recorders and convert them to MP4 with ffmpeg.
- Trim clips, crop the frame and adjust game, app and microphone audio separately.
- Play video on the GPU in the editor.

### Changed
- The library loads clips faster.
- The performance page puts recording stats in one view.
- **deps-dev:** Bump prettier from 3.10.2 to 3.10.3 in the lint group (f436c6f)

### Fixed
- Fixed stalls during playback and problems converting imported clips.
- Backtrack now quits cleanly when Windows closes its tray window.
