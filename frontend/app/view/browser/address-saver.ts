// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { pageOrigin } from "./bypass";

/** A page can move its address many times a second, and each save is a write to srv. */
const SAVE_GAP_MS = 1000;

/**
 * Saves a pane's page address. A move to another site is saved at once, as is the first move after a quiet gap; moves
 * within a site are saved at most once a gap, the last one included. A write that fails does not count as saved.
 */
export function createAddressSaver(write: (url: string) => Promise<unknown>) {
    let saved: string | undefined;
    let site: string | undefined;
    let held: string | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const forget = () => {
        clearTimeout(timer);
        timer = undefined;
        held = undefined;
    };
    const send = (url: string) => {
        saved = url;
        site = pageOrigin(url);
        write(url).catch(() => {
            if (saved === url) saved = undefined;
        });
    };
    const put = (url: string) => {
        forget();
        if (url === saved) return;
        send(url);
        timer = setTimeout(() => {
            timer = undefined;
            if (held !== undefined) put(held);
        }, SAVE_GAP_MS);
    };

    return {
        /** The page is at `url`. */
        save(url: string): void {
            if (timer === undefined || !site || pageOrigin(url) !== site) put(url);
            else held = url;
        },
        /** The person asked for `url`: saved at once, and a held older address does not follow it. */
        saveNow(url: string): void {
            forget();
            send(url);
        },
        /** Save what is held, now: the pane is closing or going to sleep. */
        flush(): void {
            if (held !== undefined) put(held);
        },
        /** Drop what is held: the pane is another model's now. */
        drop: forget,
    };
}
