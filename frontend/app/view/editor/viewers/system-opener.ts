// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { OpenWithSystem } from "./viewer-bar";

/** The open with the system's app of the file `path` names now, through `open`. A yes to "Run this file?" is for the
 *  file that was asked about: after stepping to another, nothing runs. */
export function systemOpener(path: () => string, open: (path: string, runConfirmed: boolean) => Promise<boolean>): OpenWithSystem {
    let askedAbout = "";
    const asking = () => void (askedAbout = path());
    return Object.assign(
        (runConfirmed?: boolean) => {
            if (runConfirmed === true && path() !== askedAbout) return;
            asking();
            return open(askedAbout, runConfirmed === true);
        },
        { asking }
    );
}
