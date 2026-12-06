<p align="center"><img src="docs/banner.webp" alt="grabwire: snag any text. no cloud." width="100%"></p>

# grabwire
<p align="center"><img src="docs/demo.gif" alt="grabwire demo: hotkey, drag a box, text copied" width="100%"></p>

**Press a hotkey, drag a box around any text on your screen, and it's on your clipboard.** Works on text you normally can't select: screenshots, videos, images, error popups, locked PDFs, app windows. Everything runs on your own computer. Nothing is uploaded, and there's no account or internet connection needed.

## How it works

1. Press **Ctrl + Shift + X**.
2. Your screen freezes and dims.
3. Drag a box around the words you want.
4. A small "Copied" popup appears. Paste anywhere with **Ctrl + V**.

Press **Esc** or right-click to cancel.

## Install (Windows)

Download `grabwire_x.y.z_x64-setup.exe` from the [Releases](../../releases) page and run it. grabwire lives in your system tray, near the clock.

Since the installer isn't code-signed yet, Windows SmartScreen may warn you. Click **More info → Run anyway**.

## Measured on a normal laptop

These numbers come from testing the installed app on an 8 GB Windows 11 laptop:

| | |
|---|---|
| Installer size | 14 MB |
| Memory while running | about 54 MB |
| Time to read a one-line grab | about 0.6 seconds |

## Honest limits

- **Windows only for now.** Mac and Linux support is planned but not tested.
- **English and Latin letters only.** The OCR engine doesn't read other alphabets yet.
- **Near-perfect, not perfect.** Screen text is small, and the OCR can still slip a letter now and then (in testing, "jumps" once came out as "umps"). Draw a tight box around just the words for the best results.
- **Emoji and icons** aren't read as text.
- **Main monitor only** for now.
- If another app already uses Ctrl + Shift + X, grabwire tells you in the tray tooltip, and you can still grab from the tray menu.

## Build it yourself

You need [Rust](https://rustup.rs), the Microsoft C++ Build Tools with the Windows 11 SDK, and Node.js.

```sh
cd src-tauri
npx @tauri-apps/cli@2 build
```

The installer lands in `src-tauri/target/release/bundle/nsis/`. On an 8 GB machine, add `CARGO_BUILD_JOBS=1` if the build runs out of memory.

## Built with

- [Tauri](https://tauri.app) for the app shell, tray and hotkey
- [xcap](https://github.com/nashaofu/xcap) for screen capture
- [ocrs](https://github.com/robertknight/ocrs) for the pure-Rust OCR engine and its models
- [arboard](https://github.com/1Password/arboard) for the clipboard

## License

MIT. See [LICENSE](LICENSE).
