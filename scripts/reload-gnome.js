import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import {ExtensionState} from 'resource:///org/gnome/shell/misc/extensionUtils.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

const UUID = 'delphiscribe@delphiscribe.local';

async function loadFresh(directory) {
    // GJS caches modules by URL for the life of the Shell process.
    const staging = Gio.File.new_for_path(GLib.dir_make_tmp('delphiscribe-reload-XXXXXX'));
    const files = ['extension.js', 'overlay.js', 'wave.js', 'timing.js', 'hotkeys.js', 'editing.js', 'fallback.js', 'chip.js'];
    try {
        for (const name of files)
            directory.get_child(name).copy(staging.get_child(name), Gio.FileCopyFlags.NONE, null, null);
        return (await import(staging.get_child('extension.js').get_uri())).default;
    } finally {
        for (const name of files) {
            const file = staging.get_child(name);
            if (file.query_exists(null))
                file.delete(null);
        }
        staging.delete(null);
    }
}

export async function reload() {
    const manager = Main.extensionManager;
    const extension = manager.lookup(UUID);
    if (extension?.state !== ExtensionState.ACTIVE)
        throw new Error('Enable DelphiScribe before reloading it.');

    const [, bytes] = extension.dir.get_child('metadata.json').load_contents(null);
    const metadata = JSON.parse(new TextDecoder().decode(bytes));
    const Fresh = await loadFresh(extension.dir);
    const next = new Fresh({...metadata, dir: extension.dir, path: extension.path});
    const previous = {metadata: extension.metadata, stateObj: extension.stateObj, error: extension.error};

    await manager._callExtensionDisableWithRebase(UUID);
    if (extension.state !== ExtensionState.INACTIVE)
        throw new Error(extension.error || 'Couldn’t stop DelphiScribe.');

    Object.assign(extension, {metadata, stateObj: next, error: ''});
    await manager._callExtensionEnable(UUID);
    if (extension.state === ExtensionState.ACTIVE) {
        Main.notify('DelphiScribe', 'The updated extension is active.');
        return `DelphiScribe v${metadata.version} is active.`;
    }

    const error = extension.error || 'Couldn’t activate the updated extension.';
    try {
        next.disable();
    } catch (cleanupError) {
        console.warn(`${UUID}: ${cleanupError.message}`);
    }
    Object.assign(extension, previous, {state: ExtensionState.INACTIVE});
    await manager._callExtensionEnable(UUID);
    throw new Error(error);
}
