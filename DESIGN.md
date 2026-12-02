# DelphiScribe design

The app should feel like part of the desktop. The focused window gets an ice-blue rim and an aqua trace that responds to speech. The lower trace is the one moving element. The highlighted window is the insertion destination.

- Idle: the window looks normal.
- Recording: the rim appears immediately. The lower trace follows voice energy and rests flat in silence.
- Processing: a quieter rim stays visible while the microphone is closed.
- Done or cancelled: the rim clears immediately. An insertion error says where to recover the text.
- Reduced motion: keep the stable rim and skip the moving trace.

Keep the overlay keyboard-transparent and mouse-transparent. Render the small waveform strip independently of the window frame. The model and browser paths are usable with the overlay disabled.

## Native settings

The settings app uses egui and follows system light or dark appearance by default. A navy and teal palette and a small waveform connect the window to the recording indicator. The navigation keeps frequent controls in General and spellings and aliases in Learned words. Open Learned words directly with Super+Shift+D. Use the footer to save and Ctrl+Enter for keyboard entry.

- Keep microphone, output, pause insertion and sound choices visible with plain labels.
- Offer explicit light and dark themes. Preview the theme and chimes without saving.
- Give entries and suggestions separate actions. Suggest spellings from completed dictation only with user opt-in.
- Allow Last word, Nearby text, or Whole field as local cleanup context. Keep context off for cleanup by default.
- Use native controls in the running app as the UI reference and inspect both themes on GNOME.

The recording accent offers Ice, Mint, Amber, Orchid, and Rainbow. Particles are optional and react to voice while the mic is open. Respect the system motion preference by showing only a steady rim when animations are disabled.

## Identity

A single stroke draws a Greek delta and folds its baseline into a speech waveform. Use the delta on the launcher, in the installer and beside the DelphiScribe name on the manual cover. Set the name exactly as shown, in the same sans serif as its surroundings. Keep a quarter of the icon width clear around a standalone mark. At 16 px use the tile alone. Give an icon-only launcher the accessible name “DelphiScribe”. Treat a mark beside the written name as decorative.

The originals live in [assets/brand](assets/brand/). Use the SVG for scalable artwork, the transparent 512 px PNG for native image loaders and the multi-resolution ICO for Windows. All three use the same navy tile and mint stroke in both themes. The delta supplies the Greek reference. Body typography, navigation and control names stay familiar to desktop users.

## Theme tokens

Follow the desktop appearance on first launch. An explicit Light or Dark choice overrides it. Use ink for primary labels, secondary for supporting text and accent for focus indicators, selected navigation and primary actions. On a filled primary action use the on-accent foreground.

| Role | Light | Dark |
| --- | --- | --- |
| Canvas | `#F7F6F0` | `#10232D` |
| Surface | `#FFFFFF` | `#18333E` |
| Ink | `#142D38` | `#F2F4EE` |
| Secondary | `#465E66` | `#B2C7CB` |
| Accent | `#006B68` | `#80DECF` |
| On accent | `#FFFFFF` | `#142D38` |

Measured sRGB contrast on the less favorable of canvas and surface is 13.26:1 for light ink, 6.35:1 for light secondary and 5.87:1 for light accent. Dark equivalents are 11.98:1, 7.54:1 and 8.39:1. Filled primary controls have 6.36:1 contrast in light and 9.07:1 in dark. Keep supporting text opaque to retain those values. Pair each recording swatch with its name and a visible selection indicator. The settings accent stays consistent when a user personalizes the recording rim.

For acceptance, compare the launcher at 16 and 64 px, open settings in both appearances and check that the selected theme and recording swatch can each be identified without color. During dictation, the rim continues to identify the receiving window.
