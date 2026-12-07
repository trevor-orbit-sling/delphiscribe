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

**Goal.** Transcribe locally and support an explicitly configured local cleanup model.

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

## Next version

**Purpose.** Help a new user get from opening DelphiScribe to their first successful dictation on Linux, macOS, or Windows.

**Current state.** Linux has a shortcut chooser and `delphiscribe doctor`. The macOS and Windows apps use F8 for hold-to-talk. macOS offers a menu action for permissions. Windows currently relies on the setup guide and errors from the recorder or insertion path.

**Target state.** Each desktop app lets users choose and test the shortcuts its backend supports. A setup screen explains what needs attention and offers the relevant system settings or a local test.

### Choose and test recording shortcuts

**User story.** As a new user, I want to choose keys that work on my keyboard and confirm the app receives them before I try dictating into another app.

**Behavior.** Display the current hold-to-talk and start/stop bindings. Let users press a new shortcut or pick a preset, then test it before saving. Preserve the previous binding if the new one cannot be registered. Keep F8 for existing installations and explain Fn/Globe on Mac keyboards that use F8 for media controls. Report a conflict when the platform confirms one. If the platform cannot identify the cause, report that no key event reached DelphiScribe during the test.

```text
open chooser → pause shortcut actions while capturing a candidate
reject duplicate or unsupported binding → show the reason
try candidate with native backend → confirm the press and, for hold-to-talk, its release
on save → persist the verified binding
on cancel or failed registration → restore the previous binding
```

**Design guidance.** Keep the two bindings and their test controls together. Show the pressed keys and test result in text. Support keyboard-only selection and Escape to cancel. Distinguish capturing a key from recording speech.

**Done condition.** A user can save each supported recording shortcut from the app, restart it, test the saved keys in a native editor, and return to the previous keys after failed registration. A test press does not start an ordinary recording or insert into another window.

**Proof method.** Use a packaged app on GNOME Wayland, macOS, and Windows. Exercise hold and release, start and stop, a duplicate binding, an OS-reserved key, Escape, and a restart. Test macOS F8 with both media-key and standard-function-key settings. Confirm Linux backends that lack a shortcut capability explain that state.

### Guide first-run permissions and dictation

**User story.** As a new user, I want DelphiScribe to show why dictation is unavailable and help me resolve the issue without hunting through system settings.

**Behavior.** Show the microphone, shortcut, and text-insertion checks separately. On macOS, guide users through Microphone, Accessibility, and Input Monitoring. On Windows, link to microphone privacy settings and explain when a higher-privilege target prevents insertion. On Linux, use the existing diagnostics to explain microphone, desktop integration, and any permission or consent required by the active backend. Provide a local microphone level test and a sample text field for confirming insertion.

```text
open setup → read platform capabilities and permission states
for each incomplete check → show the next action or the reason it is unavailable
return to app → refresh status
run mic test → show local input level
dictate into sample field → confirm insertion or offer transcript recovery
```

**Design guidance.** Make setup available from the tray or menu bar and Settings. Show each item’s status in text alongside its next action. Keep any prerequisite available from the keyboard. Ask for microphone access when the user starts the mic check.

**Done condition.** A fresh install explains the next step with permissions denied, no microphone, an unavailable shortcut, or an unsupported insertion target. After the user resolves the issue, the corresponding status refreshes and the sample dictation can complete locally.

**Proof method.** Start from a fresh user profile on a packaged app for each platform. Deny and grant access where the operating system exposes that control, unplug the microphone, and try insertion into a supported editor and an unsupported target. Capture the status and the test result for each path.

## Production readiness Kanban

The v0.1.2 preview is the shipping baseline. The next preview should make first dictation and recovery easy to test. The production build should pass those checks from a fresh install on each advertised platform.

| Shipped in v0.1.2 | In the next build | Next to build or verify | Before production |
| --- | --- | --- | --- |
| **Models on Fedora.** Download and verify Live English, Standard, and Taiwan Mandarin in Settings. | **Shortcut readback on Fedora.** Settings and `doctor` flag saved keys the daemon has not loaded. | **Native shortcut chooser.** Capture and test hold-to-talk and start/stop in macOS and Windows. Make changes recoverable when a key is unavailable. | **Fresh install and upgrade.** Exercise bundled apps on GNOME Wayland, Apple silicon, and Windows on clean profiles. Verify model downloads, upgrades, launch, and recovery. |
| **Linux packages and native preview bundles.** DEB, RPM, AppImage, Apple silicon, Windows x64, and source with checksums. Intel Mac builds from source. | **Fedora login launch and chimes.** Add an opt-in login entry and three cue sets with preview. | **Permission and model setup.** Put actionable mic, accessibility, keyboard, and missing-model states in the native apps. Add a mic meter and a sample dictation. | **Distribution.** Sign and notarize the Mac app, sign Windows, and publish a clear upgrade path with version and checksum verification. |
| **Local capture and recovery.** Live English, phrase insertion, learned words, and GNOME recording glow. | **GNOME destination recovery.** Wait for the original field after interruption. Copy the exact session from a notification when insertion fails. Show whether the last field supplied cleanup context. | **Mac insertion issue.** Run the diagnostic build in TextEdit and the Codex composer, identify the failing stage, and fix or explain it with recovery. Verify in a logged-in Mac session. | **Insertion regressions.** Cover a temporary and permanent focus change, two dictations at one caret, password fields, terminal input, image clipboard preservation, and cancellation. |
| **Transcription smoke cases.** Four languages plus order numbers and acronyms in the local eval runner. | **macOS verbose diagnostics.** The source includes the option and privacy-preserving insertion logs. The native desktop trial is pending. | **Representative audio and latency.** Record real clips with accents, noisy rooms, mixed languages, and short and long utterances. Measure time to first insertion and final flush. | **Release.** Ship documented desktop support and a known-issues list. Record native test evidence and check that exported diagnostics exclude dictated and editor content. |

**Release order.** Verify the new Fedora behavior and reproduce the Mac insertion issue first. Finish native setup and shortcut testing next. Use the clean-install, upgrade, and insertion checks as the production gate.

## Everyday dictation

**Purpose.** Make local dictation reliable enough to use for everyday writing and editing.

**Current state.** Live English inserts stable words continuously. Standard mode can apply optional cleanup. DelphiScribe can recover the latest transcript, and Gmail and Outlook already receive an email style.

**Target state.** A dictation can correct itself as the speaker changes their mind, be recovered after a failed paste, and use the same local controls for editing and personalization.

**Principles.** Keep audio and text on-device. Preserve the meaning of names, numbers, and negation. Verify the original field before replacing text. Make stored history a user choice.

### 1. Live corrections

**User story.** I can say “Meet at two, actually three” without typing the correction afterwards.

**Behavior.** The first Light cleanup pass for Live English holds each phrase until a natural pause or release. It resolves explicit corrections to a number or time at the end of the phrase and preserves the raw transcription for recovery. The existing word-by-word mode remains available. A later pass may revise a previously inserted phrase when the app can prove ownership of that exact text and caret position.

```text
capture phrase → decode locally → resolve explicit correction within phrase → apply learned words
verify original insertion target → deliver corrected phrase or leave it available for recovery
```

**Design guidance.** Put the opt-in beside Live English settings, explain when the phrase appears, and keep the keyboard controls and existing theme.

**Done condition.** A correction in an uninserted phrase is applied once. Ambiguous wording stays intact. Moving focus never causes a replacement in another field.

**Proof method.** Unit-test unambiguous and ambiguous examples and run the native daemon against an isolated keyboard and sample WAV in Live English.

### 2. Local history and quick recovery

**User story.** I can quickly copy a failed dictation and see what I said before cleanup.

**Behavior.** The top bar can copy the latest completed dictation. Optional text-only history keeps the last 30 completed dictations with raw and formatted views. Pause and cancel produce no incomplete history entries. Turning history off stops future saves. Existing saved text can be cleared explicitly.

```text
finish session → leave transcript available in memory → if opted in, atomically save raw and formatted text
open History → copy either version, or confirm clearing the saved list
```

**Design guidance.** Put History in the existing Settings navigation and the top-bar menu. Keep entries compact and keyboard-accessible. Explain empty, disabled, and unreadable history states in text.

**Done condition.** Starting from an old settings file, nothing is saved to history until enabled. A completed session is written once and both versions remain copyable after restart. Clearing removes the history independently of the latest in-memory result.

**Proof method.** Test bounded storage and clearing, drive a captured WAV through the daemon, and inspect the active history page and copy actions in an isolated GNOME session.

### 3. Voice editing of selected text

**User story.** I can select a paragraph and say “make this shorter” without losing the original.

**Behavior.** A separate shortcut captures the instruction. A verified selection supplies the text for a local rewrite. Show a preview when a replace operation cannot be verified, with Copy as the recovery path.

```text
capture target, selection, and instruction → run local rewrite → verify the same target and selection
if verified → replace selected text and make the original available for undo
otherwise → show the rewrite for copying
```

**Design guidance.** Identify editing separately from recording. Keep the preview and undo accessible by keyboard, and explain when the editor cannot supply a selection.

**Done condition.** The shortcut rewrites a supported selection without touching a changed selection or another window. Copy and undo work in the supported flow.

**Proof method.** Drive the command with a local model, cancel it, exercise a changed selection, and verify insertion and recovery in the native editor.

**Status (December 7, 2026, branch `voice-editing`).** Built for GNOME. Every key now starts and stops on a tap (under 300 ms) or records while held. The old start/stop key becomes the edit key when no edit key is saved. Fresh installs detect keys the keyboard has and GNOME does not use. The edit key rewrites the selection, or the last dictation when the field still ends with exactly that text at the caret. The service checks the same window, field and text before and after selecting, and the preview offers Copy when it cannot. Unit tests cover these rules, the prompt and reply checks, and the key gestures. `evals/README.md` records rewrite outputs and timings. The live GNOME checks are still to do.

### 4. Personal styles, snippets, and corrections

**User story.** I can use the right style in each app, remember common phrases, and fix a spelling for future dictation.

**Behavior.** Let users override the destination’s default style. Enable explicit spoken snippet cues with exact stored expansions. Offer a shortcut from a correction or selected word to Learned words.

```text
resolve destination policy → choose cleanup style
recognize an enabled snippet cue → insert the saved expansion exactly
review a corrected spelling → save it to the local dictionary
```

**Design guidance.** Group styles by destination and keep the effective style visible. Use readable cue and expansion fields with keyboard save and delete. Keep the existing Learned words list for spelling changes.

**Done condition.** A user can keep a terminal literal, use an email style in Gmail, expand an exact saved snippet, and apply a corrected spelling on subsequent local dictations.

**Proof method.** Exercise destination overrides and snippet boundaries in Gmail, Slack, and a terminal, and verify the chosen spelling on a subsequent recording.

**Release checks.** Compare real clips for time to first insertion, release-to-final-insertion time, and preservation of names, numbers, and meaning. Verify a failed paste, focus change, a noisy room, and a long dictation.

## December 2026 round

**Order.** Insertion speed, title bar, and snippets with per-app styles run first in parallel. The built-in cleanup model runs alongside them. Voice editing, names and learning, and developer mode follow once the model lands. Each item ships on its own branch and merges into `everyday-dictation`.

### A. Insertion speed

**User story.** When I stop talking, my words appear in the window straight away.

**Behavior.** Log timestamps for key release, `Finish` returning, and text inserted in both the service and the extension. Reply to `StartWithContext` immediately and capture the focused field in the background. Reuse one accessibility bus connection. Cap the wait for a lost destination window at about 1 s, then offer the copy notice.

**Done condition.** Release-to-insertion time is logged for every dictation. The median on a short phrase is no worse than the December 1 baseline plus ASR time. A focus change still never inserts into another field.

**Proof method.** Unit tests for the capped wait and connection reuse. Journal timings from at least ten real dictations before and after.

### B. Custom title bar

**User story.** The settings window looks like a polished native app with the same branded top bar on Linux, macOS, and Windows.

**Behavior.** Draw the title bar in the settings window: logo, name, and current page title, plus window buttons where each system expects them (left on macOS, right on Windows and Linux). Support dragging, double-click to maximize, edge resizing, and keyboard access. Keep the side rail for navigation.

**Done condition.** On GNOME Wayland the window has no system decorations, can be moved, resized, minimized, maximized, and closed, and passes light and dark screenshots. macOS and Windows code paths compile behind `cfg`.

**Proof method.** Screenshots of the running window in light and dark, at wide and compact widths. `cargo check` for each target that can be built here, and a written list of what still needs a Mac or Windows session.

### C. Built-in cleanup model

**User story.** I can download a local cleanup model in Settings, and it tidies filler words, self-corrections, and spoken lists without my supplying a file.

**Behavior.** The Models page offers a small default model (about 1 GB) and an optional larger one (about 2.5 GB), downloaded with pinned URLs and checksums like the transcription models. The service starts the cleanup worker when a downloaded model exists. Cleanup removes filler words, resolves explicit "actually" corrections, and formats spoken lists, and falls back to the raw text on error.

**Done condition.** A fresh profile can download the model and see cleanup applied to a sample WAV, with no networking needed after download. Names, numbers, and negation survive the eval set.

**Proof method.** Model store tests, eval runs before and after on the existing fixtures plus new filler, correction, and list cases, with cleanup timings recorded.

### D. Names from context and learning from corrections

See **Everyday dictation → 4** for corrections. Additionally, bias spelling toward names already present in the captured surrounding text.

**Done condition.** A name spelled one way in the field is spelled the same way in the next dictation. **Proof method.** Unit tests on the name extraction and an eval case with a planted name.

### E. Developer mode

**User story.** In a code editor or terminal I can say "camel case user name" and get `userName`, and file names match the project.

**Behavior.** Spoken casing commands (camel, snake, kebab, pascal, constant) apply to the following words. Terminal and editor destinations keep literal text by default.

**Done condition.** Each casing command produces the right output and is ignored in other destinations unless enabled. **Proof method.** Unit tests per command and a terminal dictation check.
