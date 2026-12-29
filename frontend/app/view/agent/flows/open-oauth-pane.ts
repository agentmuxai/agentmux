// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Open a provider login / OAuth URL for an agent re-auth.
 *
 * The system's default browser is the primary target: it already carries the
 * user's existing session/cookies for most providers, so OAuth there is far
 * more likely to auto-complete than in a fresh, cookie-less in-app pane
 * (retro-agent-login-browser-2026-07-18 — the in-app pane was also fighting a
 * separate rendering issue, but reusing the logged-in system browser is the
 * better outcome either way). If the system browser can't be opened, we fall
 * back to an in-app **browser pane** (`createBlock({ meta: { view: "browser",
 * url } })`), which splits the current tab and renders a real CEF browser. The
 * AuthUrlBox above the composer stays visible as a URL backup in both cases.
 *
 * In sign-in test mode (test-mode-login.ts), a login that names its agent opens in a browser pane that agent owns instead,
 * and only falls back to the above if srv will not open it.
 *
 * Never throws: login UX must degrade gracefully, never crash the launch flow.
 */

import { createBlock } from "@/app/store/block-layout-actions";
import { getApi } from "@/util/app-api";
import { navigateLoginWindow } from "./login-window";
import { openInAgentPane, signInTestMode } from "./test-mode-login";

export type OAuthOpenResult = "pane" | "external" | "failed";

export async function openOAuthBrowserPane(url: string, agentId?: string): Promise<OAuthOpenResult> {
    if (agentId && signInTestMode()) {
        try {
            await openInAgentPane(agentId, url);
            return "pane";
        } catch {
            // srv refused (a pane could not be made): open it the usual way below.
        }
    }
    // A browser host's window, opened at the click that started this login
    // (login-window.ts): the only kind a browser doesn't block by now.
    if (await navigateLoginWindow(url)) return "external";
    try {
        // Awaited (unlike getApi().openExternal's fire-and-forget form) so a
        // real failure — no default browser handler, disallowed scheme, spawn
        // error — falls through to the in-app pane instead of silently
        // reporting "external" with nothing having opened.
        await getApi().openExternalChecked(url);
        return "external";
    } catch {
        try {
            await createBlock({ meta: { view: "browser", url } });
            return "pane";
        } catch {
            return "failed";
        }
    }
}
