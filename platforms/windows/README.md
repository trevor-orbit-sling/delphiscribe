# DelphiScribe for Windows

## Build and acceptance

**Done condition.** A Windows x64 desktop can launch the app, select local model weights, hold F8 in an editable application, see the receiving window highlighted and receive stable text while holding the key. Switching applications prevents further insertion, and the tray can recover the transcript. Escape cancels pending insertion. Turning off Animation effects in Windows keeps the rim steady.

**Proof method.** Cross-compile and package the frontend, inspect all runtime files and the package checksum, then repeat the following on native Windows with the packaged application.

1. Open Notepad and check F8 press, speech and release. Verify the rim, waveform and text before release.
2. Hold F8 while switching to a different window and back. Verify that text stops inserting, then use **Copy last transcript** from the tray.
3. Try the five color choices, particles and the Windows accessibility animation setting, including when moving the original window between displays.
4. Deny microphone access, then reconnect or enable the microphone and retry. Check that the tray explains the failure and the next attempt works.
5. Repeat in Windows Terminal and a non-elevated browser. Injected Unicode events should contain no Enter key. If a target rejects Unicode injection, copy the recovered transcript from the tray.
6. Quit and check that neither the tray nor inference worker remains running.

The native window outline appears during capture and final decoding. It keeps the receiving app focused and passes mouse input through. The desktop worker uses a local English model, so the first launch needs a model file.

## Run a packaged build

Extract the ZIP and open **DelphiScribe.exe**. Right-click the DelphiScribe delta in the taskbar notification area to open its menu. Windows may place it under **Show hidden icons**. Put [Parakeet Unified English Q4_K_M](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/blob/843b1b1/parakeet-unified-en-0.6b-Q4_K_M.gguf) at `%LOCALAPPDATA%\DelphiScribe\models\parakeet-unified-en-0.6b-Q4_K_M.gguf` or select it from **Choose local model**. Once the tray shows **Ready**, hold **F8** to dictate. Press **Escape** to cancel. Use **Copy last transcript** for text that could not be inserted. Transcript recovery lives in memory, and copied text uses the system clipboard.

Windows 10 and 11 x64 are build targets. Windows can block input to applications running at a higher integrity level. The focus check verifies foreground window, process and the native focused control when Windows exposes it. Browser tabs that share a native control can be indistinguishable. Keep the intended tab active while dictating.

## Package

Run on Windows with the .NET 8 SDK and the shared x64 native inference engine and runtime.

```powershell
& platforms/windows/package.ps1 -Engine path/to/delphiscribe-engine.exe -Runtime path/to/extracted-runtime -Destination dist
```

The script publishes a self-contained x64 frontend, includes the supplied local engine and native libraries, and writes a ZIP and SHA-256 checksum. Install the [Microsoft Visual C++ x64 Redistributable](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) if the package does not contain those runtime DLLs and Windows reports them missing.
