import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GioUnix from 'gi://GioUnix';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as MessageTray from 'resource:///org/gnome/shell/ui/messageTray.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {getInputSourceManager, INPUT_SOURCE_TYPE_XKB} from 'resource:///org/gnome/shell/ui/status/keyboard.js';

import {Chip, Preview, copyText} from './chip.js';
import {editingLabel, graphemeCount, insertedTip} from './editing.js';
import {
    MESSAGES, PRIMARY_POLL_MS, PRIMARY_SETTLE_MS, PRIMARY_TIMEOUT_MS, fallbackPlan, lastSelectionMatches,
    lastTarget, selectionStillValid,
} from './fallback.js';
import {KeyGesture, keyLabel} from './hotkeys.js';
import {Overlay} from './overlay.js';
import {afterRelease, returnDeadline, waitForTarget} from './timing.js';

const SERVICE = 'org.delphiscribe.DelphiScribe';
const PATH = '/org/delphiscribe/DelphiScribe';
const SETTINGS_APP = 'org.delphiscribe.DelphiScribe.desktop';
const NEXT_INTERVAL_US = 64_000;
const PASTE_INTERVAL_US = 120_000;
const MAX_CLIPBOARD_BYTES = 128 * 1024 * 1024;
const TEXT_MIME = 'text/plain;charset=utf-8';
const TEXT_FORMATS = new Set(['STRING', 'TEXT', 'UTF8_STRING', 'COMPOUND_TEXT']);
const JOINED_SCRIPTS = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;
const TERMINALS = new Set([
    'org.gnome.terminal', 'gnome-terminal', 'gnome-terminal-server', 'org.gnome.ptyxis', 'ptyxis',
    'org.gnome.console', 'kgx', 'com.mitchellh.ghostty', 'ghostty', 'kitty', 'alacritty',
    'org.wezfurlong.wezterm', 'wezterm', 'foot', 'org.kde.konsole', 'konsole', 'xfce4-terminal',
]);

function call(owner, method, signature = '()', args = [], timeout = 30_000) {
    return new Promise((resolve, reject) => {
        Gio.DBus.session.call(owner, PATH, SERVICE, method, new GLib.Variant(signature, args),
            null, Gio.DBusCallFlags.NO_AUTO_START, timeout, null, (bus, result) => {
                try {
                    const values = bus.call_finish(result).deepUnpack();
                    resolve(values);
                } catch (error) {
                    reject(error);
                }
            });
    });
}

function windowId(window) {
    return window ? window.get_stable_sequence() : 0;
}

function isTerminal(...identifiers) {
    return identifiers.some(name => TERMINALS.has(name?.toLowerCase().replace(/\.desktop$/, '')));
}

function unknownMethod(error) {
    return Gio.DBusError.get_remote_error(error) === 'org.freedesktop.DBus.Error.UnknownMethod';
}

/** The message a D-Bus error carries, without its error name. */
function remoteMessage(error, fallback) {
    if (!(error instanceof GLib.Error) || !Gio.DBusError.is_remote_error(error))
        return fallback;
    Gio.DBusError.strip_remote_error(error);
    return error.message || fallback;
}

function fitText(text, preceding) {
    if (!preceding || /\s$/u.test(preceding) || /^[\s\p{Pe}\p{Pf},.;:!?…%。，、；：！？]/u.test(text) ||
        /[\p{Ps}\p{Pi}]$/u.test(preceding) ||
        /^[’'](?:s|t|d|ll|re|ve|m)\b/iu.test(text) ||
        (JOINED_SCRIPTS.test([...preceding].at(-1)) && JOINED_SCRIPTS.test([...text][0])))
        return text;
    return ` ${text}`;
}

function delay(ms) {
    return new Promise(resolve => GLib.timeout_add(GLib.PRIORITY_DEFAULT, ms, () => {
        resolve();
        return GLib.SOURCE_REMOVE;
    }));
}

function snapshotFormat(selection, type, format) {
    const output = Gio.MemoryOutputStream.new_resizable();
    const cancellable = new Gio.Cancellable();
    const timer = GLib.timeout_add_once(GLib.PRIORITY_DEFAULT, 1500, () => cancellable.cancel());
    return new Promise((resolve, reject) => {
        selection.transfer_async(type, format, MAX_CLIPBOARD_BYTES + 1, output, cancellable, (manager, result) => {
            try {
                manager.transfer_finish(result);
                if (output.get_data_size() > MAX_CLIPBOARD_BYTES)
                    throw new Error('Clipboard data exceeds the snapshot limit');
                output.close(null);
                resolve(Meta.SelectionSourceMemory.new(format, output.steal_as_bytes()));
            } catch (error) {
                reject(error);
            }
        });
    }).finally(() => {
        if (!cancellable.is_cancelled())
            GLib.Source.remove(timer);
    });
}

export default class DelphiScribe extends Extension {
    enable() {
        this._overlay = new Overlay();
        this._chip = new Chip();
        this._recoveryChip = new Chip({recovery: true});
        this._preview = null;
        this._tracker = Shell.WindowTracker.get_default();
        this._gesture = new KeyGesture();
        this._hold = 0;
        this._edit = 0;
        this._editKey = '';
        this._legacyToggle = 0;
        this._peripheral = 0;
        // What the last dictation inserted and where, so the edit key can find it.
        this._lastInsertion = null;
        // Every focus change, and every primary selection change with the
        // window focused at the time, for editing apps that share no text.
        this._focusRevision = 0;
        this._primaryGeneration = 0;
        this._primary = null;
        this._learnedWords = 0;
        this._copyShortcut = 0;
        this._escape = 0;
        this._session = null;
        this._owner = null;
        this._clipboard = null;
        this._recoveryNotice = null;
        this._clipboardGeneration = 0;
        this._lastPasteTime = 0;
        this._addPanel();
        const selection = global.display.get_selection();
        this._signals = [
            [global.display, global.display.connect('accelerator-activated', (_display, action) => {
                if (action && [this._hold, this._edit, this._peripheral, this._legacyToggle].includes(action))
                    this._keyDown(action);
                else if (action === this._escape)
                    this._cancel();
                else if (action === this._learnedWords && !this._session)
                    this._openLearnedWords();
                else if (action === this._copyShortcut)
                    this._copyLast();
            })],
            [global.display, global.display.connect('accelerator-deactivated', (_display, action) => {
                if (action && (action === this._hold || action === this._edit))
                    this._keyUp(action);
            })],
            [global.display, global.display.connect('notify::focus-window', () => {
                this._focusRevision++;
                const session = this._session;
                const focused = global.display.focus_window;
                if (session) {
                    session.focusRevision++;
                    if (session.window !== focused) {
                        session.interrupted = true;
                        this._overlay.clearTranscript();
                    }
                }
            })],
            [selection, selection.connect('owner-changed', (_selection, selectionType) => {
                if (selectionType === Meta.SelectionType.SELECTION_CLIPBOARD) {
                    this._clipboardGeneration++;
                } else if (selectionType === Meta.SelectionType.SELECTION_PRIMARY) {
                    this._primaryGeneration++;
                    this._primary = {
                        window: global.display.focus_window, focusRevision: this._focusRevision,
                        generation: this._primaryGeneration,
                    };
                }
            })],
            [Main.sessionMode, Main.sessionMode.connect('updated', () => {
                if (Main.sessionMode.isLocked) {
                    this._recoveryChip.unavailable();
                    this._cancel();
                }
            })],
            [Main.overview, Main.overview.connect('showing', () => this._cancel())],
        ];
        this._watch = Gio.bus_watch_name(Gio.BusType.SESSION, SERVICE, Gio.BusNameWatcherFlags.NONE,
            (_bus, _name, owner) => this._attach(owner),
            () => this._detach());
    }

    disable() {
        Gio.bus_unwatch_name(this._watch);
        this._closePreview();
        this._detach();
        this._recoveryNotice?.destroy(MessageTray.NotificationDestroyedReason.SOURCE_CLOSED);
        this._restoreClipboard();
        for (const [object, signal] of this._signals)
            object.disconnect(signal);
        this._keyboard = null;
        this._panel.destroy();
        this._panel = null;
        this._panelStatus = null;
        this._overlay.destroy();
        this._overlay = null;
        this._recoveryChip.destroy();
        this._chip.destroy();
        this._chip = null;
        this._lastInsertion = null;
    }

    async _attach(owner) {
        this._owner = owner;
        this._panelStatus.label.text = 'Connecting to dictation';
        try {
            const [key] = await call(owner, 'Config');
            if (owner !== this._owner)
                return;
            this._hold = this._grab(key, true);
            this._streaming = !key.includes('<');
            this._learnedWords = this._grab('<Super><Shift>d');
            this._copyShortcut = this._grab('<Super><Shift>c');
            this._panelStatus.label.text = this._hold ? 'Ready to dictate' : 'Shortcut unavailable';
            if (!this._hold)
                Main.notify('DelphiScribe', 'The dictation key is unavailable. Choose another key.');
            // An older service has no edit key; its start/stop key keeps working.
            const legacy = () => call(owner, 'ToggleShortcut', '()', [], 1000)
                .then(([key]) => ({key, legacy: true}));
            const [edit, [peripheral]] = await Promise.all([
                call(owner, 'EditShortcut', '()', [], 1000)
                    .then(([key]) => ({key, legacy: false}))
                    .catch(error => unknownMethod(error) ? legacy() : {key: '', legacy: false})
                    .catch(() => ({key: '', legacy: false})),
                call(owner, 'PeripheralShortcut', '()', [], 1000).catch(() => ['']),
            ]);
            if (owner !== this._owner)
                return;
            if (edit.key && edit.legacy) {
                this._legacyToggle = this._grab(edit.key);
            } else if (edit.key) {
                // The edit key also works in the preview, to try again.
                this._edit = this._grab(edit.key, true, true);
                this._editKey = this._edit ? edit.key : '';
                if (!this._edit)
                    Main.notify('DelphiScribe', 'The edit key is unavailable. Choose another key in Settings.');
            }
            if (peripheral)
                this._peripheral = this._grab(peripheral);
            if (peripheral && !this._peripheral) {
                Main.notify('DelphiScribe', 'The peripheral key is unavailable. Choose another key.');
            }
        } catch (error) {
            if (owner === this._owner) {
                this._panelStatus.label.text = 'Couldn’t connect to dictation';
                console.error(error);
            }
        }
    }

    _detach() {
        this._closePreview();
        this._cancel();
        this._ungrab(this._hold);
        this._ungrab(this._edit);
        this._ungrab(this._legacyToggle);
        this._ungrab(this._peripheral);
        this._ungrab(this._learnedWords);
        this._ungrab(this._copyShortcut);
        this._hold = 0;
        this._edit = 0;
        this._editKey = '';
        this._legacyToggle = 0;
        this._peripheral = 0;
        this._learnedWords = 0;
        this._copyShortcut = 0;
        this._owner = null;
        this._panelStatus.label.text = 'Dictation service is off';
    }

    _openLearnedWords() {
        this._openSettings('LearnedWords');
    }

    async _copyLast() {
        const owner = this._owner;
        if (!owner || Main.sessionMode.isLocked)
            return;
        try {
            const [text] = await call(owner, 'CompletedText', '()', [], 2000).catch(error => {
                if (unknownMethod(error))
                    return call(owner, 'Last', '(b)', [false], 750);
                throw error;
            });
            if (owner !== this._owner || Main.sessionMode.isLocked)
                return;
            if (text) {
                St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
                Main.notify('DelphiScribe', 'Copied the latest dictation.');
            } else {
                Main.notify('DelphiScribe', 'No dictation is available to copy yet.');
            }
        } catch (error) {
            if (owner === this._owner)
                Main.notify('DelphiScribe', 'Couldn’t copy the latest dictation.');
            console.error(error);
        }
    }

    _addPanel() {
        this._panel = new PanelMenu.Button(0.0, 'DelphiScribe');
        this._panel.add_child(new St.Icon({
            gicon: new Gio.FileIcon({file: this.dir.get_child('delphiscribe-symbolic.svg')}),
            style_class: 'system-status-icon',
        }));
        this._panelStatus = new PopupMenu.PopupMenuItem('Dictation service is off', {reactive: false});
        this._panel.menu.addMenuItem(this._panelStatus);
        this._contextStatus = new PopupMenu.PopupMenuItem('', {reactive: false});
        this._panel.menu.addMenuItem(this._contextStatus);
        this._contextStatus.hide();
        this._panel.menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        this._panel.menu.addAction('Settings', () => this._openSettings());
        this._panel.menu.addAction('Learned words', () => this._openLearnedWords());
        this._panel.menu.addAction('History', () => this._openSettings('History'));
        this._panel.menu.addAction('Copy last dictation', () => this._copyLast());
        Main.panel.addToStatusArea(this.uuid, this._panel);
    }

    _openSettings(action = null) {
        const app = GioUnix.DesktopAppInfo.new(SETTINGS_APP);
        const context = global.create_app_launch_context(global.get_current_time(), -1);
        try {
            if (!app)
                throw new Error('DelphiScribe Settings isn’t installed in the app menu.');
            if (action && app.list_actions().includes(action))
                app.launch_action(action, context);
            else
                app.launch([], context);
        } catch (error) {
            Main.notify('DelphiScribe', error.message);
        }
    }

    _grab(key, notifyRelease = false, inPopup = false) {
        let flags = Meta.KeyBindingFlags.IGNORE_AUTOREPEAT;
        if (notifyRelease)
            flags |= Meta.KeyBindingFlags.TRIGGER_RELEASE;
        const action = global.display.grab_accelerator(key, flags);
        if (action) {
            const modes = inPopup ? Shell.ActionMode.NORMAL | Shell.ActionMode.POPUP : Shell.ActionMode.NORMAL;
            Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), modes);
        }
        return action;
    }

    /** A DelphiScribe key went down. A tap toggles, a hold is push-to-talk. */
    _keyDown(action) {
        if (this._preview) {
            if (action !== this._edit)
                return;
            // The edit key in the preview means try again.
            this._closePreview();
            if (this._session)
                this._clear();
        }
        const now = GLib.get_monotonic_time() / 1000;
        const toggleOnly = action === this._peripheral || action === this._legacyToggle;
        const result = this._gesture.press(action, now, {toggleOnly});
        if (result === 'stop') {
            this._release();
        } else if (result === 'start') {
            const before = this._session;
            if (action === this._edit)
                this._pressEdit();
            else
                this._press();
            if (!this._session || this._session === before)
                this._gesture.reset();
            else if (this._gesture.state === 'latched')
                this._session.toggle = true;
        }
    }

    _keyUp(action) {
        const result = this._gesture.release(action, GLib.get_monotonic_time() / 1000);
        if (result === 'latch' && this._session)
            this._session.toggle = true;
        else if (result === 'stop')
            this._release();
    }

    _ungrab(action) {
        if (!action)
            return;
        Main.wm.allowKeybinding(Meta.external_binding_name_for_action(action), Shell.ActionMode.NONE);
        global.display.ungrab_accelerator(action);
    }

    /** Start a session for the focused window, or return null when none can start. */
    _newSession(edit) {
        const window = global.display.focus_window;
        if (!window || !this._owner || this._session || Main.sessionMode.isLocked || Main.overview.visible)
            return null;
        const wmClass = window.get_wm_class();
        const instance = window.get_wm_class_instance();
        const tracked = this._tracker.get_window_app(window)?.get_id();
        const app = tracked && !tracked.startsWith('window:') ? tracked : wmClass || instance || '';
        const session = {
            window, app, pid: Math.max(0, window.get_pid()), owner: this._owner, token: null, toggle: false,
            released: false, levelTimer: 0, nextPoll: 0, nextRequest: null, delivery: Promise.resolve(),
            precedingPaste: '', interrupted: false, resumeEnabled: false, closedTarget: false,
            returnBy: 0, recoveryReason: '', focusRevision: 0, releasedAt: 0,
            terminal: isTerminal(app, wmClass, instance), edit, inserted: '',
        };
        this._session = session;
        session.closed = window.connect('unmanaged', () => {
            session.closedTarget = true;
            this._suppressPaste(session, 'The original window closed.');
            this._overlay.hide();
            if (session.edit)
                this._cancel();
        });
        this._escape = this._grab('Escape');
        return session;
    }

    _startLevels(session) {
        session.levelTimer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 32, () => {
            this._pollNext(session);
            if (!session.readingLevels) {
                session.readingLevels = true;
                call(session.owner, 'Levels', '(t)', [session.token]).then(([levels]) => {
                    if (this._session === session && !session.released)
                        this._overlay.levels(levels);
                }).catch(() => {}).finally(() => { session.readingLevels = false; });
            }
            return GLib.SOURCE_CONTINUE;
        });
    }

    async _press() {
        const session = this._newSession(false);
        if (!session)
            return;
        const {window, app} = session;
        if (this._lastInsertion?.window === window)
            this._lastInsertion = null;
        this._chip.hide();
        this._overlay.show(window, 'recording');
        try {
            const [token] = await call(session.owner, 'StartWithContext', '(stu)',
                [app, windowId(window), session.pid]).catch(error => {
                if (!unknownMethod(error))
                    throw error;
                session.nextDisabled = true;
                return call(session.owner, 'Start', '(st)', [app, windowId(window)]);
            });
            session.token = token;
            if (this._session !== session) {
                await call(session.owner, 'Cancel', '(t)', [token]).catch(() => {});
                return;
            }
            // Focus may have moved before the daemon captured the original field,
            // so resuming is only allowed if focus stayed put until the capture ended.
            const allowResume = () => {
                if (this._session === session)
                    session.resumeEnabled = this._sameTarget(session) && !session.interrupted;
            };
            if (session.nextDisabled)
                allowResume();
            else
                call(session.owner, 'FieldCaptured', '(t)', [token], 1000).then(allowResume).catch(() => {});
            if (session.released)
                this._finish(session);
            else
                this._startLevels(session);
        } catch (error) {
            this._fail(session, 'Couldn’t start recording.', error);
        }
    }

    /** Start recording an edit instruction for the selection or the last dictation. */
    async _pressEdit() {
        const session = this._newSession(true);
        if (!session)
            return;
        const {window} = session;
        const last = this._lastInsertion?.window === window ? this._lastInsertion : null;
        this._overlay.show(window, 'recording', {tint: 'amber'});
        this._chip.show(window, 'Getting ready to edit…', {tone: 'edit', persistent: true});
        try {
            const [token, kind, words, problem] = await call(session.owner, 'StartEdit', '(stuts)',
                [session.app, windowId(window), session.pid, last ? windowId(window) : 0, last?.text ?? ''], 3000);
            if (this._session !== session) {
                if (token)
                    await call(session.owner, 'Cancel', '(t)', [token]).catch(() => {});
                return;
            }
            if (!token && kind === 'unreadable') {
                await this._fallbackEdit(session, problem);
                return;
            }
            if (!token) {
                this._clear();
                this._chip.show(window, problem || MESSAGES.nothing, {tone: 'error'});
                return;
            }
            this._editStarted(session, token, kind, words);
        } catch (error) {
            this._failEdit(session, unknownMethod(error)
                ? 'Update the DelphiScribe service to edit by voice.'
                : 'Couldn’t start editing.', error);
        }
    }

    _editStarted(session, token, kind, words) {
        Object.assign(session, {token, kind, words});
        this._chip.show(session.window, editingLabel(kind, words), {tone: 'edit', persistent: true});
        if (session.released)
            this._finishEdit(session);
        else
            this._startLevels(session);
    }

    /**
     * The app shares no field text. Use the primary selection: the user's
     * selection, or the last dictation selected with Shift+Left and confirmed
     * to be exactly that text. The clipboard is never touched.
     */
    async _fallbackEdit(session, problem) {
        const {window} = session;
        const plan = fallbackPlan({
            primary: this._primary, last: this._lastInsertion,
            now: {window, focusRevision: this._focusRevision},
        });
        const fail = message => {
            if (this._session !== session)
                return;
            this._clear();
            this._chip.show(window, message, {tone: 'error'});
        };
        if (!plan) {
            fail(problem || MESSAGES.unreadable);
            return;
        }
        let text;
        if (plan === 'selection') {
            text = await this._readPrimary();
            if (this._session !== session)
                return;
            if (!text?.trim()) {
                fail(MESSAGES.noSelection);
                return;
            }
        } else {
            const inserted = this._lastInsertion.text;
            const before = this._primaryGeneration;
            if (!this._sameTarget(session) || !this._selectBackwards(graphemeCount(lastTarget(inserted)))) {
                fail(MESSAGES.unreadable);
                return;
            }
            session.madeSelection = true;
            text = await this._waitForPrimary(before);
            if (this._session !== session)
                return;
            if (!lastSelectionMatches({
                inserted, primaryText: text, generationBefore: before, generationAfter: this._primaryGeneration,
            })) {
                fail(text === null ? MESSAGES.unreadable : MESSAGES.nothing);
                return;
            }
        }
        session.fallback = {window, focusRevision: this._focusRevision, text};
        try {
            const [token, kind, words, refused] = await call(session.owner, 'StartEditText', '(stuss)',
                [session.app, windowId(window), session.pid, plan, text], 2000);
            if (this._session !== session) {
                if (token)
                    await call(session.owner, 'Cancel', '(t)', [token]).catch(() => {});
                return;
            }
            if (!token) {
                fail(refused || MESSAGES.nothing);
                return;
            }
            console.log(`delphiscribe: editing the ${plan} from the primary selection`);
            this._editStarted(session, token, kind, words);
        } catch (error) {
            this._failEdit(session, unknownMethod(error)
                ? 'Update the DelphiScribe service to edit by voice.'
                : 'Couldn’t start editing.', error);
        }
    }

    /** The primary selection as text, or null when unsupported, empty or slow. */
    _readPrimary() {
        const formats = global.display.get_selection().get_mimetypes(Meta.SelectionType.SELECTION_PRIMARY) ?? [];
        if (!formats.some(format => format.split(';', 1)[0] === 'text/plain' || TEXT_FORMATS.has(format)))
            return Promise.resolve(null);
        return new Promise(resolve => {
            let done = false;
            const timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, PRIMARY_TIMEOUT_MS, () => {
                done = true;
                resolve(null);
                return GLib.SOURCE_REMOVE;
            });
            St.Clipboard.get_default().get_text(St.ClipboardType.PRIMARY, (_clipboard, text) => {
                if (done)
                    return;
                done = true;
                GLib.Source.remove(timer);
                resolve(text ?? null);
            });
        });
    }

    /** Wait for the app to publish a new primary selection, then read it. */
    async _waitForPrimary(before) {
        for (let waited = 0; waited < PRIMARY_SETTLE_MS && this._primaryGeneration === before;
            waited += PRIMARY_POLL_MS)
            await delay(PRIMARY_POLL_MS);
        return this._primaryGeneration === before ? null : this._readPrimary();
    }

    /** The primary-selection target is still exactly what is selected. */
    async _fallbackStillSelected(session) {
        const primaryText = await this._readPrimary();
        return this._session === session && selectionStillValid({
            target: session.fallback, primaryText, window: global.display.focus_window,
            focusRevision: this._focusRevision,
        });
    }

    async _finishEdit(session) {
        this._stopLevels(session);
        if (session.closedTarget)
            return;
        this._overlay.show(session.window, 'processing', {tint: 'amber'});
        this._chip.show(session.window, 'Rewriting…', {tone: 'edit', persistent: true});
        let result;
        try {
            const [instruction, original, rewritten] = await call(session.owner, 'FinishEdit', '(t)',
                [session.token], 90_000);
            result = {instruction, original, rewritten};
        } catch (error) {
            this._failEdit(session, remoteMessage(error, 'The rewrite didn’t work. Nothing was changed.'), error);
            return;
        }
        if (this._session !== session)
            return;
        console.log(`delphiscribe: rewrite ready ${afterRelease(session.releasedAt, GLib.get_monotonic_time())}`);
        this._ungrab(this._escape);
        this._escape = 0;
        this._overlay.hide();
        this._chip.hide();
        this._openPreview(session, result);
    }

    _openPreview(session, result) {
        session.result = result;
        try {
            this._showPreview(session, result);
        } catch (error) {
            // A preview that fails to build must not leave the edit hanging silently.
            console.error('delphiscribe: preview failed', error);
            this._closePreview();
            this._offerEditCopy(session, 'The preview couldn’t open, so nothing was replaced.');
            this._clear();
        }
    }

    _showPreview(session, result) {
        const preview = new Preview({
            window: session.window,
            original: result.original,
            rewritten: result.rewritten,
            editKey: this._editKey ? keyLabel(this._editKey) : '',
            onAction: action => this._previewAction(session, preview, action),
        });
        this._preview = preview;
        if (!preview.open()) {
            this._closePreview();
            this._offerEditCopy(session, 'The preview couldn’t take the keyboard, so nothing was replaced.');
            this._clear();
        }
    }

    _closePreview() {
        const preview = this._preview;
        this._preview = null;
        preview?.close();
    }

    _previewAction(session, preview, action) {
        if (this._preview !== preview || this._session !== session)
            return;
        switch (action) {
        case 'cancel':
            this._closePreview();
            this._clear();
            break;
        case 'copy':
            this._closePreview();
            this._clear();
            if (!Main.sessionMode.isLocked) {
                copyText(session.result.rewritten.trim());
                this._chip.show(session.window, 'Copied the rewrite', {tone: 'ok', nearCaret: false});
            }
            break;
        case 'retry': {
            this._closePreview();
            this._clear();
            // A click on Try again starts a tapped recording: the next key press stops it.
            const now = GLib.get_monotonic_time() / 1000;
            if (this._edit && this._gesture.press(this._edit, now) === 'start' &&
                this._gesture.release(this._edit, now) === 'latch') {
                this._pressEdit();
                if (this._session)
                    this._session.toggle = true;
                else
                    this._gesture.reset();
            }
            break;
        }
        case 'replace':
            this._replace(session);
            break;
        }
    }

    /**
     * Replace the target with the rewrite, but only after the service confirms
     * the same window, field and text, and then that exactly the target is
     * selected. The app's own undo restores the original.
     */
    async _replace(session) {
        if (session.replacing)
            return;
        session.replacing = true;
        // AT-SPI reports the editor's focused field only after the modal releases
        // the keyboard. Check the window again after every asynchronous read.
        this._closePreview();
        await delay(40);
        const verify = stage => call(session.owner, 'VerifyEdit', '(tts)',
            [session.token, windowId(session.window), stage], 1500).then(([ok]) => ok).catch(() => false);
        if (this._session !== session)
            return;
        if (!this._sameTarget(session)) {
            this._offerEditCopy(session, 'The original window lost focus, so nothing was replaced.');
            this._clear();
            return;
        }
        const revision = session.focusRevision;
        const unchanged = session.fallback
            ? await this._fallbackStillSelected(session)
            : await verify('target');
        if (this._session !== session)
            return;
        if (revision !== session.focusRevision || !this._sameTarget(session)) {
            this._offerEditCopy(session, 'The original window lost focus, so nothing was replaced.');
            this._clear();
            return;
        }
        if (!unchanged) {
            session.replacing = false;
            this._openPreview(session, session.result);
            this._preview?.replaceUnavailable('The text changed after you started editing. Copy the rewrite instead.');
            return;
        }
        const steps = graphemeCount(session.result.original);
        if (session.kind === 'last' && !session.fallback && !this._selectBackwards(steps)) {
            this._offerEditCopy(session, 'The text to replace couldn’t be selected, so nothing was changed.');
            this._clear();
            return;
        }
        let selected = false;
        for (let attempt = 0; attempt < 5 && !selected; attempt++) {
            await delay(attempt ? 80 : 30);
            if (this._session !== session)
                return;
            selected = this._sameTarget(session) &&
                (session.fallback ? await this._fallbackStillSelected(session) : await verify('selected'));
        }
        if (this._session !== session)
            return;
        if (!selected) {
            if (session.kind === 'last' || session.madeSelection)
                this._collapseSelection();
            session.madeSelection = false;
            this._offerEditCopy(session, 'The text to replace couldn’t be selected safely, so nothing was changed.');
            this._clear();
            return;
        }
        session.released = true;
        try {
            await this._insert(session, session.result.rewritten);
        } catch (error) {
            console.error(error);
            this._suppressPaste(session, 'The editor could not accept the rewrite.');
        }
        if (this._session !== session)
            return;
        if (session.recoveryReason) {
            this._offerEditCopy(session, `${session.recoveryReason} The original text is still selected.`);
        } else {
            call(session.owner, 'EditApplied', '(t)', [session.token], 2000).catch(() => {});
            session.madeSelection = false;
            this._recordInsertion(session.window, session.result.rewritten);
            this._chip.show(session.window, '✓ Replaced · Undo Ctrl+Z', {tone: 'ok'});
        }
        this._clear();
    }

    /** Offer the rewrite on the clipboard after a replace that could not be done safely. */
    _offerEditCopy(session, reason) {
        const text = session.result?.rewritten;
        if (!text?.trim())
            return;
        this._copyNotice(session, 'Couldn’t replace text', reason, text, 'Copy rewrite');
    }

    _failEdit(session, message, error) {
        if (this._session !== session)
            return;
        const window = session.window;
        this._clear();
        if (error)
            console.error(error);
        if (!session.closedTarget)
            this._chip.show(window, message, {tone: 'error'});
        else
            Main.notify('DelphiScribe', message);
    }

    _modifiersHeld() {
        const modifiers = Clutter.ModifierType;
        return Boolean(global.get_pointer()[2] & (modifiers.SHIFT_MASK | modifiers.LOCK_MASK |
            modifiers.CONTROL_MASK | modifiers.MOD1_MASK | modifiers.MOD4_MASK | modifiers.MOD5_MASK |
            modifiers.SUPER_MASK | modifiers.META_MASK));
    }

    /** Select `count` characters left of the caret with Shift+Left. */
    _selectBackwards(count) {
        if (count <= 0 || count > 6000 || this._modifiersHeld())
            return false;
        const keyboard = this._virtualKeyboard();
        keyboard.notify_keyval(GLib.get_monotonic_time(), Clutter.KEY_Shift_L, Clutter.KeyState.PRESSED);
        for (let step = 0; step < count; step++) {
            const time = GLib.get_monotonic_time();
            keyboard.notify_keyval(time, Clutter.KEY_Left, Clutter.KeyState.PRESSED);
            keyboard.notify_keyval(time, Clutter.KEY_Left, Clutter.KeyState.RELEASED);
        }
        keyboard.notify_keyval(GLib.get_monotonic_time(), Clutter.KEY_Shift_L, Clutter.KeyState.RELEASED);
        return true;
    }

    /** Put the caret back at the end of a selection that was not replaced. */
    _collapseSelection() {
        if (this._modifiersHeld())
            return;
        const keyboard = this._virtualKeyboard();
        const time = GLib.get_monotonic_time();
        keyboard.notify_keyval(time, Clutter.KEY_Right, Clutter.KeyState.PRESSED);
        keyboard.notify_keyval(time, Clutter.KEY_Right, Clutter.KeyState.RELEASED);
    }

    async _showTip(session) {
        if (!this._editKey || session.closedTarget)
            return;
        const [show] = await call(session.owner, 'InsertionTip', '()', [], 800).catch(() => [false]);
        if (show && this._session === session && !session.closedTarget)
            this._chip.show(session.window, insertedTip(keyLabel(this._editKey)), {tone: 'ok'});
    }

    _pollNext(session) {
        const now = GLib.get_monotonic_time();
        if (session.edit || (!session.toggle && !this._streaming) || session.nextDisabled || session.nextRequest ||
            session.released ||
            !this._sameTarget(session) || session.recoveryReason || now < session.nextPoll)
            return;
        session.nextPoll = now + NEXT_INTERVAL_US;
        session.nextRequest = call(session.owner, 'Next', '(tt)',
            [session.token, windowId(global.display.focus_window)], 1000).then(([text, safe]) => {
            this._enqueue(session, text, safe);
        }).catch(error => {
            session.nextDisabled = true;
            if (!unknownMethod(error) && this._session === session)
                console.error(error);
        }).finally(() => { session.nextRequest = null; });
    }

    _release() {
        const session = this._session;
        if (!session || session.released)
            return;
        session.released = true;
        session.releasedAt = GLib.get_monotonic_time();
        console.log('delphiscribe: key released');
        if (session.token !== null) {
            if (session.edit)
                this._finishEdit(session);
            else
                this._finish(session);
        }
    }

    async _finish(session) {
        this._stopLevels(session);
        if (!session.closedTarget)
            this._overlay.show(session.window, 'processing');
        try {
            await session.nextRequest;
            if (this._session !== session)
                return;
            const [text, safe] = await call(session.owner, 'Finish', '(tt)',
                [session.token, windowId(session.window)]);
            session.returnBy = returnDeadline(GLib.get_monotonic_time());
            console.log(`delphiscribe: Finish returned ${text.length} chars ` +
                `${afterRelease(session.releasedAt, GLib.get_monotonic_time())}`);
            if (!safe)
                this._suppressPaste(session, 'The original field could not accept the dictation.');
            this._enqueue(session, text, safe);
            await session.delivery;
            if (this._session === session) {
                if (session.recoveryReason) {
                    const offered = await this._notifyRecovery(session);
                    if (!offered && this._session === session) {
                        const message = 'Couldn’t retrieve the transcript. Try dictating again.';
                        if (session.closedTarget)
                            Main.notify('DelphiScribe', message);
                        else
                            this._chip.show(session.window, message, {tone: 'error', nearCaret: false});
                    }
                } else if (session.inserted) {
                    this._recordInsertion(session.window, session.inserted);
                    await this._showTip(session);
                }
                await this._updateContextStatus(session);
            }
        } catch (error) {
            this._suppressPaste(session, 'Dictation could not finish.');
            if (!await this._notifyRecovery(session))
                this._fail(session, 'Dictation couldn’t finish.', error);
        } finally {
            if (this._session === session)
                this._clear();
        }
    }

    _enqueue(session, text, safe) {
        if (!text || this._session !== session || session.recoveryReason)
            return;
        session.delivery = session.delivery.then(async () => {
            if (this._session !== session || session.recoveryReason)
                return;
            if (!safe || !await this._waitForTarget(session)) {
                this._suppressPaste(session, 'The original field did not become available.');
                return;
            }
            const wait = PASTE_INTERVAL_US - (GLib.get_monotonic_time() - this._lastPasteTime);
            if (wait > 0)
                await delay(Math.ceil(wait / 1000));
            if (!await this._waitForTarget(session)) {
                this._suppressPaste(session, 'The original field did not become available.');
                return;
            }
            await this._insert(session, text);
        }).catch(error => {
            console.error(error);
            this._suppressPaste(session, 'The editor could not accept the dictation.');
        });
    }

    async _precedingText(session) {
        if (session.pid && !session.contextUnavailable) {
            try {
                const [text, verified] = await call(session.owner, 'PrecedingText', '(u)', [session.pid], 220);
                if (verified)
                    return {text, verified: true};
            } catch (error) {
                if (unknownMethod(error))
                    session.contextUnavailable = true;
            }
        }
        return {text: session.precedingPaste, verified: false};
    }

    _suppressPaste(session, message) {
        if (this._session !== session || session.recoveryReason)
            return;
        session.recoveryReason = message;
    }

    async _notifyRecovery(session) {
        const [transcript] = await call(session.owner, 'SessionTranscript', '(t)', [session.token], 550)
            .catch(() => ['']);
        if (this._session !== session || !transcript.trim())
            return false;
        console.log(`delphiscribe: copy notice offered ${afterRelease(session.releasedAt, GLib.get_monotonic_time())} ` +
            `(${session.recoveryReason})`);
        this._copyNotice(session, 'Couldn’t insert dictation', session.recoveryReason, transcript, 'Copy dictation');
        return true;
    }

    _copyNotice(session, title, reason, text, label) {
        this._recoveryChip.hide();
        this._recoveryNotice?.destroy(MessageTray.NotificationDestroyedReason.REPLACED);
        const copy = () => {
            if (Main.sessionMode.isLocked)
                return false;
            try {
                copyText(text);
                return true;
            } catch (error) {
                console.error(error);
                return false;
            }
        };
        const notify = () => {
            const source = MessageTray.getSystemSource();
            const notification = new MessageTray.Notification({source, title, body: reason, resident: true});
            const activate = () => {
                if (copy())
                    notification.destroy(MessageTray.NotificationDestroyedReason.DISMISSED);
                else if (!Main.sessionMode.isLocked)
                    notification.body = 'Couldn’t copy. Try again.';
            };
            notification.connect('activated', activate);
            notification.addAction(label, activate);
            notification.connect('destroy', () => {
                if (this._recoveryNotice === notification)
                    this._recoveryNotice = null;
            });
            this._recoveryNotice = notification;
            source.addNotification(notification);
        };
        if (session.closedTarget || Main.sessionMode.isLocked) {
            notify();
        } else {
            this._recoveryChip.show(session.window, title, {
                tone: 'error', persistent: true, nearCaret: false, onCopy: copy, onUnavailable: notify,
            });
        }
    }

    async _updateContextStatus(session) {
        const [status] = await call(session.owner, 'TextContextStatus', '(t)', [session.token], 300)
            .catch(() => ['']);
        if (this._session !== session)
            return;
        switch (status) {
        case 'available':
            this._contextStatus.label.text = 'Last dictation read text context';
            this._contextStatus.show();
            break;
        case 'unavailable':
            this._contextStatus.label.text = 'Last field did not share text context';
            this._contextStatus.show();
            break;
        default:
            this._contextStatus.hide();
        }
    }

    _waitForTarget(session) {
        return waitForTarget({
            isLive: () => this._session === session && !session.recoveryReason && !session.closedTarget,
            isReady: () => this._sameTarget(session),
            canResume: () => session.resumeEnabled,
            deadline: () => session.returnBy,
            now: () => GLib.get_monotonic_time(),
            sleep: delay,
            onWaiting: () => {
                session.interrupted = true;
                if (session.released)
                    this._panelStatus.label.text = 'Waiting for the original window';
            },
        });
    }

    _sameTarget(session) {
        return this._session === session && !session.closedTarget && session.window === global.display.focus_window &&
            !Main.sessionMode.isLocked && !Main.overview.visible && Main.modalCount === 0;
    }

    async _canInsert(session) {
        if (!await this._waitForTarget(session))
            return false;
        const revision = session.focusRevision;
        if (session.fallback) {
            const selected = await this._fallbackStillSelected(session);
            return selected && revision === session.focusRevision && this._sameTarget(session);
        }
        if (session.edit) {
            // Exactly the edit target must still be selected in the same field.
            const [selected] = await call(session.owner, 'VerifyEdit', '(tts)',
                [session.token, windowId(session.window), 'selected'], 1500).catch(() => [false]);
            return selected && revision === session.focusRevision && this._sameTarget(session);
        }
        if (session.interrupted) {
            if (!session.resumeEnabled)
                return false;
            try {
                const [verified] = await call(session.owner, 'VerifyOriginalField', '(tt)',
                    [session.token, windowId(session.window)], 350);
                return verified && revision === session.focusRevision && this._sameTarget(session);
            } catch {
                return false;
            }
        }
        if (!session.destinationUnavailable) {
            try {
                const [safe] = await call(session.owner, 'CheckDestination', '(tt)',
                    [session.token, windowId(session.window)], 220);
                if (!safe)
                    return false;
            } catch (error) {
                if (!unknownMethod(error))
                    return false;
                session.destinationUnavailable = true;
            }
        }
        return revision === session.focusRevision && this._sameTarget(session);
    }

    async _insert(session, rawText) {
        // A rewrite replaces a verified selection and keeps its own spacing.
        const preceding = session.edit ? {text: '', verified: true} : await this._precedingText(session);
        if (!await this._waitForTarget(session)) {
            this._suppressPaste(session, 'The original field did not become available.');
            return;
        }
        const text = session.edit ? rawText : fitText(rawText, preceding.text);
        // A virtual key needs a mapping in the active layout. Keep accents and
        // non-Latin text on the paste path so uncommon keysyms are preserved.
        // Line breaks are typed as Shift+Return so chat apps add a line instead of sending.
        const typeable = text.length <= 2000 && /^[\x20-\x7e\n]+$/.test(text);
        const inputFocus = Main.inputMethod.currentFocus;
        if (!session.terminal && typeable && (preceding.verified || inputFocus?.is_focused())) {
            if (!await this._canInsert(session)) {
                this._suppressPaste(session, 'The original field could not be verified.');
                return;
            }
            if ((preceding.verified || inputFocus === Main.inputMethod.currentFocus) && this._typeText(text)) {
                this._didInsert(session, text, 'typed');
                return;
            }
        }

        const clipboard = St.Clipboard.get_default();
        const type = St.ClipboardType.CLIPBOARD;
        const selection = global.display.get_selection();
        const selectionType = Meta.SelectionType.SELECTION_CLIPBOARD;
        const active = this._clipboard?.source.is_active() ? this._clipboard : null;
        const formats = active ? [] : selection.get_mimetypes(selectionType) ?? [];
        const generation = this._clipboardGeneration;
        const plain = formats.every(format => format.split(';', 1)[0] === 'text/plain' || TEXT_FORMATS.has(format));

        // Mutter can restore one MIME via SelectionSourceMemory. A rich clipboard
        // offer keeps its original owner, including when a terminal needs direct input.
        if (!plain && formats.length > 1) {
            if (session.terminal && typeable) {
                if (!await this._canInsert(session)) {
                    this._suppressPaste(session, 'The original field could not be verified.');
                    return;
                }
                if (this._typeText(text)) {
                    this._didInsert(session, text, 'typed');
                    return;
                }
            }
            this._suppressPaste(session, 'The editor could not accept the dictation while preserving the clipboard.');
            return;
        }

        let previous = active?.previous ?? null;
        if (!plain) {
            try {
                previous = await snapshotFormat(selection, selectionType, formats[0]);
            } catch (error) {
                console.error(error);
                this._suppressPaste(session, 'The clipboard could not be preserved.');
                return;
            }
        } else if (formats.length) {
            const value = await new Promise(resolve => clipboard.get_text(type, (_clipboard, value) => resolve(value)));
            if (value === null) {
                this._suppressPaste(session, 'The clipboard could not be preserved.');
                return;
            }
            previous = this._textSource(value);
        }
        if (!await this._canInsert(session)) {
            this._suppressPaste(session, 'The original field could not be verified.');
            return;
        }
        if (generation !== this._clipboardGeneration) {
            this._suppressPaste(session, 'The clipboard changed before insertion.');
            return;
        }
        const source = this._textSource(text);
        selection.set_owner(selectionType, source);
        if (this._clipboard)
            GLib.Source.remove(this._clipboard.timer);
        const transaction = {source, previous, timer: 0};
        transaction.timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 600, () => {
            transaction.timer = 0;
            this._restoreClipboard();
            return GLib.SOURCE_REMOVE;
        });
        this._clipboard = transaction;
        const modifiers = session.terminal
            ? [Clutter.KEY_Control_L, Clutter.KEY_Shift_L]
            : [Clutter.KEY_Control_L];
        const keyboard = this._virtualKeyboard();
        const keys = [...modifiers, Clutter.KEY_v];
        for (const key of keys)
            keyboard.notify_keyval(GLib.get_monotonic_time(), key, Clutter.KeyState.PRESSED);
        for (const key of keys.reverse())
            keyboard.notify_keyval(GLib.get_monotonic_time(), key, Clutter.KeyState.RELEASED);
        this._didInsert(session, text, 'pasted');
    }

    _virtualKeyboard() {
        const backend = global.stage.get_context().get_backend();
        this._keyboard ??= backend.get_default_seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        return this._keyboard;
    }

    _typeText(text) {
        const inputSource = getInputSourceManager().currentSource;
        if (inputSource?.type !== INPUT_SOURCE_TYPE_XKB || inputSource.id !== 'us')
            return false;
        if (this._modifiersHeld())
            return false;
        const keys = [...text].map(char =>
            char === '\n' ? Clutter.KEY_Return : Clutter.unicode_to_keysym(char.codePointAt(0)));
        if (keys.some(key => !key))
            return false;
        const keyboard = this._virtualKeyboard();
        const tap = key => {
            const time = GLib.get_monotonic_time();
            keyboard.notify_keyval(time, key, Clutter.KeyState.PRESSED);
            keyboard.notify_keyval(time, key, Clutter.KeyState.RELEASED);
        };
        for (const key of keys) {
            if (key !== Clutter.KEY_Return) {
                tap(key);
                continue;
            }
            keyboard.notify_keyval(GLib.get_monotonic_time(), Clutter.KEY_Shift_L, Clutter.KeyState.PRESSED);
            tap(key);
            keyboard.notify_keyval(GLib.get_monotonic_time(), Clutter.KEY_Shift_L, Clutter.KeyState.RELEASED);
        }
        return true;
    }

    _textSource(text) {
        return Meta.SelectionSourceMemory.new(TEXT_MIME, new GLib.Bytes(new TextEncoder().encode(text)));
    }

    _didInsert(session, text, method) {
        this._lastPasteTime = GLib.get_monotonic_time();
        console.log(`delphiscribe: ${method} ${text.length} chars ${afterRelease(session.releasedAt, this._lastPasteTime)}`);
        session.precedingPaste = text;
        session.inserted += text;
        if (!session.released && !session.edit && this._sameTarget(session))
            this._overlay.transcript(text);
    }

    _restoreClipboard() {
        const transaction = this._clipboard;
        if (!transaction)
            return;
        this._clipboard = null;
        if (transaction.timer)
            GLib.Source.remove(transaction.timer);
        if (!transaction.source.is_active())
            return;
        const selection = global.display.get_selection();
        const type = Meta.SelectionType.SELECTION_CLIPBOARD;
        if (transaction.previous)
            selection.set_owner(type, transaction.previous);
        else
            selection.unset_owner(type, transaction.source);
    }

    _stopLevels(session) {
        if (session.levelTimer) {
            GLib.Source.remove(session.levelTimer);
            session.levelTimer = 0;
        }
    }

    _cancel() {
        this._closePreview();
        const session = this._session;
        if (!session)
            return;
        this._clear();
        if (session.token !== null)
            call(session.owner, 'Cancel', '(t)', [session.token]).catch(() => {});
    }

    _recordInsertion(window, text) {
        this._lastInsertion = {
            window, text, focusRevision: this._focusRevision, primaryGeneration: this._primaryGeneration,
        };
    }

    _clear() {
        const session = this._session;
        // A selection made for an edit that was not applied goes back to a caret.
        if (session.madeSelection && !session.closedTarget) {
            session.madeSelection = false;
            GLib.timeout_add(GLib.PRIORITY_DEFAULT, 40, () => {
                if (!this._session && global.display.focus_window === session.window && Main.modalCount === 0)
                    this._collapseSelection();
                return GLib.SOURCE_REMOVE;
            });
        }
        this._stopLevels(session);
        session.window.disconnect(session.closed);
        this._session = null;
        this._gesture.reset();
        if (session.edit)
            this._chip.hide();
        this._panelStatus.label.text = this._hold ? 'Ready to dictate' : 'Shortcut unavailable';
        this._ungrab(this._escape);
        this._escape = 0;
        this._overlay.hide();
    }

    _fail(session, message, error) {
        if (this._session !== session)
            return;
        this._clear();
        console.error(error);
        Main.notify('DelphiScribe', message);
    }
}
