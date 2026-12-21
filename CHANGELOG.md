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
- **deps:** Bump actions/setup-node (84e3e57)

### Fixed

- Fixed stalls during playback and problems converting imported clips.
- Backtrack now quits cleanly when Windows closes its tray window.
