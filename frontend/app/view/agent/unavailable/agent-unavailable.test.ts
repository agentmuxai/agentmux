// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { ROUTE_CREDITS_TITLE } from "@/app/store/agent-unavailable";
import {
    UNAVAILABLE_DISMISSED_META_KEY,
    exactResetLabel,
    contentWidth,
    isAbsorbedFailure,
    isBlockingKind,
    isDismissed,
    money,
    layoutZoom,
    panelTier,
    rejectedKeyOf,
    resolveUnavailable,
    splitActions,
    windowWords,
    codeLineOf,
    type UnavailableFacts,
} from "./agent-unavailable";

const NOW = 1_700_000_000_000; // 2023-11-14T22:13:20Z

function facts(over: Partial<UnavailableFacts> = {}): UnavailableFacts {
    return {
        now: NOW,
        provider: "Claude",
        failure: null,
        verdict: null,
        runtime: null,
        account: { linked: true, label: "Work", status: "valid" },
        signedOut: false,
        candidates: [],
        bindCandidates: [],
        canAddAccount: true,
        spend: null,
        api: { offline: false, degraded: false, retrying: false },
        accountRemoved: [],
        moved: null,
        waiting: 0,
        disconnected: false,
        signInFlowRunning: false,
        dismissed: null,
        containerOrHeadless: false,
        ...over,
    };
}

const quotaFailure = (over: Record<string, unknown> = {}) => ({
    code: "usage_limit" as const,
    title: "Usage limit reached",
    turnAttempted: true,
    at: NOW - 60_000,
    resetsAtMs: NOW + 2 * 86_400_000,
    limitWindow: "seven_day",
    ...over,
});

describe("resolveUnavailable: precedence", () => {
    it("a pane waiting for the keyring says that, whatever a start could not check meanwhile", () => {
        const d = resolveUnavailable(facts({ keyringLocked: true, runtime: { state: "signed_out" }, failure: quotaFailure(), verdict: "active" }));
        expect(d?.kind).toBe("keyring_locked");
        expect(d?.primary).toBe("unlock_keyring");
        expect(d?.dismissible).toBe(false);
    });

    it("a start that srv refuses while a message waits wins over everything", () => {
        const d = resolveUnavailable(
            facts({
                runtime: { blocked: "over its plan limit", desired: "stopped" },
                waiting: 3,
                failure: quotaFailure(),
                verdict: "active",
            })
        );
        expect(d?.kind).toBe("cant_start");
        expect(d?.title).toBe("Can't start yet");
        expect(d?.sentence).toBe("over its plan limit.");
        expect(d?.primary).toBe("try_again");
        expect(d?.secondaries).toEqual(["open_my_agents", "details"]);
        expect(d?.dismissible).toBe(false);
    });

    it("stopped wins over a quota failure", () => {
        const d = resolveUnavailable(
            facts({ runtime: { desired: "stopped" }, failure: quotaFailure(), verdict: "active" })
        );
        expect(d?.kind).toBe("stopped");
        expect(d?.primary).toBe("start");
        expect(d?.dismissible).toBe(false);
    });

    // The panel hides the failure row, and "Stopped" with Start is no answer: the agent runs in another pane.
    it("stopped gives way to the notice that the agent is open in another pane", () => {
        const failure = { code: "open_in_other_pane" as const, title: "Open in another pane", turnAttempted: true, at: NOW };
        expect(resolveUnavailable(facts({ runtime: { desired: "stopped" }, failure, verdict: "active" }))).toBeNull();
        expect(resolveUnavailable(facts({ runtime: { desired: "stopped" }, verdict: null }))?.kind).toBe("stopped");
    });

    it("a healed failure is no state at all", () => {
        expect(resolveUnavailable(facts({ failure: quotaFailure(), verdict: "healed" }))).toBeNull();
        expect(resolveUnavailable(facts({ failure: { code: "auth", turnAttempted: true, at: NOW }, verdict: "healed" }))).toBeNull();
    });

    it("a reset that has passed heals the quota state", () => {
        const d = resolveUnavailable(
            facts({ failure: quotaFailure({ resetsAtMs: NOW - 1 }), verdict: "active", runtime: null })
        );
        expect(d).toBeNull();
    });

    it("route credits outrank the plan's quota, and the refused route outranks neither", () => {
        const credits = resolveUnavailable(
            facts({
                failure: quotaFailure({ title: ROUTE_CREDITS_TITLE, resetsAtMs: undefined }),
                verdict: "active",
            })
        );
        expect(credits?.kind).toBe("route_credits");
        expect(credits?.primary).toBe("open_accounts");

        const refused = resolveUnavailable(
            facts({ failure: { code: "route_refused", turnAttempted: true, at: NOW }, verdict: "active" })
        );
        expect(refused?.kind).toBe("route_refused");
        expect(refused?.title).toBe("The model route refused the request");
    });

    it("a saved route that can't be used says to pick a model, not to check a key: no route was asked", () => {
        const detail =
            "model route can't be used: its saved route can't be read. Pick a model for the agent again; it is not started on your own account instead. This agent runs on a model route, so there is no sign-in to fix: change its model, or send the message again once the route allows it.";
        const gated = resolveUnavailable(facts({ failure: { code: "route_refused", detail, turnAttempted: true, at: NOW }, verdict: "active" }));
        expect(gated?.title).toBe("This agent's saved model can't be used");
        expect(gated?.sentence).toBe("Pick a model for this agent again.");
        expect([gated?.primary, ...(gated?.secondaries ?? [])]).not.toContain("open_accounts");
        expect(gated?.rawDetail).not.toContain("once the route allows it");
    });

    it("an account the provider refuses is its own state: the fix is the admin's or another account, never a sign-in", () => {
        const noLicense = resolveUnavailable(
            facts({
                failure: { code: "account_refused", title: "No Antigravity license for this account", turnAttempted: true, at: NOW, detail: "ask the admin" },
                verdict: "active",
                canAddAccount: true,
            })
        );
        expect(noLicense?.kind).toBe("account_refused");
        expect(noLicense?.title).toBe("No Antigravity license");
        expect(noLicense?.sentence).toContain("Gemini Enterprise license");
        expect(noLicense?.primary).toBe("add_account");
        expect(noLicense?.primary).not.toBe("sign_in_again");
        expect(noLicense?.secondaries).not.toContain("sign_in_again");

        const notEligible = resolveUnavailable(
            facts({ failure: { code: "account_refused", title: "This account is not eligible for Antigravity", turnAttempted: true, at: NOW }, verdict: "active", canAddAccount: false })
        );
        expect(notEligible?.title).toBe("Account not eligible");
        expect(notEligible?.primary).toBe("open_accounts");
    });

    it("an account cause is one of no account, expired, or signed out", () => {
        const auth = { code: "auth" as const, turnAttempted: true, at: NOW };
        // A real turn's 401 is a refused sign-in, whether or not an identity account is linked.
        expect(resolveUnavailable(facts({ failure: auth, verdict: "active", account: { linked: false } }))?.kind).toBe(
            "signed_out"
        );
        expect(
            resolveUnavailable(
                facts({
                    failure: auth,
                    verdict: "active",
                    account: { linked: true, label: "Work", status: "needs_reauth" },
                })
            )?.kind
        ).toBe("sign_in_expired");
        expect(
            resolveUnavailable(
                facts({ failure: auth, verdict: "active", account: { linked: true, label: "Work", status: "valid" } })
            )?.kind
        ).toBe("signed_out");
        // The pre-launch "not signed in" record (no turn attempted) is "no account yet" when none is linked.
        const notStarted = { code: "auth" as const, turnAttempted: false, at: NOW };
        const none = resolveUnavailable(facts({ failure: notStarted, verdict: "active", account: { linked: false } }));
        expect(none?.kind).toBe("no_account");
    });

    it("never says no account is linked while one is (a pane that has not started a turn)", () => {
        const d = resolveUnavailable(
            facts({
                failure: { code: "auth", turnAttempted: false, at: NOW },
                verdict: "active",
                account: { linked: true, label: "Work", status: "valid" },
            })
        )!;
        expect(d.kind).toBe("signed_out");
        // No provider refused anything yet, so the row does not say one did.
        expect(d.sentence).toBe("This agent's Claude account isn't signed in, so it can't take a turn. Sign in again.");
        expect(d.detail).not.toContain("refused");
    });

    it("an agent with no sign-in to use is not told one was refused", () => {
        const failure = { code: "auth" as const, title: "Not signed in", turnAttempted: true, at: NOW };
        const unlinked = resolveUnavailable(facts({ failure, verdict: "active", account: { linked: false } }));
        expect(unlinked?.kind).toBe("no_account");
        const linked = resolveUnavailable(facts({ failure, verdict: "active" }))!;
        expect(linked.kind).toBe("signed_out");
        expect(linked.sentence).toBe("This agent's Claude account isn't signed in, so it can't take a turn. Sign in again.");
        expect(linked.detail).toBe("The account this agent uses isn't signed in. Sign in again, or use another signed-in account.");
        expect(linked.detail).not.toContain("refused");
    });

    it("no account -> noAccount: pane shows title, sentence and detail for an unlinked agent", () => {
        const failure = { code: "auth" as const, title: "No account linked", turnAttempted: true, at: NOW };
        const d = resolveUnavailable(facts({ failure, verdict: "active", account: { linked: false } }))!;
        expect(d.kind).toBe("no_account");
        expect(d.title).toBe("No account linked");
        expect(d.sentence).toBe("This agent has no Claude account yet, so it can't take a turn. Sign in to give it one.");
        expect(d.detail).toBe("Sign in to this agent's provider to give it an account. A new account is added in Connectors, on Accounts; an existing one can be used from the panel.");
        expect(d.detail).not.toContain("refused");
    });

    it("No account linked record with an account linked gives signed_out, notSignedIn sentence, and no refused", () => {
        const failure = { code: "auth" as const, title: "No account linked", turnAttempted: true, at: NOW };
        const linked = resolveUnavailable(facts({ failure, verdict: "active", account: { linked: true, label: "Work", status: "valid" } }))!;
        expect(linked.kind).toBe("signed_out");
        expect(linked.sentence).toBe("This agent's Claude account isn't signed in, so it can't take a turn. Sign in again.");
        expect(linked.detail).toBe("The account this agent uses isn't signed in. Sign in again, or use another signed-in account.");
        expect(linked.detail).not.toContain("refused");
    });

    it("a refused sign-in -> today's signedOut words", () => {
        const failure = { code: "auth" as const, title: "Not authenticated", turnAttempted: true, at: NOW };
        const d = resolveUnavailable(facts({ failure, verdict: "active" }))!;
        expect(d.kind).toBe("signed_out");
        expect(d.title).toBe("Signed out");
        expect(d.sentence).toBe("The provider refused this agent's sign-in, so it can't take a turn until you sign in again.");
        expect(d.detail).toBe("The provider refused the sign-in this agent was using. Sign in again, or use another signed-in account.");
        expect(d.detail).toContain("refused");
    });

    it("srv's signed_out with no failure record still answers", () => {
        const d = resolveUnavailable(facts({ runtime: { state: "signed_out" } }));
        expect(d?.kind).toBe("signed_out");
        const unlinked = resolveUnavailable(facts({ runtime: { state: "signed_out" }, account: { linked: false } }));
        expect(unlinked?.kind).toBe("no_account");
    });

    it("srv's limited with no failure record answers as quota, with no window known", () => {
        const d = resolveUnavailable(facts({ runtime: { state: "limited", resetsAt: NOW + 3_600_000 } }));
        expect(d?.kind).toBe("out_of_quota");
        expect(d?.sentence).toContain("quota limit");
        expect(d?.resetAtMs).toBe(NOW + 3_600_000);
        expect(d?.codeLine).toBe(`usage_limit · reset ${new Date(NOW + 3_600_000).toISOString()}`);
    });

    it("spend, the API, a removed account and a move come in that order", () => {
        const spend = resolveUnavailable(
            facts({ spend: { at: NOW, scope: "agent", spent: 12.5, cap: 50 }, api: { offline: true, degraded: false, retrying: false } })
        );
        expect(spend?.kind).toBe("spend_cap");
        const api = resolveUnavailable(facts({ api: { offline: true, degraded: false, retrying: false } }));
        expect(api?.kind).toBe("api_offline");
        const removed = resolveUnavailable(facts({ accountRemoved: ["claude"] }));
        expect(removed?.kind).toBe("account_removed");
        const moved = resolveUnavailable(facts({ moved: { to: "Personal", from: "Work" } }));
        expect(moved?.kind).toBe("moved");
    });

    it("makes Retry now the one action of an outage, never a second Dismiss", () => {
        const outage = resolveUnavailable(facts({ api: { offline: true, degraded: false, retrying: false } }))!;
        expect(outage.kind).toBe("api_offline");
        // Retry now is the primary for both sources (spec §7, row 10); the hook decides whether it
        // re-sends a failed turn or lifts the hold, and Dismiss stays a secondary (the ✕ as well).
        expect(outage.primary).toBe("retry_now");
        expect(outage.secondaries).toContain("dismiss");
        const failed = resolveUnavailable(
            facts({
                api: { offline: true, degraded: false, retrying: false },
                failure: { code: "network", title: "Can't reach the API", detail: "", turnAttempted: true, at: NOW - 1000 },
            })
        )!;
        expect(failed.primary).toBe("retry_now");
    });

    it("gives a new spend stop its own dismissal key", () => {
        const first = resolveUnavailable(facts({ spend: { at: NOW - 86_400_000, scope: "agent", spent: 12.5, cap: 50 } }))!;
        const next = resolveUnavailable(facts({ spend: { at: NOW, scope: "agent", spent: 12.5, cap: 50 } }))!;
        expect(first.kind).toBe("spend_cap");
        expect(first.dismissKey).not.toBe(next.dismissKey);
    });

    it("yields to the sign-in flow and to a dropped stream", () => {
        expect(resolveUnavailable(facts({ signInFlowRunning: true, runtime: { desired: "stopped" } }))).toBeNull();
        expect(resolveUnavailable(facts({ disconnected: true, runtime: { desired: "stopped" } }))).toBeNull();
    });
});

describe("resolveUnavailable: a Workspace account on Antigravity", () => {
    it("says a used-up quota is the free starter quota and points to the business route, which is the primary", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active", workspaceAccount: true, candidates: [{ id: "a1", label: "other@gmail.com" }] }))!;
        expect(d.kind).toBe("out_of_quota");
        expect(d.sentence).toContain("free starter quota");
        expect(d.sentence).toContain("Google Cloud project");
        expect(d.sentence).toContain("AI developer tools");
        expect(d.primary).toBe("use_cloud_project");
        expect(d.secondaries[0]).toBe("switch_to");
        expect(d.secondaries).not.toContain("upgrade_plan");
        expect(d.secondaries).not.toContain("sign_in_again");
    });

    it("says it without a reset time when none is known", () => {
        const d = resolveUnavailable(facts({ runtime: { state: "limited" }, workspaceAccount: true }))!;
        expect(d.sentence).toContain("free starter quota");
        expect(d.sentence).not.toContain("undefined");
        expect(d.primary).toBe("use_cloud_project");
    });

    it("keeps a personal or other-provider quota as it was", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active", workspaceAccount: false, canAddAccount: true }))!;
        expect(d.sentence).not.toContain("starter quota");
        expect(d.primary).toBe("add_account");
        expect(d.secondaries).not.toContain("use_cloud_project");
    });

    it("offers the business route beside the admin's fix on a refused account, never as the primary", () => {
        const refused = {
            failure: { code: "account_refused" as const, title: "This account is not eligible for Antigravity", turnAttempted: true, at: NOW },
            verdict: "active" as const,
            canAddAccount: true,
        };
        const workspace = resolveUnavailable(facts({ ...refused, workspaceAccount: true }))!;
        expect(workspace.primary).toBe("add_account");
        expect(workspace.secondaries).toContain("use_cloud_project");
        expect(workspace.sentence).toContain("Google Cloud project");
        expect(resolveUnavailable(facts(refused))!.secondaries).not.toContain("use_cloud_project");
    });
});

describe("resolveUnavailable: wording", () => {
    it("names the window in plain words, with the reset and how far away it is", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active" }))!;
        expect(d.kind).toBe("out_of_quota");
        expect(d.title).toBe("Out of quota");
        expect(d.sentence).toContain("weekly limit is used up");
        expect(d.sentence).toContain("in 2 d");
        expect(d.sentence).toContain("Messages sent to it are kept and go out then.");
        expect(d.resetAtMs).toBe(NOW + 2 * 86_400_000);
        expect(d.resetExact).toBe(exactResetLabel(NOW + 2 * 86_400_000));
        expect(d.resetExact).toMatch(/\d{4}/);
        expect(d.codeLine).toContain("usage_limit · seven_day · reset");
    });

    it("omits the reset entirely when nothing knows it", () => {
        const d = resolveUnavailable(
            facts({ failure: quotaFailure({ resetsAtMs: undefined }), verdict: "active" })!
        );
        expect(d.sentence).toBe(
            "The weekly limit is used up, so this agent can't take a turn; it can again when the limit lifts or on another account."
        );
        expect(d.resetAtMs).toBeUndefined();
        expect(d.resetExact).toBeUndefined();
    });

    it("names the provider in the API state, and separates offline from degraded", () => {
        const offline = resolveUnavailable(facts({ api: { offline: true, degraded: false, retrying: false } }))!;
        expect(offline.title).toBe("Can't reach Claude");
        expect(offline.sentence).toContain("isn't answering");
        const degraded = resolveUnavailable(facts({ api: { offline: false, degraded: true, retrying: false } }))!;
        expect(degraded.sentence).toContain("having trouble");
    });

    it("gives a stopped agent its own plain sentence and no dismiss", () => {
        const d = resolveUnavailable(facts({ runtime: { desired: "stopped" } }))!;
        expect(d.sentence).toBe("This agent is stopped. Its conversation is kept.");
        expect(d.dismissible).toBe(false);
        expect(d.secondaries).toEqual([]);
    });

    it("shows the spend figures, and the route's cap in its own words", () => {
        const agent = resolveUnavailable(facts({ spend: { at: NOW, scope: "agent", spent: 12.5, cap: 50 } }))!;
        expect(agent.title).toBe("Daily spend cap reached");
        expect(agent.sentence).toContain("$12.50 of its $50 daily cap");
        expect(agent.primary).toBe("raise_cap");
        expect(agent.secondaries).toContain("reset_spend");
        const route = resolveUnavailable(
            facts({ spend: { at: NOW, scope: "route", spent: 100, cap: 100, route: "OpenRouter" } })
        )!;
        expect(route.title).toBe("The route's daily cap is reached");
        expect(route.primary).toBe("open_settings");
        expect(route.sentence).toContain("Every agent on OpenRouter waits");
    });

    it("adds the browser clause for a container or headless agent's sign-in", () => {
        const d = resolveUnavailable(
            facts({
                failure: { code: "auth", turnAttempted: false, at: NOW },
                verdict: "active",
                account: { linked: false },
                containerOrHeadless: true,
            })
        )!;
        expect(d.kind).toBe("no_account");
        expect(d.sentenceSuffix).toBe("Sign-in opens in your browser.");
    });

    it("names the moved-to and moved-from accounts, and offers Undo only while it can go back", () => {
        const movable = resolveUnavailable(
            facts({ moved: { to: "Personal", from: "Work", fromId: "acc-1" }, candidates: [{ id: "acc-1", label: "Work" }] })
        )!;
        expect(movable.title).toBe("Moved to Personal");
        expect(movable.sentence).toContain("after Work hit its limit");
        expect(movable.primary).toBe("undo");
        // The account it came from is out of the candidates (signed out, or itself out of quota).
        const stuck = resolveUnavailable(facts({ moved: { to: "Personal", from: "Work", fromId: "acc-1" }, candidates: [] }))!;
        expect(stuck.primary).toBe("switch_account");
    });
});

describe("resolveUnavailable: the account action follows the candidates", () => {
    it("with none, adds an account when the in-app flow exists", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active", candidates: [], canAddAccount: true }))!;
        expect(d.primary).toBe("add_account");
        expect(d.secondaries).toContain("open_accounts");
        expect(d.secondaries).toContain("upgrade_plan");
    });

    it("with none and no in-app flow, offers the plan", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active", candidates: [], canAddAccount: false }))!;
        expect(d.primary).toBe("upgrade_plan");
        expect(d.secondaries).not.toContain("add_account");
    });

    it("with exactly one, switches to that account directly", () => {
        const d = resolveUnavailable(
            facts({ failure: quotaFailure(), verdict: "active", candidates: [{ id: "acc-2", label: "Personal" }] })
        )!;
        expect(d.primary).toBe("switch_to");
        expect(d.switchTo).toBe("Personal");
        expect(d.switchToId).toBe("acc-2");
    });

    it("with several, opens the picker", () => {
        const d = resolveUnavailable(
            facts({
                failure: quotaFailure(),
                verdict: "active",
                candidates: [
                    { id: "acc-2", label: "Personal" },
                    { id: "acc-3", label: "Team" },
                ],
            })
        )!;
        expect(d.primary).toBe("switch_account");
        expect(d.switchTo).toBeUndefined();
    });

    it("offers Use an existing account when a signed-out agent can adopt its linked account", () => {
        // The linked account is not a switch candidate while signed out, but it is the one the
        // action can adopt: hiding the button forced a fresh sign-in instead (#50059).
        const d = resolveUnavailable(
            facts({
                failure: { code: "auth", turnAttempted: true, at: NOW },
                verdict: "active",
                account: { linked: true, label: "Work", status: "valid" },
                signedOut: true,
                candidates: [],
                bindCandidates: [{ id: "acc-1", label: "Work" }],
            })
        )!;
        expect(d.kind).toBe("signed_out");
        expect(d.secondaries).toContain("use_account");
    });

    it("does not offer Use an existing account when nothing can be adopted", () => {
        const d = resolveUnavailable(
            facts({
                failure: { code: "auth", turnAttempted: true, at: NOW },
                verdict: "active",
                account: { linked: true, label: "Work", status: "expired" },
                signedOut: true,
                candidates: [],
                bindCandidates: [],
            })
        )!;
        expect(d.secondaries).not.toContain("use_account");
    });
});

describe("resolveUnavailable: dismissal", () => {
    it("a stored key silences exactly its own state", () => {
        const d = resolveUnavailable(facts({ failure: quotaFailure(), verdict: "active" }))!;
        expect(isDismissed(d, { kind: d.dismissKey, at: NOW })).toBe(true);
        expect(isDismissed(d, { kind: "out_of_quota:other", at: NOW })).toBe(false);
        expect(isDismissed(d, null)).toBe(false);
    });

    it("never silences a blocked start or a stopped agent", () => {
        const blocked = resolveUnavailable(facts({ runtime: { blocked: "limit" }, waiting: 1 }))!;
        expect(isDismissed(blocked, { kind: blocked.dismissKey })).toBe(false);
        const stopped = resolveUnavailable(facts({ runtime: { desired: "stopped" } }))!;
        expect(isDismissed(stopped, { kind: stopped.dismissKey })).toBe(false);
    });

    it("has one meta key the pane writes the dismissal under", () => {
        expect(UNAVAILABLE_DISMISSED_META_KEY).toBe("agent:unavailable_dismissed");
    });
});

describe("resolveUnavailable: held messages after everything else heals", () => {
    it("resolves a held-waiting state while this pane still holds messages", () => {
        const d = resolveUnavailable(facts({ waiting: 2, heldHere: 2 }))!;
        expect(d.kind).toBe("held_waiting");
        expect(d.primary).toBe("send_now");
        expect(d.dismissible).toBe(false);
    });

    it("does not resolve one for messages only AgentMux holds for the agent", () => {
        expect(resolveUnavailable(facts({ waiting: 2, heldHere: 0 }))).toBeNull();
    });

    it("loses to every real state", () => {
        const d = resolveUnavailable(
            facts({ waiting: 1, heldHere: 1, api: { offline: true, degraded: false, retrying: false } })
        )!;
        expect(d.kind).toBe("api_offline");
    });

    it("is not blocking, so it shows at once rather than after the entry debounce", () => {
        expect(isBlockingKind("held_waiting")).toBe(false);
    });

    it("hides Send now and says the message goes out when the current turn ends while a turn runs", () => {
        const one = resolveUnavailable(facts({ waiting: 1, heldHere: 1, turnRunning: true }))!;
        expect(one.kind).toBe("held_waiting");
        expect(one.title).toBe("Messages waiting");
        expect(one.sentence).toBe("This message goes out when the current turn ends.");
        expect(one.primary).toBeUndefined();
        expect(one.secondaries).toEqual([]);

        const many = resolveUnavailable(facts({ waiting: 2, heldHere: 2, turnRunning: true }))!;
        expect(many.kind).toBe("held_waiting");
        expect(many.title).toBe("Messages waiting");
        expect(many.sentence).toBe("These messages go out when the current turn ends.");
        expect(many.primary).toBeUndefined();
        expect(many.secondaries).toEqual([]);

        const idle = resolveUnavailable(facts({ waiting: 1, heldHere: 1, turnRunning: false }))!;
        expect(idle.primary).toBe("send_now");
        expect(idle.sentence).toContain("couldn't be reached");

        const heldManualOne = resolveUnavailable(
            facts({ waiting: 1, heldHere: 1, turnRunning: true, heldAutoReleases: false })
        )!;
        expect(heldManualOne.kind).toBe("held_waiting");
        expect(heldManualOne.title).toBe("Messages waiting");
        expect(heldManualOne.sentence).toBe("This message is still held. You can send it when the current turn ends.");
        expect(heldManualOne.primary).toBeUndefined();
        expect(heldManualOne.secondaries).toEqual([]);

        const heldManualMany = resolveUnavailable(
            facts({ waiting: 2, heldHere: 2, turnRunning: true, heldAutoReleases: false })
        )!;
        expect(heldManualMany.kind).toBe("held_waiting");
        expect(heldManualMany.title).toBe("Messages waiting");
        expect(heldManualMany.sentence).toBe("These messages are still held. You can send them when the current turn ends.");
        expect(heldManualMany.primary).toBeUndefined();
        expect(heldManualMany.secondaries).toEqual([]);
    });
});

describe("resolveUnavailable: busy provider retry vs unreachable API", () => {
    it("says the provider is busy and when it tries again for both ACP and Claude retries", () => {
        const agy = resolveUnavailable(
            facts({
                provider: "Antigravity",
                api: { offline: false, degraded: false, retrying: true, retryBusy: true, retryInMs: 30_000 },
            })
        )!;
        expect(agy.kind).toBe("api_offline");
        expect(agy.title).toBe("Antigravity is busy");
        expect(agy.sentence).toBe("Trying again in about 30 s.");
        expect(agy.primary).toBe("stop_retrying");

        const claude = resolveUnavailable(
            facts({
                provider: "Claude",
                api: { offline: false, degraded: false, retrying: true, retryBusy: true, retryInMs: 120_000 },
            })
        )!;
        expect(claude.kind).toBe("api_offline");
        expect(claude.title).toBe("Claude is busy");
        expect(claude.sentence).toBe("Trying again in about 2 min.");
        expect(claude.primary).toBe("stop_retrying");

        const soon = resolveUnavailable(
            facts({
                provider: "Claude",
                api: { offline: false, degraded: false, retrying: true, retryBusy: true, retryInMs: 0 },
            })
        )!;
        expect(soon.sentence).toBe("Trying again shortly.");
    });

    it("keeps Can't reach when the API is offline or not a busy refusal", () => {
        const offline = resolveUnavailable(
            facts({
                provider: "Antigravity",
                api: { offline: true, degraded: false, retrying: true, retryBusy: true, retryInMs: 30_000 },
            })
        )!;
        expect(offline.title).toBe("Can't reach Antigravity");
        expect(offline.sentence).toContain("isn't answering");

        const plainRetry = resolveUnavailable(
            facts({
                provider: "Claude",
                api: { offline: false, degraded: false, retrying: true },
            })
        )!;
        expect(plainRetry.title).toBe("Can't reach Claude");
        expect(plainRetry.sentence).toContain("isn't answering");
    });
});

describe("the small pure pieces", () => {
    it("knows the classes the panel owns", () => {
        expect(isAbsorbedFailure("auth")).toBe(true);
        expect(isAbsorbedFailure("usage_limit")).toBe(true);
        expect(isAbsorbedFailure("route_refused")).toBe(true);
        expect(isAbsorbedFailure("account_refused")).toBe(true);
        expect(isAbsorbedFailure("network")).toBe(false);
        expect(isAbsorbedFailure(undefined)).toBe(false);
    });

    it("says the window in plain words and never prints the code", () => {
        expect(windowWords("five_hour")).toBe("5-hour");
        expect(windowWords("seven_day")).toBe("weekly");
        expect(windowWords("monthly")).toBe("monthly");
        expect(windowWords("weird_window")).toBe("quota");
        expect(windowWords(null)).toBe("quota");
    });

    it("formats money and never guesses", () => {
        expect(money(50)).toBe("$50");
        expect(money(12.5)).toBe("$12.50");
    });

    it("builds the small code line only from facts it has", () => {
        expect(codeLineOf(null)).toBeUndefined();
        expect(codeLineOf({ code: "usage_limit", turnAttempted: true, at: NOW })).toBe("usage_limit");
        expect(codeLineOf({ code: "usage_limit", turnAttempted: true, at: NOW, limitWindow: "five_hour" })).toBe(
            "usage_limit · five_hour"
        );
    });

    it("tiers the panel by its own content width", () => {
        expect(panelTier(1200)).toBe("wide");
        expect(panelTier(640)).toBe("wide");
        expect(panelTier(639)).toBe("medium");
        expect(panelTier(520)).toBe("medium");
        expect(panelTier(360)).toBe("medium");
        expect(panelTier(359)).toBe("narrow");
        expect(panelTier(250)).toBe("narrow");
        expect(panelTier(249)).toBe("very-narrow");
        // Pane zoom scales the box, not the layout: a 520 px pane at 200% is 260 px of content.
        expect(contentWidth(520, 2)).toBe(260);
        expect(panelTier(contentWidth(520, 2))).toBe("narrow");
        expect(contentWidth(480, 1.25)).toBe(384);
        // A missing or unusable factor is 1, never a division by zero.
        expect(contentWidth(520, 0)).toBe(520);
        expect(contentWidth(520, Number.NaN)).toBe(520);
    });

    it("splits actions for the tier", () => {
        const d = resolveUnavailable(
            facts({
                failure: quotaFailure(),
                verdict: "active",
                candidates: [{ id: "a", label: "A" }, { id: "b", label: "B" }],
                canAddAccount: true,
            })
        )!;
        expect(splitActions("wide", d).inline).toEqual(d.secondaries);
        expect(splitActions("wide", d).more).toEqual([]);
        expect(splitActions("medium", d).inline).toEqual(d.secondaries.slice(0, 1));
        expect(splitActions("medium", d).more).toEqual(d.secondaries.slice(1));
        expect(splitActions("narrow", d).inline).toEqual([]);
        expect(splitActions("narrow", d).more).toEqual(d.secondaries);
    });

    it("calls the informational states informational", () => {
        expect(isBlockingKind("out_of_quota")).toBe(true);
        expect(isBlockingKind("api_offline")).toBe(true);
        expect(isBlockingKind("account_removed")).toBe(false);
        expect(isBlockingKind("moved")).toBe(false);
        expect(isBlockingKind("none")).toBe(false);
    });
});

describe("layoutZoom", () => {
    it("multiplies the zoom of the panel and its ancestors, so chrome zoom narrows the tier", () => {
        // The pane at 1 and the controls box at 1.5 (chrome): a 400 px pane lays the panel out at about 267 px.
        expect(panelTier(contentWidth(400, layoutZoom([undefined, 1.5, 1], 1)))).toBe("narrow");
        // Pane zoom 2 with the box dividing it out and applying chrome 1.5: 2 x (1.5 / 2) = 1.5.
        expect(layoutZoom([1.5 / 2, 2], 2)).toBeCloseTo(1.5);
        // The sign-in card stays at the pane's zoom.
        expect(layoutZoom([1, 2], 1)).toBe(2);
    });

    it("falls back to the published pane zoom when no element reports one", () => {
        expect(layoutZoom([], 2)).toBe(2);
        expect(layoutZoom([undefined, Number.NaN, 0, -1], 1.25)).toBe(1.25);
    });
});

describe("a spend cap on a harness whose requests nothing can refuse", () => {
    const stopped = (routeId: string) =>
        resolveUnavailable(facts({ spend: { at: NOW, scope: "agent", spent: 3.6, cap: 2, routeId } }))!;

    it("says what does happen on the DeepSeek Harness, and offers no reset the server would turn down", () => {
        const d = stopped("dsh");
        expect(d.sentence).toContain("$3.60 of its $2");
        expect(d.sentence).toContain("can't refuse the DeepSeek Harness's requests");
        expect(d.sentence).toContain("still runs and spends");
        expect(d.sentence).not.toContain("are refused");
        expect(d.primary).toBe("raise_cap");
        expect(d.secondaries).not.toContain("reset_spend");
    });

    it("offers no Details on a spend card, which has nothing to put there", () => {
        for (const routeId of ["dsh", "openrouter"]) expect(stopped(routeId).secondaries).not.toContain("details");
        const route = resolveUnavailable(facts({ spend: { at: NOW, scope: "route", spent: 100, cap: 100, route: "OpenRouter" } }))!;
        expect(route.secondaries).toEqual(["dismiss"]);
    });

    it("leaves a route through the gateway as it is: its requests are refused, and the day can be reset", () => {
        const d = stopped("openrouter");
        expect(d.sentence).toContain("its requests are refused");
        expect(d.secondaries).toContain("reset_spend");
    });
});

describe("a rejected API key", () => {
    it("says the key was rejected and offers Connectors, not a sign-in", () => {
        const state = resolveUnavailable(
            facts({ runtime: { state: "signed_out" }, account: { linked: true, label: "Work key", status: "invalid", keyService: "anthropic" } })
        );
        expect(state?.title).toBe("Key rejected");
        expect(state?.detail).toContain("Replace it in Connectors");
        expect(state?.primary).toBe("open_accounts");
    });

    const keyed = (keyService: string, status = "invalid") => ({ linked: true, label: "Demo key", status, keyService });

    it("names who issued the key, never the harness", () => {
        for (const [service, issuer] of [["anthropic", "Anthropic"], ["openai", "OpenAI"]]) {
            const state = resolveUnavailable(facts({ provider: "Claude Code", runtime: { state: "signed_out" }, account: keyed(service) }));
            expect(state?.sentence).toContain(`The ${issuer} API key was rejected`);
            expect(state?.detail).toContain(`${issuer} refused`);
            expect(`${state?.sentence} ${state?.detail}`).not.toContain("Claude Code");
        }
    });

    it("says the same of a key still stored as good that a turn was refused on", () => {
        const refused = facts({ verdict: "active", failure: { code: "auth", title: "Authentication failed", turnAttempted: true, at: NOW }, account: keyed("anthropic", "valid") });
        expect(resolveUnavailable(refused)?.title).toBe("Key rejected");
        expect(rejectedKeyOf(refused)).toEqual({ name: "Demo key", service: "Anthropic" });
    });

    it("offers Try again only where a turn was refused, not where the key is marked invalid", () => {
        const refused = facts({ verdict: "active", failure: { code: "auth", title: "Authentication failed", turnAttempted: true, at: NOW }, account: keyed("anthropic", "valid") });
        expect(resolveUnavailable(refused)?.secondaries).toContain("try_key");
        const marked = resolveUnavailable(facts({ runtime: { state: "signed_out" }, account: keyed("anthropic") }));
        expect(marked?.secondaries).not.toContain("try_key");
    });

    it("cannot dismiss a refused turn's card, which holds the only Try again", () => {
        const refused = facts({ verdict: "active", failure: { code: "auth", title: "Authentication failed", turnAttempted: true, at: NOW }, account: keyed("anthropic", "valid") });
        const d = resolveUnavailable(refused)!;
        expect(d.dismissible).toBe(false);
        expect(d.secondaries).not.toContain("dismiss");
        // One dismissed before this rule comes back.
        expect(isDismissed(d, { kind: d.dismissKey, at: NOW })).toBe(false);
        const marked = resolveUnavailable(facts({ runtime: { state: "signed_out" }, account: keyed("anthropic") }))!;
        expect(marked.dismissible).toBe(true);
        expect(marked.secondaries).toContain("dismiss");
    });

    it("does not call a good key rejected when nothing was found to sign in with, or the key could not be read", () => {
        const notSignedIn = facts({ verdict: "active", failure: { code: "auth", title: "Not signed in", turnAttempted: true, at: NOW }, account: keyed("anthropic", "valid") });
        // The key route answers 503 for a key it cannot read (a locked keyring): the provider refused nothing.
        const unreadable = facts({ runtime: { state: "signed_out" }, account: keyed("anthropic", "valid") });
        for (const f of [notSignedIn, unreadable]) {
            expect(rejectedKeyOf(f)).toBeNull();
            expect(resolveUnavailable(f)?.title).not.toBe("Key rejected");
        }
    });

    it("keeps a signed-out sign-in's own words", () => {
        const oauth = facts({ runtime: { state: "signed_out" }, account: { linked: true, label: "a@example.invalid", status: "valid" } });
        expect(resolveUnavailable(oauth)?.title).toBe("Signed out");
        expect(rejectedKeyOf(oauth)).toBeNull();
    });
});
