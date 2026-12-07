# DelphiScribe design

The app should feel like part of the desktop. The focused window gets an ice-blue rim and an aqua trace that responds to speech. The highlighted window is the insertion destination.

- Idle: the window looks normal.
- Recording: the rim appears immediately. The lower trace follows voice energy and rests flat in silence.
- Processing: a quieter rim stays visible while the microphone is closed.
- Done or cancelled: the rim clears immediately. An insertion error says where to recover the text.
- Reduced motion: keep the stable rim and skip the moving trace.

Keep the overlay keyboard-transparent and mouse-transparent. Render the small waveform strip independently of the window frame. The model and browser paths are usable with the overlay disabled.

## Native settings

The settings app uses egui and follows the desktop appearance on first launch. One branded title bar sits across the top on every system: the delta, the DelphiScribe name and the current page title. macOS keeps its own traffic lights on the left. Linux and Windows get minimise, maximise and close on the right, with a red close hover, drag to move, double-click to maximise and resizable edges. Linux windows have 12-point rounded corners and a hairline outline. The side rail below the bar handles navigation. Each page has a 28-point title on the canvas and one continuous settings sheet. Inside the sheet, 17-point section headings, 15-point labels and 13-point supporting text establish the reading order. Hairline rules divide related groups. The recording preview shows the actual rim colors against a miniature receiving window.

Use a 180-point rail with labeled navigation icons at standard widths. Below 690 points, place the three tabs in the header. Use 34-point form controls and align selectors to a 224-point column. Boolean settings use a labeled full-row target with a switch on the trailing edge. Keep vocabulary rows at 28 points for scanning. Save feedback and Save changes stay in the footer while the settings sheet scrolls. Ctrl+Enter saves from the keyboard.

- Keep microphone, output, pause insertion and sound choices visible with plain labels.
- Offer explicit light and dark themes. Preview the theme and chimes without saving.
- Keep one spelling field above a dense list of saved words and phrases. Show focus and keep the row shortcuts visible. Super+Shift+D opens the add form on GNOME. Enter adds a typed spelling or edits a focused row. Delete removes the focused row from the draft.
- Give entries and suggestions separate actions. Suggest spellings from completed dictation only with user opt-in.
- Show History in the settings rail. Keep the save toggle, view selector, and deletion confirmation above the time-ordered entries, with one copy action for the chosen text version.
- Allow Last word, Nearby text, or Whole field as local cleanup context. Keep context off for cleanup by default.
- Use native controls in the running app as the UI reference and inspect both themes on GNOME.
- Label each model by its name and supported use. Show the selection for the saved language and mode, local status, download size, and Download or Update and Remove controls. Move removed files to Trash and show download progress.

The recording accent offers Ice, Mint, Amber, Orchid, Rainbow, and a custom color. A custom color derives its rim, glow, and trace from one hex value. On GNOME the indicator has five animations: Wave (the compact lower trace), Silk (three thin crossing strands in the same bottom gap), Embers (sparks that rise inside the lower edge where the voice is loudest), Pills (a small mirrored equaliser just inside the bottom edge), and Pulse (light that runs from the bottom centre around both sides of the rim on each syllable). Keep every animation shallow and softer than the continuous rim so the window content stays readable, and leave nothing moving in silence. Respect the system motion preference by showing a steady rim when animations are disabled.

## Identity

A single stroke draws a Greek delta and folds its baseline into a speech waveform. Use the delta on the launcher, in the installer and beside the DelphiScribe name on the manual cover. Set the name exactly as shown, in the same sans serif as its surroundings. Keep a quarter of the icon width clear around a standalone mark. At 16 px use the tile alone. Give an icon-only launcher the accessible name “DelphiScribe”. Treat a mark beside the written name as decorative.

The originals live in [assets/brand](assets/brand/). Use the SVG for scalable artwork, the transparent 512 px PNG for native image loaders and the multi-resolution ICO for Windows. All three use the same navy tile and mint stroke in both themes. The delta supplies the Greek reference. Body typography, navigation and control names stay familiar to desktop users.

The panel icon uses the same delta and waveform. GNOME and macOS use a 16-point monochrome glyph tinted by the shell. The KDE Plasma tray and Windows notification area use the mint mark on the navy tile. Give the icon the accessible name “DelphiScribe” and let the desktop handle the menu.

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
