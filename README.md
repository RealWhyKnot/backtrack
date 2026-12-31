<p align="center">
  <img src=".github/assets/banner.png" alt="Backtrack" width="100%">
</p>

<p align="center">
  <a href="https://github.com/RealWhyKnot/backtrack/releases"><img src=".github/assets/download.svg" alt="Download"></a>
  <a href="CHANGELOG.md"><img src=".github/assets/changelog.svg" alt="Changelog"></a>
  <a href="https://github.com/RealWhyKnot/backtrack/issues/new"><img src=".github/assets/issues.svg" alt="Issues"></a>
</p>

<p align="center">
  <a href="https://github.com/RealWhyKnot/Pageframe">Pageframe</a> ·
  <a href="LICENSE">License</a> ·
  <a href=".github/SECURITY.md">Security</a>
</p>

Backtrack is a background game clipper and editor for 64-bit Windows 10 and 11. It keeps a rolling replay buffer while you play, and pressing `Alt+F10` saves the last few minutes as an MP4 sorted by game.

Video encodes on your GPU through Windows Media Foundation, with CPU fallback if needed. The library and editor open in a separate [Pageframe](https://github.com/RealWhyKnot/Pageframe) window that exits when you close it, leaving only the recorder running in your tray.

## Install

Download `Backtrack-Setup-<version>.exe` from [Releases](https://github.com/RealWhyKnot/backtrack/releases) and run it. It installs for your Windows account with no admin prompt, adds a Start menu shortcut, and can launch at sign-in.

For a portable copy, unzip `Backtrack-<version>-portable.zip` anywhere and run `backtrack.exe`. Settings, `library.db`, and disk buffers stay in a `data` folder next to it.

Only one copy runs per Windows sign-in, and uninstalling from Windows Settings keeps your clips.

## Shortcuts

| Shortcut  | Action                    |
| --------- | ------------------------- |
| `Alt+F10` | Save a clip               |
| `Alt+F9`  | Pause or resume recording |
| `Alt+F11` | Open the library          |

You can also turn on Xbox controller saving (`Back` + `Start`, or `View` + `Menu`) or offline voice commands ("Backtrack, clip that") in Settings.

## Editing audio

To mute your mic and keep the game audio, open **Audio**, choose **Separate**, and drag across the microphone waveform. You can add up to 500 ranges per clip. If the recording only has a mixed track, changes affect everything on it.

![A muted stretch of the microphone track and a dip to 25% on the game track](.github/assets/audio-tracks.png)

| To                    | On the waveform                                               |
| --------------------- | ------------------------------------------------------------- |
| Adjust the volume     | Drag a range up or down                                       |
| Move it               | Drag left or right                                            |
| Fade out              | Hold `Shift` and drag to the right                            |
| Fade in               | Hold `Shift` and drag to the left                             |
| Fade down and back up | Select a range, choose **Dip**, then drag the two top handles |

**Preview range** plays a second on either side so you can hear how the edit sounds.

## What it does

- Detects games automatically, with desktop capture and Always/Never record lists.
- Encodes H.264, HEVC, or AV1 and holds up to 30 minutes of replay in memory or on disk.
- Splits game audio, extra apps like Discord, and your mic onto separate tracks next to a normal mixed track.
- Runs offline voice commands through [Vosk](https://alphacephei.com/vosk/) (~56 MB download), including lengths like "Backtrack, clip the last thirty seconds".
- Edits any clip or video: trim, cut, crop, animated zoom and text, track mixing, and local subtitles via [whisper.cpp](https://github.com/ggml-org/whisper.cpp).
- Exports MP4, WebM, GIF, MP3, or WAV with presets (Vertical 9:16, Discord 10 MB), fast trim without re-encoding, or custom size and quality using `ffmpeg` (downloadable in Settings).
- Saves clips to `Videos\Backtrack` by game, imports clips from other recorders, and supports extra library folders or `backtrack.exe --import`.

<details>
<summary>Supported clip importers and file locations</summary>

Quick import finds clips from Medal, NVIDIA ShadowPlay, Steam Game Recording, Outplayed, SteelSeries Moments, OBS Studio, AMD ReLive, and Xbox Game Bar. When `ffmpeg` is installed, it also converts non-MP4 and Steam clips to MP4.

Settings, `library.db`, `backtrack.log`, and downloaded tools are stored in `%LOCALAPPDATA%\Backtrack` (or `data\` in portable mode). If GPU rendering fails, the UI falls back to the Microsoft Edge WebView2 Runtime.

</details>

## Updates

Backtrack checks GitHub Releases in the background when you aren't recording and prompts to restart when a new version is ready. You can switch between stable and beta channels or turn checks off in Settings.

## Build from source

On 64-bit Windows, install these tools.

- Git and Visual Studio C++ build tools
- Rust (`rust-toolchain.toml` pins `1.99.1`)
- Node.js 22.18 or newer
- [Pageframe](https://github.com/RealWhyKnot/Pageframe) cloned beside this repo at `..\Pageframe`

```powershell
git clone https://github.com/RealWhyKnot/backtrack.git
git clone https://github.com/RealWhyKnot/Pageframe.git
cd backtrack
npm ci
cargo build --release --locked
```

Output goes to `target\release\backtrack.exe`. Building the installer and portable zip also needs [NSIS 3](https://nsis.sourceforge.io) and PowerShell 7.6+ (`pwsh scripts/release.ps1 -Version 2026.12.21.0`).

Open an [issue](https://github.com/RealWhyKnot/backtrack/issues/new) before sending a pull request. See [CONTRIBUTING.md](CONTRIBUTING.md) for lint and build checks.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
