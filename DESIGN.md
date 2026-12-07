# DelphiScribe design

The app should feel like part of the desktop. The focused window gets an ice-blue rim and an aqua trace that responds to speech. The highlighted window is the insertion destination.

- Idle: the window looks normal.
- Recording: the rim appears immediately. The lower trace follows voice energy and rests flat in silence.
- Processing: a quieter rim stays visible while the microphone is closed.
- Done or cancelled: the rim clears immediately. An insertion error says where to recover the text.
- Reduced motion: keep the stable rim and skip the moving trace.

Keep the overlay keyboard-transparent and mouse-transparent. Render the small waveform strip independently of the window frame. The model and browser paths are usable with the overlay disabled.

## Native settings

The settings app uses egui and follows the desktop appearance on first launch. It is the same window on Linux, macOS and Windows. One branded title bar sits across the top on every system: the delta, the DelphiScribe name and the current page title. macOS keeps its own traffic lights on the left. Linux and Windows get minimise, maximise and close on the right, with a red close hover, drag to move, double-click to maximise and resizable edges. Linux windows have 12-point rounded corners and a hairline outline.

Direction: a quiet native preferences window. Titled groups of rows, as in GNOME Settings and macOS System Settings, so it reads as part of the desktop on all three systems. The accent appears only on the selected page, switches that are on, focus and the one primary action in view.

### Pages

The rail lists seven pages in the order a new user needs them. A hairline separates what shapes the text from how the app looks and runs.

| Page | Holds | Why it is its own page |
| --- | --- | --- |
| General | Keys (dictation and edit, with clash warnings), Dictation (language, mode, pauses, insertion tip), Microphone and sound, Startup | What you set once to start dictating |
| Writing styles | Default style (Output style, Cleanup context) and Styles by app | One question, “how is my text tidied?”, that was buried at the bottom of General. It applies only to Standard English, and says so with a way back to General when it doesn’t |
| Words | Your words, Suggestions | A list you add to often. Super+Shift+D opens it ready for a new word |
| Snippets | Your snippets | A second list with its own editor. On one page with Words, each form pushed the other list off screen |
| Appearance | Theme, Recording indicator | |
| Models | Speech models, Model folder | |
| History | Saving, Saved dictations | |

### Layout

- Each page opens with a 24-point semibold title and one 14-point line saying what the page is for. Below it, 15-point semibold group headings sit on the canvas above a card of rows. Hairlines run edge to edge between rows.
- Three levels of text and no more: semibold ink for titles and headings, regular ink for labels and values, 13-point secondary for descriptions and captions. Weight comes from Inter SemiBold, bundled with Inter Regular from [assets/fonts](assets/fonts/), because egui’s own strong text only changes colour.
- A row is a label with an optional description on the left and one 224-point control on the right. In a card narrower than 400 points the control moves under the label at full width. Boolean rows are one full-row target with a switch on the trailing edge.
- Spacing steps: 2 points between a label and its description, 8 around a hairline, 18 above a group heading, 24 at the foot of a page. Controls are 34 points tall. Cards have 16 points of padding and 10-point corners.
- The settings column is at most 720 points wide and centred in what the rail leaves. Page margins are 24 points, 16 in a compact window. A slim scrollbar floats in the margin so every page is the same width.
- Use the 180-point rail with icons and labels at standard widths. Below 690 points the rail keeps only its icons, 52 points wide, with the page name as a tooltip and accessible name. The window works down to 450 by 425 points.

### Lists

- A list is a card of 34-point rows. The row is a button that opens its editor in place. Remove is a quiet text button at the trailing edge. Snippet rows also carry a switch, and show the cue in semibold followed by the first line of its text.
- Adding starts from an **Add word** or **Add snippet** button in the group heading. The editor opens at the top of the list and closes on Cancel or Escape. Escape never discards typed snippet text. The word editor stays open after Enter so several words can be added in a row.
- Keep the keyboard paths: Enter on a row edits it, Delete removes it, Enter in the word field adds it, Ctrl+Enter saves, including a word or snippet still in its editor. The caption under a list names Enter and Delete while a row has keyboard focus, and otherwise gives one tip.
- An empty list shows a short title, one line on what belongs there and the primary action. No heading button competes with it.
- Give entries and suggestions separate actions. Suggest spellings from completed dictation only with user opt-in.

### Saving

Settings stay a draft until saved. The save bar is hidden while nothing has changed. It appears along the bottom with the first unsaved change, with an accent dot and “Unsaved changes”, **Discard** and the filled **Save changes**. Errors stay in the bar until the next save. “Settings saved.” clears itself after four seconds. Start at login, model downloads and clearing history act at once, as before.

### Never

- A disabled button as the resting state of a page. Hide an action that cannot apply, such as Remove for a model that is not installed.
- A form that is always open above the list it adds to.
- Help text between rows that belongs to no row. Attach it to a row as its description or to a card as its caption.
- A card inside a card. The indicator preview is the one inset surface.

### Kept

- Keep microphone, output, pause insertion and sound choices visible with plain labels.
- Offer explicit light and dark themes. Preview the theme and chimes without saving.
- Show History in the settings rail. Keep the save toggle, view selector, and deletion confirmation above the time-ordered entries, with one copy action for the chosen text version.
- Allow Last word, Nearby text, or Whole field as local cleanup context. Keep context off for cleanup by default.
- Use native controls in the running app as the UI reference and inspect both themes on GNOME.
- Label each model by its name and supported use. Show the selection for the saved language and mode, local status, download size, and Download or Update and Remove controls. Move removed files to Trash and show download progress.
- The recording preview shows the actual rim colors against a miniature receiving window.

### Checking the window

Debug builds save a screenshot of any page and state without touching the pointer. See `src/gui/capture.rs` for `DELPHISCRIBE_CAPTURE` and its page, theme, size, scroll and state options. Check each page in light and dark at 450 by 461, 818 by 734 and a large window, with an empty profile and with long names.

Known gaps: the bundled fonts have no Chinese, Japanese or Korean glyphs, so such words show as boxes in lists. Model rows still place two buttons beside the longest model name at the smallest width.

The recording accent offers Ice, Mint, Amber, Orchid, Rainbow, and a custom color. A custom color derives its rim, glow, and trace from one hex value. On GNOME the indicator has five animations: Wave (the compact lower trace), Silk (three thin crossing strands in the same bottom gap), Embers (sparks that rise inside the lower edge where the voice is loudest), Pills (a small mirrored equaliser just inside the bottom edge), and Pulse (light that runs from the bottom centre around both sides of the rim on each syllable). Keep every animation shallow and softer than the continuous rim so the window content stays readable, and leave nothing moving in silence. Respect the system motion preference by showing a steady rim when animations are disabled.

## Identity

A single stroke draws a Greek delta and folds its baseline into a speech waveform. Use the delta on the launcher, in the installer and beside the DelphiScribe name on the manual cover. Set the name exactly as shown, in the same sans serif as its surroundings. Keep a quarter of the icon width clear around a standalone mark. At 16 px use the tile alone. Give an icon-only launcher the accessible name “DelphiScribe”. Treat a mark beside the written name as decorative.

The originals live in [assets/brand](assets/brand/). Use the SVG for scalable artwork, the transparent 512 px PNG for native image loaders and the multi-resolution ICO for Windows. All three use the same navy tile and mint stroke in both themes. The delta supplies the Greek reference. Body typography, navigation and control names stay familiar to desktop users.

The panel icon uses the same delta and waveform. GNOME and macOS use a 16-point monochrome glyph tinted by the shell. The KDE Plasma tray and Windows notification area use the mint mark on the navy tile. Give the icon the accessible name “DelphiScribe” and let the desktop handle the menu.

## Theme tokens

Follow the desktop appearance on first launch. An explicit Light or Dark choice overrides it. Use ink for primary labels, secondary for supporting text and accent for focus indicators, selected navigation and primary actions. On a filled primary action use the on-accent foreground.

| Role | Light | Dark |
| --- | --- | --- |
| Canvas, and the well of a text field | `#F7F6F0` | `#10232D` |
| Surface | `#FFFFFF` | `#18333E` |
| Ink | `#142D38` | `#F2F4EE` |
| Secondary | `#465E66` | `#B2C7CB` |
| Accent | `#006B68` | `#80DECF` |
| On accent | `#FFFFFF` | `#142D38` |

Measured sRGB contrast on the less favorable of canvas and surface is 13.26:1 for light ink, 6.35:1 for light secondary and 5.87:1 for light accent. Dark equivalents are 11.98:1, 7.54:1 and 8.39:1. Filled primary controls have 6.36:1 contrast in light and 9.07:1 in dark. Keep supporting text opaque to retain those values. Pair each recording swatch with its name and a visible selection indicator. The settings accent stays consistent when a user personalizes the recording rim.

For acceptance, compare the launcher at 16 and 64 px, open settings in both appearances and check that the selected theme and recording swatch can each be identified without color. During dictation, the rim continues to identify the receiving window.
