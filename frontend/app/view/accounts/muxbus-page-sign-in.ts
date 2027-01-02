// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The AgentMux account sign-in as a page runs it: the server hands the sign-in page's address back (`muxbus.login.begin`), the
 * page opens it where the person is, and watches `muxbus.status` for the end. A browser signed in to a Headless server may be
 * on another computer, so there the sign-in page shows a code, which the person pastes back (`muxbus.login.code`); on this
 * computer the browser comes back to the server by itself. A desktop's `muxbus.login` has the server open the page.
 */

import { isLinux } from "@/util/platformutil";

/** How long the page waits for the person: the server's own limit on a sign-in, and a little more. */
export const SIGN_IN_WAIT_MS = 5 * 60_000 + 15_000;
const POLL_MS = 1500;

/** Whether this page is a browser signed in to a Headless server, which signs in through the page rather than a window of its own. */
export function signsInThroughThePage(): boolean {
    // Read from the window as it is, without `getApi()`, which complains when the host bridge is not there yet.
    return typeof (window as { api?: { signOutThisBrowser?: unknown } }).api?.signOutThisBrowser === "function";
}

/**
 * Whether the sign-in runs through the page's own steps (the server hands the address back and the page opens it). A browser
 * signed in to a Headless server must. A Linux desktop does too: the server's own browser open cannot say how it ended, and on
 * a desktop without a working launcher the person was left waiting for a page that never came; the page opens the link through
 * the host (which reports a failure) and shows the address with the reason when it did not open.
 */
export function signsInThroughTheAddress(): boolean {
    return signsInThroughThePage() || isLinux();
}

/** What the page does to the server and the browser, so the flow is tested without either. */
export interface PageSignIn {
    /** `muxbus.login.begin`: the sign-in page's address, or why it could not start. */
    begin(): Promise<{ url: string; error?: string }>;
    /** `muxbus.status`, as far as the flow reads it. */
    status(): Promise<{ connected: boolean; loginState: string; loginError?: string }>;
    /** Open the address (a new tab, or the system browser); false when it did not open. */
    open(url: string): boolean | Promise<boolean>;
    sleep(ms: number): Promise<void>;
    now(): number;
}

export type PageSignInEnd =
    | { kind: "signed-in" }
    | { kind: "failed"; error: string }
    /** The person (or another page) ended it: not a failure. */
    | { kind: "cancelled" }
    | { kind: "timeout" };

/**
 * Start the sign-in, open its page, and wait until the server says how it ended. `onAddress` hears the address first, so the
 * panel can show it as a link when the browser did not open it itself (a blocked pop-up).
 */
export async function signInThroughThePage(steps: PageSignIn, onAddress: (url: string, opened: boolean) => void): Promise<PageSignInEnd> {
    const begun = await steps.begin();
    if (begun.error || !begun.url) {
        return { kind: "failed", error: begun.error ?? "The sign-in page could not be started." };
    }
    onAddress(begun.url, await steps.open(begun.url));
    const until = steps.now() + SIGN_IN_WAIT_MS;
    while (steps.now() < until) {
        await steps.sleep(POLL_MS);
        let status;
        try {
            status = await steps.status();
        } catch {
            // The server restarting or the connection blinking is not the end of the sign-in: look again.
            continue;
        }
        if (status.loginState === "failed") {
            return { kind: "failed", error: status.loginError ?? "The sign-in did not complete." };
        }
        if (status.loginState === "idle") {
            return status.connected ? { kind: "signed-in" } : { kind: "cancelled" };
        }
    }
    return { kind: "timeout" };
}
