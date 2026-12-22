// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * InAppLoginPanel — the in-app OAuth login UI (spec §3.1's session, rendered):
 * URL + Open/Copy, a paste-code box wired to `setProviderAuth`, a live phase
 * line, and Cancel / "Use terminal instead" actions.
 *
 * Extracted from the launch modal's sign-in panel (spec §3.3 surface 1;
 * both since removed) so the agent pane (§3.3 surface 2) and the
 * Connectors surface (§3.3 surface 3) share one UI instead of
 * hand-rolled copies. Callers pass `authUrl` directly.
 *
 * See docs/specs/SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md.
 */

import { Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import "./InAppLoginPanel.scss";
import { userCodeOf } from "../flows/device-code";
import { AuthorizeStep, LoginActions, PasteStep } from "./InAppLoginPanelParts";
import { LoginKeyEntry } from "./InAppLoginKeyEntry";
import {
    createLoginPaste,
    phaseText,
    type InAppLoginPanelProps,
    type InAppLoginPhase,
} from "./InAppLoginPanelState";

export type { InAppLoginPhase };

export const InAppLoginPanel = (p: InAppLoginPanelProps): JSX.Element => {
    const s = createLoginPaste(p);
    // The provider the person signs in to, never the harness that runs the sign-in.
    const who = () => p.subject?.label ?? p.providerLabel;

    return (
        <div class="in-app-login-waiting">
            <div class="in-app-login-waiting-title">
                {t("inAppLogin.signInTo", { provider: who() })}
            </div>
            <Show when={p.subject}>
                <div class="in-app-login-via">{t("login.viaHarness", { harness: p.subject?.harness ?? "" })}</div>
            </Show>
            <div class="in-app-login-hint">
                {p.subject?.keyOnly ? t("login.keyOnlyHint", { provider: who() }) : phaseText(p.phase, who())}
            </div>
            <Show when={p.subject?.note}>
                <div class="in-app-login-hint">{p.subject?.note}</div>
            </Show>
            {/* reagent P1 on PR #2410: gate on phase too, not just authUrl's
                presence. "Use terminal instead" kills the tier-1 login child
                (cancelCliLogin) and moves phase to "fallback"/"terminal-
                polling" WITHOUT clearing the now-dead authUrl — without this
                gate, the URL/paste box stayed visible for a session that no
                longer exists. Pasting a code at that point would call
                setProviderAuth, whose host handler falls through to the
                non-CLI config-file branch (cli_login_stdin already cleared)
                and silently writes the code as a plain auth_token while
                showing "Code sent…", misleading the user while the real
                login runs in the separately-opened terminal instead. */}
            <Show
                when={
                    !p.subject?.keyOnly && (p.phase === "starting" || p.phase === "waiting-authorize")
                        ? p.authUrl
                        : undefined
                }
            >
                {(url) => (
                    <>
                        <AuthorizeStep url={url} solo={p.pasteCode === false || !!userCodeOf(url())} />
                        <Show when={p.pasteCode !== false && !userCodeOf(url())}>
                            <PasteStep s={s} />
                        </Show>
                    </>
                )}
            </Show>
            <Show when={p.subject && p.keyEntry && (p.phase === "starting" || p.phase === "waiting-authorize")}>
                <LoginKeyEntry subject={p.subject!} {...p.keyEntry!} />
            </Show>
            <LoginActions p={p} />
        </div>
    );
};
