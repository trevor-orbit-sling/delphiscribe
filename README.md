# DelphiScribe

Local push-to-talk dictation for GNOME 51 on Wayland. Hold a key and speak. Short pauses insert completed phrases, and release inserts the remainder. The focused window gets a rim and a small waveform while the microphone is active.

- **Clean** uses S1-mini for punctuation, fillers, and spoken corrections.
- **Email** uses the same local model with email layout.
- **Literal** skips cleanup and applies learned spellings to Cohere’s transcript. Terminals and common code editors choose it automatically.
- **Last** retrieves the most recent transcript from memory, including the original wording.

## Run on Fedora

Use Rust 1.88 or newer, GNOME Shell 51, PulseAudio utilities (also works with PipeWire-Pulse), curl, tar, and jq for the browser companion. The pinned runtime bundles target Linux x86_64 and support Vulkan and CPU inference.

```bash
cd ~/Development/delphiscribe
./scripts/bootstrap
./scripts/install-launcher
./scripts/pack-gnome
gnome-extensions install target/delphiscribe@delphiscribe.local.shell-extension.zip
```

GNOME loads newly installed extensions on the next sign-in. Then enable DelphiScribe and run the daemon in a terminal.

```bash
gnome-extensions enable delphiscribe@delphiscribe.local
./scripts/delphiscribe serve
```

**F8** is the default. Hold F8 to speak. DelphiScribe inserts completed phrases during pauses and flushes the remaining speech when you release the key. **Escape** cancels the remaining dictation. If the destination changes, retrieve the result with `./scripts/delphiscribe last`. Add `--raw` for the original. The daemon retains this result until the next successful dictation or exit.

Open **DelphiScribe** from the applications menu or run `./scripts/delphiscribe settings`. The settings window controls the shortcut, input, output style, pause insertion, chime volume and appearance. Under **Appearance**, choose a system, light, or dark theme and an Ice, Mint, Amber, Orchid, or Rainbow recording outline. Optional particles follow speech. Settings apply on the next dictation. Shortcut changes take effect when the daemon restarts. `--hotkey` and `--device` override saved settings. Press Ctrl+C in the daemon terminal to stop.

Open **Learned words** with **Super+Shift+D** or `./scripts/delphiscribe settings --words`. Add a preferred spelling and, optionally, a transcription it replaces. For example, `delphi scribe` can become `DelphiScribe`. Press **Ctrl+Enter** to add the word and save. Optional suggestions offer likely names and spellings from completed dictations for your review.

Cleanup can use the last word, nearby text, or up to 3,200 characters from the focused text field when the app exposes it through accessibility. It uses that context locally. A much shorter lookup provides spacing at the cursor even with cleanup context off. Password fields are excluded. Some editors do not expose the cursor or text.

## Live English

Live English keeps the microphone open while the local decoder inserts completed words from continuous speech. Release F8 to flush the end. It uses [Parakeet Unified English](https://github.com/handy-computer/transcribe.cpp/blob/v0.5.2/docs/models/parakeet-unified-en-0.6b.md), keeps learned words and uses the model’s punctuation. Standard dictation offers automatic, Clean, Email and Literal output, including the cleanup model where applicable.

```bash
./scripts/install-live-model
```

Select **Live English** in General settings and restart the daemon. From a terminal, use `delphiscribe serve --live` to opt in or `delphiscribe serve --phrase` to use Standard for that launch. Stop a daemon you already started before starting another. Run `delphiscribe doctor` to check that GNOME has loaded extension v2 or newer. If it reports an older running version, sign out and back in or run [the reload helper](scripts/reload-gnome.js) from GNOME Looking Glass.

`delphiscribe last` retrieves the latest transcript from the current dictation or the daemon’s most recent result. Add `--save-last` when starting the daemon to keep a private copy of the latest processed text across restarts. This stores only the latest raw and formatted text under `$XDG_STATE_HOME/delphiscribe` (normally `~/.local/state/delphiscribe`). `delphiscribe last --clear-saved` removes the saved checkpoint.

[Settings manual](docs/settings.html)

## Models

Put the model files in `$XDG_DATA_HOME/delphiscribe/models`, with `~/.local/share` as the standard data root. Select other files with `--asr-model` and `--cleanup-model`.

- Put [Cohere Transcribe Q4_K_M](https://huggingface.co/handy-computer/cohere-transcribe-03-2026-gguf/resolve/main/cohere-transcribe-03-2026-Q4_K_M.gguf) in the folder as `cohere-transcribe-03-2026-Q4_K_M.gguf`.
- Put an S1-mini cleanup GGUF in the folder as `s1-mini-q4_k_m.gguf`. This model covers English. Use `--no-cleanup` to run with just the transcription model.

Pass `--cpu` to force CPU inference or `--no-cleanup` to run Cohere alone. Both models stay loaded while the daemon runs. Cleanup uses a private Unix socket.

## Chrome and Chromium

Load the repo’s `chrome/` folder as an unpacked extension in `chrome://extensions`. Copy the extension ID and register the native host.

```bash
./scripts/install-browser-host EXTENSION_ID google-chrome
```

Use `chromium` as the second argument for Chromium. If the browser uses a custom user-data directory, pass that path as the third argument. Reload the browser extension after registering the host.

Gmail and Outlook select Email. ChatGPT and Claude select Literal. Other sites use Clean. The companion uses the active tab’s origin from its supported-site allowlist and sends the local daemon a category and an opaque change token.

## Diagnostics

Run `delphiscribe doctor` to check the desktop session, native desktop capabilities, daemon, audio server, and selected microphone. See the [Linux session guide](docs/linux.md) for compatibility and recovery. On PipeWire, DelphiScribe connects through the PulseAudio compatibility service. The diagnostic points to the audio services or microphone selection when the input is unavailable.

## Verify

```bash
cargo fmt --check
LD_LIBRARY_PATH="$PWD/.runtime/transcribe" cargo test --release --locked
cargo clippy --release --locked --all-targets -- -D warnings
node --test chrome/profile.test.mjs
./scripts/delphiscribe transcribe sample.wav --profile clean --json
```

The file command accepts mono 16 kHz PCM16 WAV. The desktop captures that format directly. Use a short, known clip to check local inference before enabling the extension.

## Runtime notes

The local pipeline uses [Handy’s transcription engine](https://github.com/handy-computer/transcribe.cpp) and a separate normalization model. See [Cabin Call sound credits](assets/README.md) for the recording cues.

This build targets one GNOME Wayland session. Verified editable fields can receive direct keystrokes with their clipboard untouched. Terminals prefer bracketed paste through their paste shortcut, and DelphiScribe restores plain text or a single saved MIME format such as a screenshot. If the target or clipboard prevents safe insertion, the complete dictation remains available through `last`.

## Native desktop packages

The [desktop package guide](platforms/README.md) covers the macOS and Windows apps, which have their own native window adapters and use the shared Live English engine. It includes the build commands, the package workflow, and the native desktop checks required before release.
