// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The open and save dialogs a widget's `am.files` calls reach (`widget-bridge.ts` checks the calls). */

import { getApi } from "@/util/app-api";
import { hostHas } from "@/util/host-caps";
import { BridgeError, ERR } from "./widget-bridge";

/**
 * The open dialog, as a file input in the app's own document: it works in a
 * browser as in the desktop app. A dialog opens only on a user's click; a
 * click in the widget's frame counts for the app too.
 */
export function pickFiles(accept: string[], multiple: boolean): Promise<File[] | null> {
    if (navigator.userActivation && !navigator.userActivation.isActive) {
        return Promise.reject(new BridgeError(ERR.UNAVAILABLE, "files.pick opens a dialog only from a click"));
    }
    return new Promise((resolve) => {
        const input = document.createElement("input");
        input.type = "file";
        input.multiple = multiple;
        if (accept.length) input.accept = accept.join(",");
        input.style.display = "none";
        const done = (files: File[] | null) => {
            input.remove();
            resolve(files);
        };
        input.addEventListener("change", () => done(input.files ? [...input.files] : []));
        input.addEventListener("cancel", () => done(null));
        document.body.appendChild(input);
        input.click();
    });
}

/**
 * Saves a file where the user chooses. Like the open dialog, only on a user's click.
 *
 * The desktop app asks with its own Save dialog and writes the file once. The page's `showSaveFilePicker` asks for lasting
 * access to the file, so Chromium titles it "Warning: this site can see edits you make".
 *
 * In AgentMux Web there is no host to ask. `showSaveFilePicker` stays there, with the title the browser gives it: it is
 * the only way a page learns that the user cancelled or that the file couldn't be written. A browser without it (Firefox,
 * Safari) downloads the file, and the answer is always true.
 */
export async function saveFile(name: string, type: string, data: Uint8Array): Promise<boolean> {
    if (navigator.userActivation && !navigator.userActivation.isActive) {
        throw new BridgeError(ERR.UNAVAILABLE, "files.save opens a dialog only from a click");
    }
    const hostSave = hostHas("nativeDialogs") ? getApi()?.saveFile : undefined;
    if (hostSave) {
        try {
            return await hostSave(name, data);
        } catch (e) {
            throw new BridgeError(ERR.INTERNAL, e instanceof Error ? e.message : String(e));
        }
    }
    const picker = (window as { showSaveFilePicker?: (o: { suggestedName: string }) => Promise<FileSystemFileHandle> }).showSaveFilePicker;
    if (picker) {
        try {
            const handle = await picker({ suggestedName: name });
            const writable = await handle.createWritable();
            await writable.write(data as BlobPart);
            await writable.close();
            return true;
        } catch (e) {
            if (e instanceof DOMException && e.name === "AbortError") return false;
            throw new BridgeError(ERR.INTERNAL, e instanceof Error ? e.message : String(e));
        }
    }
    const url = URL.createObjectURL(new Blob([data as BlobPart], type ? { type } : {}));
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    return true;
}
