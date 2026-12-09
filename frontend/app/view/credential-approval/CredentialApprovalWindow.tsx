// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CredentialApprovalWindow — the entire content of the credential-
 * approval subwindow opened by `credential_broker::open_approval_window`
 * (host, agentmux-cef) via `open_subwindow(initial_view="credential-approval")`.
 *
 * Deliberately NOT a `<Modal>` / `<ModalLayer>` panel like
 * `BrowserAuthModalPanel` — this is the sole content of a genuinely
 * separate top-level CEF window/DOM. That's load-bearing, not cosmetic:
 * AgentMux's `UIQuery`/`UIClick` MCP tools resolve reachable elements via
 * `__amq_allowed_for()` (agentmux-cef's browser_api/scripts/query.js),
 * which treats anything outside a `[data-blockid]` pane subtree as
 * "shared chrome" reachable by ANY agent. A `<Modal>` rendered in the
 * main window would put the Approve button in that shared-chrome bucket
 * — clickable by an agent other than the one whose credential is being
 * approved, not just the intended human. This component must never
 * render inside the normal pane/block tree and must never stamp a
 * `data-blockid` attribute anywhere in its own DOM.
 *
 * See docs/status/majestic-painting-minsky plan, "Why this shape."
 */

import { createSignal, onCleanup, onMount, type JSX } from "solid-js";
import { getApi } from "@/util/app-api";
import { Button as UiButton } from "@/app/element/ui";
import { Button } from "@/element/button";

import { approvalWords } from "./credential-approval-words";

import "./credential-approval-window.scss";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

type ApprovalMeta = {
    approvalId: string;
    origin: string;
    realm: string;
    isProxy: boolean;
    maskedUsername: string;
    /** The login that names no realm yet is answering the first prompt it meets: Allow once or Deny, never Always. */
    firstUse: boolean;
};

function parseMeta(): ApprovalMeta | null {
    const raw = new URLSearchParams(window.location.search).get("initialMeta");
    if (!raw) return null;
    try {
        const parsed = JSON.parse(raw);
        if (typeof parsed?.approval_id !== "string" || !parsed.approval_id) return null;
        return {
            approvalId: parsed.approval_id,
            origin: typeof parsed.origin === "string" ? parsed.origin : "",
            realm: typeof parsed.realm === "string" ? parsed.realm : "",
            isProxy: Boolean(parsed.is_proxy),
            maskedUsername: typeof parsed.masked_username === "string" ? parsed.masked_username : "",
            firstUse: parsed.first_use === true,
        };
    } catch {
        return null;
    }
}

export const CredentialApprovalWindow = (): JSX.Element => {
    const meta = parseMeta();
    const [busy, setBusy] = createSignal(false);
    const [decided, setDecided] = createSignal(false);

    const decide = (approve: boolean) => {
        if (!meta || busy() || decided()) return;
        setBusy(true);
        void getApi()
            .approvals.decideCredential(meta.approvalId, approve)
            .catch(() => { /* host-side failure already falls through to the normal prompt */ })
            .finally(() => {
                // The host closes this window itself once the decision
                // resolves (approve or deny) — see the
                // `credential_approval_decide` IPC handler in agentmux-cef.
                // Disabling the buttons here just prevents a double-decide
                // in the brief window before that close arrives.
                setDecided(true);
                setBusy(false);
            });
    };

    onMount(() => {
        const onKeyDown = (e: KeyboardEvent) => {
            if (e.key === "Escape") {
                e.preventDefault();
                decide(false);
            } else if (e.key === "Enter") {
                e.preventDefault();
                decide(true);
            }
        };
        window.addEventListener("keydown", onKeyDown);
        onCleanup(() => window.removeEventListener("keydown", onKeyDown));
    });

    if (!meta) {
        // Malformed/missing initialMeta — shouldn't happen (the host only
        // ever opens this window with a well-formed payload), but a saved
        // human can't act on nothing. No approval_id means no way to
        // decide anything; the CEF AuthCallback(s) waiting on this window
        // will resolve via TTL fall-through instead.
        return (
            <div class="credential-approval-window credential-approval-window-error">
                <p>
                    {t("credentialApproval.missingRequest")}
                </p>
            </div>
        );
    }

    const words = approvalWords(meta);
    return (
        <div class="credential-approval-window">
            <header class="credential-approval-header">
                <h2>{words.title}</h2>
                <p class="credential-approval-origin">
                    <strong>{words.origin || t("credentialApproval.thisSite")}</strong>
                </p>
                {words.realm ? (
                    <p class="credential-approval-realm">
                        <Rich k="credentialApproval.says" params={{ realm: words.realm }} />
                    </p>
                ) : null}
            </header>
            <div class="credential-approval-body">
                <p>{words.body}</p>
                {words.note ? <p>{words.note}</p> : null}
            </div>
            <footer class="credential-approval-footer">
                <Button onClick={() => decide(false)} disabled={busy() || decided()}>
                    {words.deny}
                </Button>
                <UiButton onClick={() => decide(true)} tone="attention" disabled={busy() || decided()}>
                    {words.allow}
                </UiButton>
            </footer>
        </div>
    );
};

CredentialApprovalWindow.displayName = "CredentialApprovalWindow";
