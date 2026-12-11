# DelphiScribe for Linux

Choose the Debian package for Debian-family distributions, the RPM for Fedora-family distributions, or the AppImage to run the app without a package manager. These packages target x86-64 Linux. GNOME Shell 51 on Wayland provides the shortcut, focused-window indicator and automatic insertion. Run `delphiscribe doctor` to see the capabilities of your session.

## First run

Open **DelphiScribe** from your app menu or double-click the AppImage. To run explicit commands against an AppImage, use its filename in place of `delphiscribe`.

1. Run `delphiscribe install-live-model` once to download the local English model.
2. Enable `delphiscribe@delphiscribe.local` in GNOME Extensions after signing in again. If you are using the AppImage, run `./DelphiScribe-0.1.3-x86_64.AppImage install-extension` before enabling it.
3. Run `delphiscribe serve --live` in a terminal. Focus an editable field and hold the **Dictation key** shown in General settings (usually F8). Release to finish, or tap once to start and again to stop.

The GNOME top-bar icon opens Settings or Learned words. On KDE Plasma, use **DelphiScribe Tray** from the launcher or run `delphiscribe tray` to add the icon to the system tray.

The application looks for models under `$XDG_DATA_HOME/delphiscribe/models`, usually `~/.local/share/delphiscribe/models`. Model weights are separate downloads. For Standard dictation or custom weights, see the [settings guide](../../docs/settings.html). Recording requires the host’s PulseAudio-compatible server and `parec`. Sound cues use `paplay`. Both tools are in `pulseaudio-utils`.

Open **Settings manual** in the app for mode, sound, appearance, learned words and transcript recovery. The manual works offline. Debian and RPM installations also include the browser companion in `/usr/share/delphiscribe/chrome`. Load the folder as an unpacked browser extension and run `delphiscribe install-browser-host EXTENSION_ID` to register its native host.

## Build packages from source

From the project root on x86-64 Linux, install Rust, curl, tar, zip and the desired packaging tools. The release workflow uses Ubuntu 24.04 as the build baseline. AppImage still uses the host’s system libraries and compositor.

```bash
./scripts/bootstrap
./platforms/linux/stage.sh target/release/delphiscribe .runtime target/linux-stage
./platforms/linux/package-deb.sh target/linux-stage 0.1.3 target/packages
./platforms/linux/package-rpm.sh target/linux-stage 0.1.3 target/packages
./platforms/linux/package-appimage.sh target/linux-stage 0.1.3 target/packages
```
