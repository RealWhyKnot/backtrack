# Contributing to Backtrack

I maintain Backtrack by myself. If you're planning on sending me a pull request, would you mind [opening an issue](https://github.com/RealWhyKnot/backtrack/issues/new) first? I'd much rather talk it over with you before you put a lot of work into it.

## Bugs

What version are you using and how do I reproduce it? If you can't hear your mic in the exported MP4, for example, can you hear it when you play the same clip in the editor?

If you know roughly when it happened, open `backtrack.log` and copy that part into the issue. It's in `%LOCALAPPDATA%\Backtrack` (or in the `data` folder next to `backtrack.exe` if you're using the portable version). Please take out any personal information first.

[Report security problems privately](.github/SECURITY.md).

## Building Backtrack

You will need 64-bit Windows, Git, rustup, the C++ tools for Visual Studio and Node.js 22.18 or higher. I keep `Pageframe` and `backtrack` in the same directory because Cargo looks for `../Pageframe/crates/pageframe`.

```powershell
git clone https://github.com/RealWhyKnot/backtrack.git
git clone https://github.com/RealWhyKnot/Pageframe.git
cd backtrack
npm ci
cargo build --release --locked
```

When you first build it, rustup will install the version of Rust specified in `rust-toolchain.toml`. You can then run `target\release\backtrack.exe` to try it out.

If you want the installer and portable zip, install NSIS 3 and run `./scripts/release.ps1 -Version 2026.12.3.0-dev` using PowerShell 7.6 or later.

## Pull requests

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
npx --no-install tsc --noEmit
```

Please link the issue and tell me how you checked the change. If it's a change to the recorder, I'd like to know which game, GPU and encoder you used.

Put unrelated cleanups in a separate PR. Something like `fix: keep the selected audio track` is fine for the commit message. Don't put a build number on it.
