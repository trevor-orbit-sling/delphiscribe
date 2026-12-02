# macOS validation

**Done condition:** An unsigned native app bundle launches its local decoder, records on F8 press, sends ordered PCM, inserts only into the original focused window and keeps the last transcript recoverable. The overlay follows that window, reflects input level and respects Reduce Motion.

**Proof method:** Package the arm64 app on a macOS runner, inspect its linked libraries, and use a Mac logged into a graphical session to verify F8, permissions, audio, focus changes, reduced motion, color choices and Last. Test with TextEdit and a terminal without submitting a command.

Source parsing and bundle script checks can run outside macOS. Accessibility, microphone and overlay behavior require native desktop testing.

## Verified from Fedora

- Swift 6.3.2 parsed every macOS source file and typechecked the shared Foundation transport under Swift 6.
- The same transport sent a prerecorded microphone stream to the real local Rust decoder. It received “We are” while withholding the second half of the audio, then joined the later deltas and final flush. The joined text matched the full text returned for recovery.
- The bundle plist and package script parsed. The pinned Apple silicon runtime matched its SHA-256, and every bundled Mach-O library reported arm64.

Native Xcode compilation, the app zip and desktop verification remain pending on a Mac.
