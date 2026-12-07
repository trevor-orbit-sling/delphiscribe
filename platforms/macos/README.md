# DelphiScribe for macOS

DelphiScribe is a menu bar app for macOS 13 or later. It runs an English transcription model on your Mac. Hold **F8** to dictate into the focused editor, release to finish, or press **Escape** to cancel. On keyboards configured for media keys, use **Fn+F8** or enable standard function keys in System Settings.

## Set up

1. Open the app and click the DelphiScribe delta in the menu bar.
2. Choose **Set Up Permissions**. In System Settings, allow DelphiScribe in **Accessibility**, **Input Monitoring**, and **Microphone**. Reopen the app if macOS asks you to.
3. Download the [Parakeet Unified English GGUF model](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf). Select its `parakeet-unified-en-0.6b-Q4_K_M.gguf` file with **Choose Local Model**, or place that filename in `~/Library/Application Support/DelphiScribe/models/` and choose **Reload Engine**. The [NVIDIA Open Model License](https://www.nvidia.com/en-us/agreements/enterprise-software/nvidia-open-model-license/) applies to the model.

The menu shows when the local model is ready. Choose a **Recording Color** and turn **Particles** or **Cabin Call Chimes** on or off from the same menu. The outline tracks the window as it moves. Reduce Motion leaves a steady outline.

Text inserts into the original focused field. If you move to another window or an editor refuses input, select **Copy Last Dictation** in the menu. The latest text stays in memory until you quit or replace it with a new dictation. Automatic insertion uses direct text events or the focused field’s accessibility interface. Terminal insertion accepts printable text and leaves the command waiting for manual submission.

## Verbose diagnostics

Turn on **Verbose Diagnostics** in the menu bar, then run this in Terminal before reproducing the issue.

```sh
log stream --style compact --predicate 'subsystem == "io.delphiscribe.desktop" AND category == "dictation"'
```

Compare a dictation in TextEdit with one in the affected editor. The log shows the target app and accessibility roles, focus checks, accessibility write results, and whether DelphiScribe dispatched Unicode events or made the transcript available for recovery. A Unicode dispatch records that DelphiScribe posted the events. The editor may still refuse them.

For decoder startup problems, choose **Reload Engine** after enabling diagnostics. DelphiScribe reports whether the decoder wrote to stderr and the amount it read, up to 64 KiB. The log excludes raw stderr, dictated text, editor contents, clipboard contents, and file paths. The toggle is off by default and remembers your choice. Turn it off when you finish testing.

## Package locally

Build or obtain the matching `delphiscribe-engine` companion and extract the pinned Darwin `transcribe.cpp` runtime. On a Mac with the Xcode command-line tools:

```sh
platforms/macos/package.sh path/to/delphiscribe-engine path/to/runtime path/to/output
```

The directory receives the app, a zip archive and its SHA-256 checksum. The app has an ad-hoc signature for testing. For external distribution, sign and notarize the app with a release owner's Apple Developer credentials. The archive bundles the native inference libraries and chimes. Set up separate local model weights after installation.

For development, `DELPHISCRIBE_ENGINE`, `DELPHISCRIBE_RUNTIME`, and `DELPHISCRIBE_LIVE_MODEL` override the helper, local runtime and model paths when launching the app executable from a shell.
