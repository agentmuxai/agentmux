// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A page can move its address many times a second, and each save is a write to srv. */
const SAVE_GAP_MS = 1000;

/** Saves a pane's page address: at once, then at most once a gap while it keeps changing, the last one included. */
export function createAddressSaver(write: (url: string) => void) {
    let saved: string | undefined;
    let held: string | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const forget = () => {
        clearTimeout(timer);
        timer = undefined;
        held = undefined;
    };
    const put = (url: string) => {
        forget();
        if (url === saved) return;
        saved = url;
        write(url);
        timer = setTimeout(() => {
            timer = undefined;
            if (held !== undefined) put(held);
        }, SAVE_GAP_MS);
    };

    return {
        /** The page is at `url`. */
        save(url: string): void {
            if (timer === undefined) put(url);
            else held = url;
        },
        /** `url` was saved by another path: a held older address must not follow it. */
        wrote(url: string): void {
            forget();
            saved = url;
        },
        /** Save what is held, now: the pane is closing or going to sleep. */
        flush(): void {
            if (held !== undefined) put(held);
        },
        /** Drop what is held: the pane is another model's now. */
        drop: forget,
    };
}
