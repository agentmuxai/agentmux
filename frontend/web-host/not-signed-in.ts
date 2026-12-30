// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A browser that was never signed in to a server of its own (or whose sign-in has ended) must be told so. Without this
// it showed "Reconnecting to AgentMux" and then "AgentMux couldn't start this window ... Press Restore", which reads as
// a crash and offers a button that cannot help: only `agentmux open`, run in the server's terminal, signs a browser in.

import { FONT, mountRoot, StartupFailureHandled } from "@/app/init/error-display";
import { SESSION_HEADER } from "@/util/sharedconst";

/** Why this browser cannot use the server: it holds no sign-in, or the server no longer accepts the one it holds. */
export type SignInProblem = "none" | "ended";

/** A route that needs a signed-in browser and costs the server nothing: a 401 here means the sign-in is not accepted. */
const PROBE = "/api/bus/agents";

/** How long the server is given to answer: under the five seconds app-init waits for the host API. */
const PROBE_LIMIT_MS = 3000;

/**
 * What is wrong with this browser's sign-in, or `null` when nothing is known to be (including when the server cannot be
 * asked: that is a different failure, and the usual startup recovery handles it). The server is always asked, because a
 * page behind a proxy that adds the key holds no token and is signed in all the same. `token` is the tab's session
 * token, taken from the host API before `window.api` exists: nothing else may start the app until this has answered.
 */
export async function signInProblem(
    token: string | undefined,
    fetchImpl: (input: string, init: RequestInit) => Promise<{ status: number }> = (input, init) => fetch(input, init)
): Promise<SignInProblem | null> {
    // The app's own start waits five seconds for `window.api` (app-init.ts) and caches a failure, and `window.api` is
    // installed only after this answers: a server that is slower than that is not asked any longer.
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), PROBE_LIMIT_MS);
    try {
        const headers: Record<string, string> = token ? { [SESSION_HEADER]: token } : {};
        const resp = await fetchImpl(PROBE, { headers, credentials: "same-origin", signal: ctl.signal });
        if (resp.status !== 401) return null;
        return token ? "ended" : "none";
    } catch {
        return null;
    } finally {
        clearTimeout(timer);
    }
}

const COMMAND = "agentmux open";

/** When this tab signed in, as srv's sign-in page noted it (`local_session_routes.rs` writes the same name). */
const SIGNED_IN_AT = "amx-session-since";

/** How long a sign-in lasts however much it is used (srv's `SESSION_MAX_LIFE`). */
const MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000;

function signedInAt(): number | undefined {
    try {
        return Number(window.sessionStorage.getItem(SIGNED_IN_AT)) || undefined;
    } catch {
        return undefined;
    }
}

/** Why an ended sign-in ended, as far as the tab can tell. A restart of the server is no reason: it keeps them. */
function endedText(since: number | undefined): string {
    if (since !== undefined && Date.now() - since >= MAX_AGE_MS) {
        return "This browser's sign-in has ended: it is over 30 days old. A sign-in also ends after 12 hours without use.";
    }
    return "This browser's sign-in has ended. A sign-in ends after 30 days, after 12 hours without use, or when it is signed out.";
}

/** The words of the card for each problem: what is so, then what to do. */
export function notSignedInText(problem: SignInProblem): { title: string; lead: string } {
    return {
        title: "This browser isn't signed in",
        lead: problem === "ended" ? endedText(signedInAt()) : "AgentMux is running, but this browser hasn't been signed in to it.",
    };
}

/** Show the card in place of the app. It has no Restore button: nothing the page can do signs it in. */
export function showNotSignedIn(problem: SignInProblem): void {
    const { title, lead } = notSignedInText(problem);
    const main = mountRoot();
    const card = document.createElement("div");
    card.setAttribute("role", "alert");
    // Theme tokens, not colour literals (scripts/check-ui-primitives.mjs): the stylesheet is loaded before the host starts.
    card.style.cssText =
        "max-width:560px;margin:14vh auto 0;padding:28px 32px;border-radius:var(--radius-lg);background:var(--modal-bg-color);" +
        `border:1px solid var(--border-color);font-family:${FONT};color:var(--secondary-text-color);line-height:1.5;`;

    const h = document.createElement("h2");
    h.textContent = title;
    h.style.cssText = "margin:0 0 10px;font-size:1.25em;color:var(--warning-color);";

    const p = document.createElement("p");
    p.textContent = lead;
    p.style.cssText = "margin:0 0 14px;";

    const how = document.createElement("p");
    how.style.cssText = "margin:0;";
    const code = document.createElement("code");
    code.textContent = COMMAND;
    code.style.cssText = "padding:1px 6px;border-radius:var(--radius-sm);background:var(--accent-bg);";
    how.append(
        "To sign in, run ",
        code,
        " in a terminal on the machine where AgentMux runs, as the user that started it, and open the address it prints in this browser."
    );

    card.append(h, p, how);
    main.appendChild(card);
}

/** Check this browser's sign-in before the app starts; when it is not one, say so and stop the startup quietly. */
export async function requireSignIn(token: string | undefined): Promise<void> {
    const problem = await signInProblem(token);
    if (problem == null) return;
    showNotSignedIn(problem);
    // `bootstrap` treats this as a failure already handled: no reload loop, no second card.
    throw new StartupFailureHandled(`this browser is not signed in (${problem})`);
}
