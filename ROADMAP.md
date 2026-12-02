# DelphiScribe MVP

## Purpose

Dictate into the app you’re already using on Fedora GNOME, with local models and feedback that identifies the target window.

## Current state

The two-model pipeline runs locally. The GNOME shell extension provides the shortcut, waveform and insertion into the original window.

## Target state

A standalone Rust daemon and GNOME Shell extension support hold-to-talk, release-to-paste, and local Clean, Email, or Literal output. An optional Chrome companion supplies the destination category. F8 is the default shortcut.

## Principles

- Keep audio, transcripts, and inference local.
- Start feedback immediately and keep models warm across requests.
- Require the original window before inserting text.
- Preserve the raw transcript of the last completed dictation in memory.
- Derive browser context from the site on an allowlist.

## Implementation plan

### Local model pipeline

**Goal.** Transcribe with Cohere and optionally normalize with S1-mini.

**User story.** As a frequent dictator, I want short clips processed quickly and a literal fallback for exact wording.

**Behavior.** The daemon keeps inference sessions warm, applies a deterministic style, and returns the raw transcript on a cleanup error.

```text
PCM → resident transcription session → raw text
if profile allows cleanup: raw text → resident local normalizer → result
```

**Done condition.** The release binary processes a supplied WAV in all three profiles with external networking unavailable.

**Proof method.** Run a synthetic fixture in an isolated network namespace and record model and decode timings.

### GNOME interaction and browser context

**Goal.** Hold a shortcut, see and hear the app respond, release to insert in the original window.

**User story.** As a GNOME user, I want Chrome Gmail to get email formatting and terminals to keep dictated syntax.

**Behavior.** Capture the target window and profile once at activation. Stream mic levels to the overlay. Retain text for recovery if the destination changes before insertion.

```text
capture window and category → record → render mic levels
release → process → compare refocused window and known browser context → paste or keep for recovery
```

**Design guidance.** An ice-blue rim follows the recording window. A compact aqua wave rises from its lower edge with speech. Processing leaves a quieter rim. Reduced motion uses a steady rim, and the overlay passes through clicks and keyboard input.

**Done condition.** The extension registers press/release, displays recording and processing states, handles Escape, and verifies a safe destination before pasting. The browser companion reports categories over native messaging.

**Proof method.** Use an isolated GNOME session with synthetic audio and an editor. Exercise context classification, focus loss, and category-only payloads independently.

## Continuous insertion and settings

**User story.** Keep speaking while earlier phrases appear. Pick where cleanup gets its context, and add a name or preferred spelling without leaving the dictation workflow for long.

```text
start capture and play first chime
on a natural pause → enqueue audio → process in order → recheck destination → insert phrase
on release → close capture and play second chime → process any remaining phrase
```

The native settings window exposes General, Appearance, and Learned words. Text context is opt-in for cleanup, and the spacing check uses the few characters left of the cursor when the editor exposes them. The daemon keeps the latest raw and formatted dictation recoverable in memory.

**Done condition.** Settings persist, custom spellings apply to output, each chime corresponds to a capture boundary, and a later phrase can be recorded while the earlier phrase is processed and inserted.

**Proof method.** Exercise settings on an isolated GNOME desktop. Record two known clips separated by silence using a private PipeWire source. Verify the first phrase before release, the final phrase after release, and the combined transcript. Test a focus change and spacing at a populated caret.

## Test plan

Run Rust format, lint, and tests, JavaScript checks, the offline model probe, and a GNOME interaction and recording screenshot.

## Open decisions

The GNOME adapter owns shortcuts, the window indicator, destination checks and text insertion. The local speech pipeline and settings stay outside the compositor.

Future Linux adapters can probe for the compositor’s virtual keyboard and shortcut capabilities. Compositors with the Wayland virtual keyboard protocol can use it for direct input. KDE and GNOME require their own supported input paths. Windows needs an adapter for foreground-window checks, Unicode input, terminal paste behavior and microphone capture. Diagnostic output reports the detected session and backend. X11 can remain out of scope until there is a concrete need for it.

Defer selected-text commands and durable history.

## Live dictation and desktop releases

Keep the working GNOME path available as a fallback. Start with an opt-in Live English mode and prove its behavior before making a new recording mode the default. Desktop releases ship only after they can record locally, insert into a verified target, and show the same window feedback on their native system.

### Live insertion

A speaker can keep talking while stable words appear in the editor. Capture continues during decoding, release flushes the model’s tail, and recovery can return the latest transcript even when insertion was refused.

```text
microphone frames → resident streaming decoder → stable whole-word prefix
compare to last published prefix → publish only newly stable text
on release → finish capture → flush decoder → publish remaining suffix
if destination changes → suppress edits → keep transcription for recovery
```

**Done condition.** Live English is available through the regular daemon and inserts multiple updates during uninterrupted speech. It keeps vocabulary replacements intact, preserves capture through release or a microphone exit, and never backspaces or replaces editor content to revise a hypothesis. Standard dictation remains available.

**Proof method.** Replay a known continuous WAV through the real decoder, run Rust regression tests for prefix boundaries and source exit, and drive F8 with synthetic audio on isolated GNOME. Compare text before release, the final text, and the recovery command.

Apple Dictation shows feedback at the cursor as speech begins, while ChatGPT's live dictation exposes a text view that can be toggled while speaking. Wispr Flow uses release-to-insert with a recover-text path for certain failures. Cloud streaming APIs distinguish stable output from text that may still change. DelphiScribe uses that principle locally and offers a private optional text checkpoint. [Apple Dictation](https://support.apple.com/guide/mac-help/dictate-messages-and-documents-mh40584/mac) · [ChatGPT release notes](https://help.openai.com/en/articles/6825453-chatgpt-release-notes) · [Wispr Flow recovery](https://docs.wisprflow.ai/articles/6409258247-starting-your-first-dictation) · [Amazon partial results](https://docs.aws.amazon.com/transcribe/latest/dg/streaming-partial-results.html)

### Linux session capability detection

A Linux user can identify the compositor, audio backend, available microphone, and supported input and indicator paths from one diagnostic. Unsupported capabilities resolve to an explicit fallback or a supported recovery action.

```text
environment and session manager → identify session and desktop
running services and protocols → determine input, overlay and audio capabilities
report actual support → select native backend or explain recovery
```

**Done condition.** GNOME Wayland stays functional. Diagnostics distinguish the major Linux sessions and report only verified capabilities. They account for an absent PipeWire compatibility server and a microphone that has disappeared.

**Proof method.** Use fixture environments for common desktops, run the diagnostic on Fedora GNOME, and test audio service or microphone loss in an isolated session.

### Branding and settings manual

A new user can find shortcut help, live insertion, learned words, sound and appearance settings, and recovery instructions. The Greek influence comes through the mark and palette.

**Design guidance.** Use a compact navigation and reading column with clear task names, visible keyboard focus, accessible contrast, and system light and dark themes. Use a native settings preview and a responsive manual as references for the same colors.

**Done condition.** The settings app and manual use the approved visual direction and accurately describe the shipped behavior. The manual is available from Settings.

**Proof method.** Review the running native window and manual at standard and narrow widths, verify keyboard access and theme contrast, and follow the documented setup and recovery paths.

### macOS and Windows

A user can hold a native shortcut, see the focused window’s voice-reactive indicator, and deliver local dictation into that same window.

```text
native shortcut and audio capture → shared speech pipeline
native window identity and bounds → draw rim, wave and optional particles
on text → revalidate destination → native insertion or transcript recovery
```

**Design guidance.** Keep the overlay input-transparent, follow the target on move and resize, and honor reduced motion. Expose only the permission steps the platform requires.

**Done condition.** Each native release builds and packages with a matching inference runtime, handles denied permissions and focus changes, and verifies the microphone, global shortcut, insertion, and window indicator on the target operating system.

**Proof method.** Run native build and package jobs on each operating system. Exercise packaged binaries in a native desktop and inspect package contents and checksums. Signing and public publication are separate release-account operations.

### Release formats

A user can choose the package for their operating system or download the complete source. Keep all formats tied to the same source commit.

**Done condition.** A private GitHub repository contains the project and a reproducible release workflow. Build and verify macOS and Windows archives, Linux Debian and RPM packages, a Linux AppImage, and a source archive. State which builds have native desktop evidence.

**Proof method.** Verify archive checksums and contents, inspect package metadata, run each available package entry point, and check the native build jobs. Keep model files, credentials, and generated build directories out of the source archive.
