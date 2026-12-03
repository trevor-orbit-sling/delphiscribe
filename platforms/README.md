# Native desktop packages

The macOS and Windows apps use a local Parakeet Unified English model. They share
the Linux app’s whole-word streaming and vocabulary code through
`delphiscribe-engine`. The macOS app uses AppKit and AVAudioEngine. The Windows
app uses WinForms and WinMM.

The model is a separate download. Select the local
[Parakeet Unified English Q4 GGUF](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/843b1b1/parakeet-unified-en-0.6b-Q4_K_M.gguf)
when prompted. The software sends microphone audio to the local companion
through its standard input. The package includes the pinned
[transcribe.cpp native runtime](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.5.2)
and its notices.

## Build on the target system

The [Desktop package candidates workflow](../.github/workflows/desktop-packages.yml)
builds macOS Apple silicon, Windows x64, Linux Debian, RPM and
AppImage packages, and a source archive. It has a manual trigger and stores build
artifacts. Each job verifies the engine after moving it
into the package, including a streaming run on a pinned public speech sample.

### Linux and source

See the [Linux package guide](linux/README.md) for first run and the stages shared
by Debian, RPM and AppImage. The workflow runs packaging and extraction checks on
Ubuntu 24.04. The source job archives the same Git commit and verifies its file
list against the tracked tree.

### macOS

Use Python 3.12+, Rust, and the Xcode command-line tools. Intel Macs can build
from source using the `macos-x64` runtime. The commands below use the Apple
silicon runtime. Run them from the repository root on the matching Mac.

```sh
python3 platforms/fetch-runtime.py macos-arm64 target/native-runtime
TRANSCRIBE_DIR="$PWD/target/native-runtime" MACOSX_DEPLOYMENT_TARGET=13.0 \
  cargo build --locked --release --manifest-path platforms/engine/Cargo.toml \
    --target-dir target/native-engine
bash platforms/macos/package.sh target/native-engine/release/delphiscribe-engine \
  target/native-runtime target/packages
```

The candidate uses an ad hoc signature. A distributed build needs Developer ID
signing and notarization. Grant Microphone, Accessibility, and Input Monitoring
in macOS Settings when prompted for native testing.

### Windows

Use Python 3.12+, Rust MSVC, Visual Studio C++ build tools, and .NET 8 SDK. In
PowerShell from the repository root, run the following.

```powershell
python platforms/fetch-runtime.py windows-x64 target/native-runtime
$env:TRANSCRIBE_DIR = (Resolve-Path target/native-runtime).Path
cargo build --locked --release --target x86_64-pc-windows-msvc `
  --manifest-path platforms/engine/Cargo.toml --target-dir target/native-engine
& platforms/windows/package.ps1 `
  -Engine target/native-engine/x86_64-pc-windows-msvc/release/delphiscribe-engine.exe `
  -Runtime target/native-runtime -Destination target/packages
```

Run the candidate on Windows 10 or 11 x64 with the
[Microsoft Visual C++ v14 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist).
An elevated window may reject input from a regular process. In that case,
recover the latest transcript from the tray menu.

## Verify

After building a candidate, test it on a native desktop.

1. Focus an editor and hold F8 while reading continuously. Confirm words start
   appearing during the hold and the final words arrive on release.
2. Move and resize the window while recording. Verify that the rim follows
   the target, remains click-through, and clears when capture ends.
3. Select Rainbow with particles and try the system reduced-motion setting.
4. Switch to another app during recording. Check that new text stays out of
   both editors and that the complete transcript remains available in the app.
5. Test regular text, Unicode, clipboard preservation, and terminal input.
6. Deny microphone or input permission, then grant it and retry.

Native hotkey, microphone permissions, drawing, and text insertion require
this desktop pass even when a headless package workflow passes.

## Engine protocol

The native apps start the engine with `--model PATH --runtime DIRECTORY`. It
reads one UTF-8 JSON object per line and emits one JSON event per line. A
recording has a positive 32-bit ID. PCM packets contain at most one second of
Base64-encoded 16 kHz mono signed 16-bit little-endian audio.

| Request | Response |
| --- | --- |
| Spawn engine | `ready` after model warm-up |
| `start` with `id` | `started` for the same ID |
| `audio` with `id` and `pcm` | Zero or more `text` events with `delta` and `full` |
| `finish` with `id` | Remaining `text`, then `finished` with recoverable `text` |
| `cancel` with `id` | `cancelled` without another insertion |

A desktop verifies its target again before delivering each `delta`.
`finished.text` is the full recovery copy. A final correction that disagrees
with delivered text sets `finished.needs_recovery` and keeps the editor content
as written. An `error` event has a `message` and the recording ID where applicable.
