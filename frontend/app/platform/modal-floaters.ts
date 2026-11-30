// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A tab- or window-level modal must never sit under a floating pane that is set to stay on top. The host puts those
// floaters under the window while the modal is open and back on top when it closes; this tells it when. "Always on top"
// holds against everything else. A pane-level modal is inside its pane and does not count.

import { getApi } from "@/util/app-api";
import { hostHas } from "@/util/host-caps";
import { isWindows } from "@/util/platformutil";

let open = 0;
let label: Promise<string> | undefined;

function windowLabel(): Promise<string> {
    // A lookup that failed is not kept: the next report asks again.
    label ??= getApi()
        .getWindowLabel()
        .catch((e) => {
            label = undefined;
            throw e;
        });
    return label;
}

function report(on: boolean): void {
    // Only where a floater can be set to stay on top (the tack is Windows-only).
    if (!hostHas("floatingAlwaysOnTop") || !isWindows()) return;
    void windowLabel()
        .then((l) => getApi().windows.setModalOpen(l, on))
        .catch(console.error);
}

/** A tab- or window-level modal opened: the host hears about the first one in this window. Returns what to call when it closes. */
export function holdFloatersBelowModal(): () => void {
    if (open++ === 0) report(true);
    let released = false;
    return () => {
        if (released) return;
        released = true;
        if (--open === 0) report(false);
    };
}
