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

Backtrack is a replay recorder for 64-bit Windows 10 and 11. It keeps a rolling buffer while you play; press `Alt+F10` to save the last few minutes as an MP4 sorted by game, or turn on Xbox controller and voice saving in Settings.

Video encodes on your GPU through Windows Media Foundation, with CPU encoding as a fallback. The library and editor open in a separate [Pageframe](https://github.com/RealWhyKnot/Pageframe) window. Closing it exits that process and keeps only the recorder running in your tray.

## Install

Download `Backtrack-Setup-<version>.exe` from [Releases](https://github.com/RealWhyKnot/backtrack/releases) and run it. It installs for your user account without admin rights, adds a Start menu shortcut, and can start when you sign in. For a portable copy, unzip `Backtrack-<version>-portable.zip` anywhere and run `backtrack.exe`; settings, the library database, and disk buffers stay in a `data` folder next to it.

Only one copy runs per Windows sign-in. If GPU rendering fails, the window falls back to the Microsoft Edge WebView2 Runtime. Uninstalling from Windows Settings leaves your clips untouched.

## Recording and clips

| Shortcut  | Action                    |
| --------- | ------------------------- |
| `Alt+F10` | Save a clip               |
| `Alt+F9`  | Pause or resume recording |
| `Alt+F11` | Open the library          |

Backtrack detects games automatically, or you can capture the desktop and set Always record and Never record rules. It encodes H.264, HEVC, or AV1 and holds up to 30 minutes of replay in memory or on disk. Xbox controller saving (`Back` + `Start`, or `View` + `Menu`) can be turned on in Settings.

Game or desktop audio, extra apps like Discord, and your mic are recorded onto separate tracks next to a mixed track, so you can mute or adjust each one later in the editor.

Offline voice commands use [Vosk](https://alphacephei.com/vosk/) after a one-time ~56 MB download. Say "Backtrack, clip that" or ask for a length like "Backtrack, clip the last thirty seconds".

Clips go into `Videos\Backtrack` in folders by game. Quick import finds existing clips from Medal, NVIDIA ShadowPlay, Steam Game Recording, Outplayed, SteelSeries Moments, OBS Studio, AMD ReLive, and Xbox Game Bar, and uses `ffmpeg` (when installed) to convert non-MP4 and Steam clips to MP4. You can also add extra folders in Settings or import from the command line with `backtrack.exe --import`.

## Editor

Open any clip or video in the built-in editor to trim, cut, crop, add animated zoom and text, mix audio tracks, and generate local subtitles with [whisper.cpp](https://github.com/ggml-org/whisper.cpp).

You can export to MP4, WebM, GIF, MP3, or WAV, with presets like Vertical 9:16 and Discord 10 MB, a fast trim without re-encoding, or custom quality and target size. Exporting needs `ffmpeg`, which Settings can download for you.

## Updates and files

Backtrack checks GitHub Releases in the background (skipping checks while recording a game) and asks to restart when an update is ready. You can switch between stable and beta channels or disable checks in Settings.

Settings, `library.db`, `backtrack.log`, and optional downloads are kept in `%LOCALAPPDATA%\Backtrack` (or `data\` in portable mode).

## Build from source

You need 64-bit Windows, Git, Visual Studio C++ build tools, Rust (`rust-toolchain.toml` pins `1.99.1`), Node.js 22.18 or newer, and [Pageframe](https://github.com/RealWhyKnot/Pageframe) checked out next to this repo as `..\Pageframe`.

```powershell
git clone https://github.com/RealWhyKnot/backtrack.git
git clone https://github.com/RealWhyKnot/Pageframe.git
cd backtrack
npm ci
cargo build --release --locked
```

That writes `target\release\backtrack.exe`. Building the installer and portable zip also needs [NSIS 3](https://nsis.sourceforge.io) and PowerShell 7.6 or later (`pwsh scripts/release.ps1 -Version 2026.12.21.0`). Open an [issue](https://github.com/RealWhyKnot/backtrack/issues/new) before sending a pull request; [CONTRIBUTING.md](CONTRIBUTING.md) has the build and lint checks.

## License

GNU General Public License v3.0 or later. See [LICENSE](LICENSE).
