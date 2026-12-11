# DelphiScribe on Linux

```sh
delphiscribe doctor
```

Run the diagnostic from the desktop where you use DelphiScribe. It identifies the session, checks the active desktop adapter and daemon, and reports the audio server and selected input. For a Wayland session it can also list advertised protocols with `wayland-info`, and read the capabilities of the running desktop portal. All probes are read-only.

## Desktop support

GNOME Wayland has the DelphiScribe adapter for hold-to-talk, target checks, text insertion, and the voice-reactive window indicator. The Shell extension adds a top-bar button for Settings and Learned words. Install and enable the extension, then start the daemon as the same desktop user. GNOME Shell provides the target window identity and frame geometry. [GNOME setup](../platforms/linux/README.md#first-run) · [Mutter window frame API](https://gnome.pages.gitlab.gnome.org/mutter/meta/method.Window.get_frame_rect.html)

If the diagnostic reports an older version of the extension in memory, reload the extension or sign out and back in to start using the installed version.

After saving shortcut changes, check the status below the shortcut controls on the General page of Settings or run `delphiscribe doctor`. Both compare the saved shortcuts with the values reported by the running daemon. Restart dictation if the saved values differ. A daemon started with `serve --hotkey` uses that override for hold-to-talk.

On KDE Plasma, open **DelphiScribe Tray** from the launcher or run `delphiscribe tray`. Click the icon to open Settings, or right-click for Learned words and Quit. An AppImage can start the tray with the same `tray` argument.

For KDE Plasma, Sway, Hyprland, COSMIC, GNOME X11, and other display sessions, the diagnostic identifies the environment and reports any discovered platform capabilities. These sessions and headless machines support local file transcription with a 16 kHz mono PCM WAV.

```sh
delphiscribe transcribe recording.wav
```

### Candidate desktop adapters

| Session | Shortcut and input | Window indicator |
| --- | --- | --- |
| KDE Plasma Wayland | GlobalShortcuts for press and release. RemoteDesktop/EIS for keyboard input after consent. | A KWin script or effect can track the active window and frame geometry. [KWin Workspace API](https://develop.kde.org/docs/plasma/kwin/api/) · [KWin Remote Desktop EIS implementation](https://github.com/KDE/kwin/blob/master/src/plugins/eis/eisbackend.cpp) |
| Sway | Prefer compositor bindings for press and release. The Wayland registry can report the virtual keyboard global. | Sway IPC supplies focused container and geometry. A layer-shell surface can render the indicator without taking keyboard focus. [Sway IPC](https://github.com/swaywm/sway/blob/master/sway/sway-ipc.7.scd) · [Sway virtual keyboard registration](https://github.com/swaywm/sway/blob/master/sway/input/input-manager.c) |
| Hyprland | Prefer compositor bindings or a verified GlobalShortcuts portal. Check the exposed virtual keyboard protocol before choosing an input backend. | The compositor socket reports active window changes. Use those events with window geometry and a layer-shell surface. [Hyprland IPC](https://wiki.hypr.land/ipc/) · [Exposed Wayland protocols](https://github.com/hyprwm/Hyprland/blob/main/src/managers/ProtocolManager.cpp) |
| COSMIC | Check for a virtual keyboard or a consented RemoteDesktop backend. | COSMIC toplevel info reports activation and per-output geometry in version 2. Probe it separately from layer shell. The compositor can restrict both to unsandboxed clients. [COSMIC toplevel info](https://github.com/pop-os/cosmic-protocols/blob/main/unstable/cosmic-toplevel-info-unstable-v1.xml) · [Compositor protocol registration](https://github.com/pop-os/cosmic-comp/blob/master/src/state.rs) |
| X11 | A future adapter can use native X11 bindings and XTEST on an X11 session. | EWMH identifies the active window and frame extents. [XTEST](https://xorg.freedesktop.org/archive/X11R7.7/doc/libXtst/xtestlib.html) · [EWMH](https://specifications.freedesktop.org/wm/latest/ar01s03.html) |

The name of a compositor or the presence of a utility just identifies a candidate. Require the live protocol or IPC connection before enabling any adapter. Treat shortcut binding, keyboard consent, target verification, and the ability to follow a target frame as independent checks. A layer-shell surface anchors to an output. It still needs a separate source of target identity and bounds. [GlobalShortcuts portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html) · [RemoteDesktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) · [Layer Shell protocol](https://github.com/swaywm/wlr-protocols/blob/master/unstable/wlr-layer-shell-unstable-v1.xml)

For a new adapter, test holding and releasing the shortcut, moving the original window across monitors, losing focus, and closing the destination during capture. If the target is unknown or has changed, keep the transcript for recovery with `delphiscribe last`.

## Wearable dictation button

Pair the wearable in GNOME Bluetooth settings as a Bluetooth Low Energy keyboard using HID over GATT. A USB receiver also works when it presents the button as a keyboard. In **Settings → General**, choose a **Dictation key** that matches the key the button sends. Save and restart dictation. Select the receiving text field before using the button. [Bluetooth HID over GATT](https://www.bluetooth.com/specifications/specs/hid-over-gatt-profile-hogp/)

| Control | Example GNOME binding | Firmware behavior |
| --- | --- | --- |
| Dictation | Pause (`0x48`) | Send key down on press and key up on release. Hold to dictate until release, or tap to start and tap again to finish. |
| Voice editing | Scroll Lock (`0x47`) | Use the same press and release events. Tap or hold the edit key, say what to change, then review the rewrite. |
| Previously configured peripheral | F9 (`0x42`) | Send one press and release per tap to start or stop dictation. The peripheral row appears when a binding was previously saved. |

First-run edit key detection on GNOME tries Scroll Lock, then Pause, then available function keys. Settings shows the key selected for your keyboard. If the wearable should toggle ordinary dictation with Scroll Lock, assign another edit key first and choose Scroll Lock as the dictation key.

The usage IDs are on HID page `0x07` (Keyboard/Keypad). [USB HID Usage Tables](https://www.usb.org/document-library/hid-usage-tables-17)

Choose the audio source separately under **Microphone**. A button can use a mic already connected to the computer. A wearable with a built-in mic needs an audio input the desktop recognizes, such as a Bluetooth headset microphone or a receiver that presents a USB audio input. With PipeWire and WirePlumber, the Bluetooth headset profile can expose a microphone. Dictation runs locally. [WirePlumber Bluetooth audio](https://pipewire.pages.freedesktop.org/wireplumber/daemon/configuration/bluetooth.html)

If a start/stop button disconnects during a recording, press the same shortcut on another keyboard to finish the dictation.

## Audio recovery

DelphiScribe captures with `parec` and plays chimes with `paplay`. The setup works with PulseAudio and with PipeWire through its `pipewire-pulse` compatibility service. Fedora and Debian or Ubuntu package these tools with `pulseaudio-utils`. [PipeWire Pulse protocol](https://docs.pipewire.org/page_module_protocol_pulse.html)

**Native PipeWire responds, but the Pulse server does not.** Check the Pulse compatibility service and socket from your desktop session.

```sh
systemctl --user status pipewire-pulse.socket pipewire-pulse.service
pactl info
```

**The selected microphone is unavailable.** Reconnect it or choose a connected mic in **DelphiScribe → Settings → General**. A capture started with `DELPHISCRIBE_DEVICE` or `serve --device` uses that input until the override is removed. For a system default device, check the mic selection and mute state in the desktop sound settings.

```sh
pactl get-default-source
pactl list short sources
```

**The source is a playback monitor.** Monitor sources capture system audio. Choose a physical microphone in Settings for push-to-talk.
