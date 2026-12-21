# Security policy

Backtrack records your screen, speakers and microphone, runs a small web server on your PC for its window, and downloads and installs its own updates. If you find a way to abuse any of that, report it privately as described below.

## Reporting

Please don't open a public issue for a security problem. Use [a private security advisory](https://github.com/RealWhyKnot/backtrack/security/advisories/new) so we can work out a fix and a disclosure date before anything is published.

I try to reply within 7 days and give a first assessment within 14. There's no bug bounty.

## In scope

- The local web server on `127.0.0.1`: anything that lets another program or a web page in your browser read clips or settings, or control Backtrack, without the session token.
- The update check and installer: anything that gets Backtrack to download or run a file that doesn't match the SHA-256 in the release's `.integrity.tsv`, or to fetch from an address it shouldn't.
- The ffmpeg, speech recognition and subtitle downloads: anything that gets a tampered file installed.
- The window: a page or file that gets the Pageframe or WebView2 view to load something outside Backtrack's own pages, or to run code it shouldn't.
- The setup and `Uninstall.exe`: writing or deleting files outside the install folder and Backtrack's own data.
- Recording or saving audio or video when Backtrack says it's paused or turned off.

## Out of scope

- Problems that need someone to already be signed in to your Windows account or have admin rights.
- Bugs in Windows, the graphics driver, ffmpeg, Vosk, whisper.cpp or the WebView2 Runtime themselves.
- Crashes, failed recordings and other bugs without a security impact. Open a normal issue for those.

## Disclosure

I'd rather fix it first and publish after. I'll agree a timeline with you, and you're credited in the advisory unless you ask not to be.
