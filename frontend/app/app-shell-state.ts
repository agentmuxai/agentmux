// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the app shell renders, given whether the client and window records are
 * present and whether they have ever both been present in this page.
 *
 * - `app` — both present: render the workspace.
 * - `invalid` — never loaded: a genuine startup failure, show the error.
 * - `unloading` — loaded once, now gone: the window's record was deleted out
 *   from under a live page (closing the main window deletes it before the host
 *   closes the window; an API `CloseWindow` does the same). Not an error —
 *   render the bare background until the window goes away. App keeps the page
 *   there briefly so a deletion that leaves it alive can offer a reload.
 *
 * `client == null` alone cannot tell "never loaded" from "already unloaded";
 * the latch can. See SPEC_SHUTDOWN_INVALID_CONFIGURATION_FLASH_2026_09_22 §9.
 */
type AppShellState = "app" | "unloading" | "invalid";

export function appShellState(clientPresent: boolean, windowPresent: boolean, loadedOnce: boolean): AppShellState {
    if (clientPresent && windowPresent) {
        return "app";
    }
    return loadedOnce ? "unloading" : "invalid";
}

export const UNLOADING_OFFER_DELAY_MS = 5000;

/** Arm the delayed offer for a live page whose window record disappeared. */
export function armUnloadingOffer(
    stillUnloading: () => boolean,
    pageVisible: () => boolean,
    show: (visible: boolean) => void,
    visibilityTarget: Pick<EventTarget, "addEventListener" | "removeEventListener"> | undefined =
        typeof document === "undefined" ? undefined : document
): () => void {
    show(false);
    let timer: ReturnType<typeof setTimeout> | undefined;
    let offered = false;

    const clearOfferTimer = () => {
        if (timer !== undefined) {
            clearTimeout(timer);
            timer = undefined;
        }
    };
    const scheduleOffer = () => {
        clearOfferTimer();
        if (!stillUnloading() || !pageVisible() || offered) return;
        timer = setTimeout(() => {
            timer = undefined;
            if (stillUnloading() && pageVisible()) {
                offered = true;
                show(true);
            }
        }, UNLOADING_OFFER_DELAY_MS);
    };
    const onVisibilityChange = () => {
        if (pageVisible()) scheduleOffer();
        else clearOfferTimer();
    };

    visibilityTarget?.addEventListener("visibilitychange", onVisibilityChange);
    scheduleOffer();

    return () => {
        clearOfferTimer();
        visibilityTarget?.removeEventListener("visibilitychange", onVisibilityChange);
        show(false);
    };
}
