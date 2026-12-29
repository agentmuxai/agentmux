// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

import { failureToRow, isTransient, NOT_SIGNED_IN_TITLE, type FailureActions, type FailureViewState } from "./failure-accessory";
import type { AgentFailure } from "@/types/rpc/AgentFailure";
import { ROUTE_CREDITS_TITLE } from "@/app/store/agent-unavailable";

const mkFailure = (overrides: Partial<AgentFailure> = {}): AgentFailure => ({
    code: "unknown_non_zero",
    title: "Agent run failed",
    detail: "The agent exited with a non-zero status.",
    retryable: true,
    ...overrides,
});

const mkView = (overrides: Partial<FailureViewState> = {}): FailureViewState => ({
    expanded: false,
    autoRetryIn: null,
    retrying: false,
    ...overrides,
});

const mkActions = (): FailureActions & { _calls: Record<keyof FailureActions, number> } => {
    const _calls = {
        retry: 0, loginAgain: 0, loginViaTerminal: 0, openAccounts: 0, bindAccount: 0, newSession: 0, toggleDetails: 0,
        copyError: 0, dismiss: 0, takeOver: 0, goThere: 0, moveHere: 0, openSettings: 0,
    };
    return {
        _calls,
        retry: vi.fn(() => void _calls.retry++),
        loginAgain: vi.fn(() => void _calls.loginAgain++),
        loginViaTerminal: vi.fn(() => void _calls.loginViaTerminal++),
        openAccounts: vi.fn(() => void _calls.openAccounts++),
        openSettings: vi.fn(() => void _calls.openSettings++),
        bindAccount: vi.fn(() => void _calls.bindAccount++),
        newSession: vi.fn(() => void _calls.newSession++),
        toggleDetails: vi.fn(() => void _calls.toggleDetails++),
        copyError: vi.fn(() => void _calls.copyError++),
        dismiss: vi.fn(() => void _calls.dismiss++),
    };
};

/** Find the first action whose label matches, or the bare Dismiss (the kit's close control) for "close". */
const action = (row: ReturnType<typeof failureToRow>, label: string) =>
    row.actions.find((a) => (label === "close" ? a.close : a.label === label || a.glyph === label));

describe("isTransient", () => {
    it("is true only for throttling classes safe to auto-retry", () => {
        expect(isTransient("rate_limited")).toBe(true);
        expect(isTransient("overloaded")).toBe(true);
        expect(isTransient("network")).toBe(true);
    });

    it("is false for classes that need user action", () => {
        for (const code of ["auth", "usage_limit", "context_exceeded", "max_turns", "killed", "spawn_failure", "no_output", "unknown_non_zero"] as const) {
            expect(isTransient(code)).toBe(false);
        }
    });
});

describe("failureToRow", () => {
    it("always renders an error accent and a Dismiss action wired to dismiss", () => {
        const on = mkActions();
        const row = failureToRow(mkFailure(), mkView(), on);
        expect(row.accent).toBe("error");
        const dismiss = action(row, "close");
        expect(dismiss?.close).toBe(true);
        expect(dismiss?.title).toBe("Dismiss");
        dismiss?.onClick();
        expect(on._calls.dismiss).toBe(1);
    });

    // REWRITTEN 2026-08-31: "Use existing login" was removed (it copied the
    // operator's personal ~/.claude credential into the agent, defeating
    // per-channel isolation — see
    // ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31 #3).
    // The auth row no longer branches on `canSeed`, so there is ONE auth
    // action set for every provider, Claude included.
    it("auth → 🔐 sigil, Login Again primary, terminal + Connectors secondary, for every provider", () => {
        const on = mkActions();
        const row = failureToRow(mkFailure({ code: "auth", title: "Not authenticated" }), mkView(), on);
        expect(row.sigil).toBe("🔐");
        expect(row.title).toBe("Not authenticated");

        const login = action(row, "Login Again");
        expect(login?.primary).toBe(true);
        login?.onClick();
        expect(on._calls.loginAgain).toBe(1);

        const terminal = action(row, "Sign in with terminal");
        expect(terminal).toBeTruthy();
        expect(terminal?.primary).toBeFalsy();
        terminal?.onClick();
        expect(on._calls.loginViaTerminal).toBe(1);

        const trust = action(row, "Connectors → Accounts");
        expect(trust).toBeTruthy();
        trust?.onClick();
        expect(on._calls.openAccounts).toBe(1);
    });

    it("auth never offers a seed-from-personal-login action any more", () => {
        const row = failureToRow(mkFailure({ code: "auth" }), mkView(), mkActions());
        expect(action(row, "Use existing login")).toBeUndefined();
        // The 🌐 glyph it used is likewise gone from the auth row.
        expect(row.actions.some((a) => a.glyph === "🌐")).toBe(false);
    });

    it("usage_limit → Connectors → Accounts is the primary action", () => {
        const row = failureToRow(mkFailure({ code: "usage_limit" }), mkView(), mkActions());
        const trust = action(row, "Accounts (switch / upgrade)");
        expect(trust?.primary).toBe(true);
    });

    it("a route out of credits offers Retry, not an account switch that would change nothing (#47477)", () => {
        const row = failureToRow(mkFailure({ code: "usage_limit", title: ROUTE_CREDITS_TITLE }), mkView(), mkActions());
        expect(action(row, "Accounts (switch / upgrade)")).toBeUndefined();
        expect(action(row, "Retry now")?.primary).toBe(true);
    });

    it("context_exceeded → New session (not a resume-retry that would re-fail)", () => {
        const on = mkActions();
        const row = failureToRow(mkFailure({ code: "context_exceeded" }), mkView(), on);
        const fresh = action(row, "New session");
        expect(fresh?.primary).toBe(true);
        fresh?.onClick();
        expect(on._calls.newSession).toBe(1);
        // Must NOT offer a plain retry (resuming a full context just re-fails).
        expect(action(row, "Retry")).toBeUndefined();
        expect(action(row, "Retry now")).toBeUndefined();
        expect(on._calls.retry).toBe(0);
    });

    it("transient classes get a retry action wired to retry()", () => {
        const on = mkActions();
        const row = failureToRow(mkFailure({ code: "rate_limited" }), mkView(), on);
        const retry = action(row, "Retry now");
        expect(retry?.primary).toBe(true);
        retry?.onClick();
        expect(on._calls.retry).toBe(1);
    });

    it("retry label shows the live countdown when auto-retry is armed", () => {
        const row = failureToRow(mkFailure({ code: "overloaded" }), mkView({ autoRetryIn: 5 }), mkActions());
        expect(action(row, "Retry now (5s)")).toBeTruthy();
    });

    it("a network failure waiting for its API says what happens when it's back", () => {
        const row = failureToRow(
            mkFailure({ code: "network", retryable: true }),
            mkView({ reconnectHint: "retries by itself when the API is back" }),
            mkActions(),
        );
        expect(row.meta).toBe("network · retryable · retries by itself when the API is back");
        expect(action(row, "Retry now")).toBeTruthy();
    });

    it("retry is disabled while a retry is in flight", () => {
        const row = failureToRow(mkFailure({ code: "network" }), mkView({ retrying: true }), mkActions());
        expect(action(row, "Retry now")?.disabled).toBe(true);
    });

    it("surfaces a Details toggle for any expandable content (detail or stderr)", () => {
        const on = mkActions();

        // The common case: a detail explanation but no stderr tail (auth,
        // usage_limit, context_exceeded) must still be expandable.
        const withDetail = failureToRow(mkFailure({ code: "auth", stderrTail: undefined }), mkView(), on);
        const details = action(withDetail, "Details");
        expect(details).toBeTruthy();
        details?.onClick();
        expect(on._calls.toggleDetails).toBe(1);

        // A stderr tail with no detail is also expandable.
        const withTail = failureToRow(mkFailure({ detail: "", stderrTail: "panic: boom" }), mkView(), on);
        expect(action(withTail, "Details")).toBeTruthy();
        expect(withTail.stderrTail).toBe("panic: boom");

        // Neither detail nor stderr → nothing to expand, no toggle.
        const bare = failureToRow(mkFailure({ detail: "", stderrTail: undefined }), mkView(), on);
        expect(action(bare, "Details")).toBeUndefined();
    });

    // SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md surfaces 1/2.
    it("always offers a Copy error/details action, before Details, wired to copyError", () => {
        const on = mkActions();
        const withoutStderr = failureToRow(mkFailure({ stderrTail: undefined }), mkView(), on);
        const copyIdx = withoutStderr.actions.findIndex((a) => a.label === "Copy error");
        const detailsIdx = withoutStderr.actions.findIndex((a) => a.label === "Details");
        expect(copyIdx).toBeGreaterThanOrEqual(0);
        expect(detailsIdx).toBeGreaterThan(copyIdx);
        withoutStderr.actions[copyIdx].onClick();
        expect(on._calls.copyError).toBe(1);

        // A stderr tail present -> "Copy details", matching the action-row
        // label convention ("Copy details" when there's more than a message).
        const withStderr = failureToRow(mkFailure({ stderrTail: "panic: boom" }), mkView(), on);
        expect(action(withStderr, "Copy details")).toBeTruthy();
    });

    it("reflects copyState in the Copy action's label", () => {
        const on = mkActions();
        expect(action(failureToRow(mkFailure(), mkView({ copyState: "copied" }), on), "Copied")).toBeTruthy();
        expect(action(failureToRow(mkFailure(), mkView({ copyState: "failed" }), on), "Copy failed")).toBeTruthy();
    });

    it("Details toggle flips its label/glyph when expanded", () => {
        const row = failureToRow(mkFailure({ stderrTail: "x" }), mkView({ expanded: true }), mkActions());
        const hide = action(row, "Hide details");
        expect(hide?.glyph).toBe("▾");
    });

    it("meta prefers signal over exit code and flags retryable", () => {
        const sigRow = failureToRow(mkFailure({ code: "killed", signal: 9, exitCode: 137, retryable: false }), mkView(), mkActions());
        expect(sigRow.meta).toBe("killed · signal 9");

        const exitRow = failureToRow(mkFailure({ code: "unknown_non_zero", exitCode: 1, retryable: true }), mkView(), mkActions());
        expect(exitRow.meta).toBe("unknown_non_zero · exit 1 · retryable");
    });

    // #3577: a pane whose agent was deleted is refused at every respawn, so a
    // Retry would be a dead end — only Details and Dismiss are offered.
    it("agent_deleted offers no Retry, only Details and Dismiss", () => {
        const row = failureToRow(
            mkFailure({ code: "agent_deleted", title: "Agent was deleted", retryable: false }),
            mkView(),
            mkActions()
        );
        expect(action(row, "Retry")).toBeUndefined();
        expect(action(row, "Details")).toBeDefined();
        expect(action(row, "close")).toBeDefined();
    });

    // SPEC_AGENT_SINGLE_LIVE_INSTANCE_2026_09_24 §4.6: the agent runs in
    // another AgentMux instance. A Retry is refused identically, so the row
    // offers Take over — and renders its two-step confirmation.
    it("live_elsewhere offers Take over, not Retry, and shows the armed state", () => {
        const takeOver = vi.fn();
        const f = mkFailure({ code: "live_elsewhere", title: "Running in another AgentMux instance", retryable: false });
        const row = failureToRow(f, mkView(), { ...mkActions(), takeOver });
        expect(row.sigil).toBe("⇄");
        expect(action(row, "Retry")).toBeUndefined();
        expect(action(row, "Retry now")).toBeUndefined();
        const btn = action(row, "Take over");
        expect(btn?.primary).toBe(true);
        expect(btn?.danger).toBe(false);
        btn!.onClick!(undefined as unknown as MouseEvent);
        expect(takeOver).toHaveBeenCalledTimes(1);

        const armed = failureToRow(f, mkView({ takeoverArmed: true }), { ...mkActions(), takeOver });
        expect(action(armed, "Confirm take over")?.danger).toBe(true);

        const busy = failureToRow(f, mkView({ takingOver: true }), { ...mkActions(), takeOver });
        expect(action(busy, "Taking over…")?.disabled).toBe(true);
    });

    it("marks Take over and Move here as the person's: an agent's click is refused on them, Go there stays open", () => {
        const takeOver = vi.fn();
        const moveHere = vi.fn();
        const goThere = vi.fn();
        const live = failureToRow(mkFailure({ code: "live_elsewhere", retryable: false }), mkView(), { ...mkActions(), takeOver });
        expect(action(live, "Take over")?.operatorOnly).toBe(true);
        const other = failureToRow(mkFailure({ code: "open_in_other_pane", retryable: false }), mkView(), { ...mkActions(), moveHere, goThere });
        expect(action(other, "Move here")?.operatorOnly).toBe(true);
        expect(action(other, "Go there")?.operatorOnly).toBeUndefined();
    });

    it("live_elsewhere without a takeover handler offers only Details and Dismiss", () => {
        const row = failureToRow(mkFailure({ code: "live_elsewhere", retryable: false }), mkView(), mkActions());
        expect(action(row, "Take over")).toBeUndefined();
        expect(action(row, "Retry")).toBeUndefined();
        expect(action(row, "close")).toBeDefined();
    });

    // The agent is open in another pane of this AgentMux: Retry is refused identically, so the row
    // offers Go there, and Move here behind the same two-step confirmation as Take over.
    it("open_in_other_pane offers Go there and a confirmed Move here, not Retry, and says what was not sent", () => {
        const goThere = vi.fn();
        const moveHere = vi.fn();
        const f = mkFailure({ code: "open_in_other_pane", title: "Open in another pane", retryable: false, holderBlockId: "96a441d2" });
        const on = { ...mkActions(), goThere, moveHere };
        const row = failureToRow(f, mkView({ notSent: "hello there" }), on);
        expect(row.sigil).toBe("⇄");
        expect(action(row, "Retry")).toBeUndefined();
        expect(action(row, "Retry now")).toBeUndefined();
        expect(row.meta).toContain('not sent: "hello there"');
        action(row, "Go there")!.onClick!(undefined as unknown as MouseEvent);
        expect(goThere).toHaveBeenCalledTimes(1);
        const move = action(row, "Move here");
        expect(move?.primary).toBe(true);
        expect(move?.danger).toBe(false);
        move!.onClick!(undefined as unknown as MouseEvent);
        expect(moveHere).toHaveBeenCalledTimes(1);

        expect(action(failureToRow(f, mkView({ takeoverArmed: true }), on), "Confirm move here")?.danger).toBe(true);
        expect(action(failureToRow(f, mkView({ takingOver: true }), on), "Moving…")?.disabled).toBe(true);
        // A long message is cut, not dumped into the row.
        const long = failureToRow(f, mkView({ notSent: "x".repeat(200) }), on);
        expect(long.meta.length).toBeLessThan(160);
    });

    it("says what becomes of a message held while signed out", () => {
        const f = mkFailure({ code: "auth", title: "Not signed in", retryable: false });
        const row = failureToRow(f, mkView({ notSent: "say ok" }), mkActions());
        expect(row.meta).toContain('not sent (the Log in button sends it, otherwise it goes back to the box): "say ok"');
    });

    it("falls back to a generic Retry for unclassified non-zero exits", () => {
        const on = mkActions();
        const row = failureToRow(mkFailure({ code: "unknown_non_zero" }), mkView(), on);
        const retry = action(row, "Retry");
        expect(retry).toBeTruthy();
        retry?.onClick();
        expect(on._calls.retry).toBe(1);
    });
});

describe("auth row: pre-launch vs post-turn (PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02)", () => {
    // The blue "Log in" bar and this row used to be two separate widgets for
    // the identical action (relogin()), able to render simultaneously. The bar
    // is gone; its case now arrives here as an auth failure with
    // `turnAttempted: false`. These pin the two behaviours that distinction
    // has to drive.
    const authFailure = () =>
        mkFailure({ code: "auth", title: "Not authenticated", detail: "401", retryable: true });

    const authAction = (view: Partial<FailureViewState>) =>
        failureToRow(authFailure(), mkView(view), mkActions()).actions.find((a) => a.glyph === "🔑");

    it('labels it "Log in" for a turn refused because the agent has no sign-in at all (Hermes with no provider), though a turn ran', () => {
        const row = failureToRow(mkFailure({ code: "auth", title: NOT_SIGNED_IN_TITLE, retryable: false }), mkView({ turnAttempted: true }), mkActions());
        expect(action(row, "Log in")).toBeDefined();
        expect(action(row, "Login Again")).toBeUndefined();
        expect(row.accent).toBe("active");
    });

    it('labels it "Log in" for an agent that never had an account linked', () => {
        const row = failureToRow(mkFailure({ code: "auth", title: "No account linked", retryable: false }), mkView({ turnAttempted: true }), mkActions());
        expect(action(row, "Log in")).toBeDefined();
        expect(action(row, "Login Again")).toBeUndefined();
        expect(row.accent).toBe("active");
    });

    it('labels the primary action "Login Again" when a turn was attempted', () => {
        expect(authAction({ turnAttempted: true })?.label).toBe("Login Again");
    });

    it('labels it "Log in" when no turn was ever attempted (the old blue-bar case)', () => {
        expect(authAction({ turnAttempted: false })?.label).toBe("Log in");
    });

    it("defaults to the turn-attempted wording when the flag is absent", () => {
        // Backward compatibility: a failure persisted before `turnAttempted`
        // existed must keep behaving exactly as it did.
        expect(authAction({})?.label).toBe("Login Again");
    });

    it("keeps the same secondary recovery actions in both cases", () => {
        // The consolidation must not cost the pre-launch case the terminal
        // fallback / Connectors → Accounts link it never had as a bare blue button.
        const labels = (turnAttempted: boolean) =>
            failureToRow(authFailure(), mkView({ turnAttempted }), mkActions())
                .actions.map((a) => a.label);
        expect(labels(false)).toContain("Sign in with terminal");
        expect(labels(false)).toContain("Connectors → Accounts");
        expect(labels(true)).toEqual(
            labels(false).map((l) => (l === "Log in" ? "Login Again" : l)),
        );
    });

    it("accents a real auth failure as an error, but the never-signed-in case as active", () => {
        // An agent that simply hasn't been signed in yet hasn't failed at
        // anything — painting it red overstates it. "active" is the same
        // --accent-color the deleted bar used.
        expect(failureToRow(authFailure(), mkView({ turnAttempted: true }), mkActions()).accent)
            .toBe("error");
        expect(failureToRow(authFailure(), mkView({ turnAttempted: false }), mkActions()).accent)
            .toBe("active");
    });

    it("leaves NON-auth failures on the error accent regardless of turnAttempted", () => {
        const ctx = mkFailure({ code: "context_exceeded", title: "Context full", detail: "" });
        expect(failureToRow(ctx, mkView({ turnAttempted: false }), mkActions()).accent).toBe("error");
    });
});

describe("auth row: bind-account vs Connectors → Accounts (SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04)", () => {
    const authFailure = () =>
        mkFailure({ code: "auth", title: "Not authenticated", detail: "401", retryable: true });

    it("shows Connectors → Accounts and no bind action when there are zero candidates", () => {
        const row = failureToRow(authFailure(), mkView({ bindCandidates: [] }), mkActions());
        expect(action(row, "Connectors → Accounts")).toBeTruthy();
        expect(row.actions.some((a) => a.icon === "plug" && a.label !== "Connectors → Accounts")).toBe(false);
    });

    it("shows Connectors → Accounts when bindCandidates is omitted (default/back-compat)", () => {
        const row = failureToRow(authFailure(), mkView(), mkActions());
        expect(action(row, "Connectors → Accounts")).toBeTruthy();
    });

    it("replaces Connectors → Accounts with a named Use-account action for exactly one candidate", () => {
        const on = mkActions();
        const row = failureToRow(
            authFailure(),
            mkView({ bindCandidates: [{ id: "acct-1", name: "work-claude" }] }),
            on,
        );
        expect(action(row, "Connectors → Accounts")).toBeUndefined();
        const bind = action(row, "Use work-claude");
        expect(bind).toBeTruthy();
        expect(bind?.icon).toBe("plug");
        bind?.onClick();
        expect(on._calls.bindAccount).toBe(1);
    });

    it("shows a generic picker-opening Use-account action for 2+ candidates", () => {
        const on = mkActions();
        const row = failureToRow(
            authFailure(),
            mkView({
                bindCandidates: [
                    { id: "acct-1", name: "work-claude" },
                    { id: "acct-2", name: "personal-claude" },
                ],
            }),
            on,
        );
        expect(action(row, "Connectors → Accounts")).toBeUndefined();
        expect(action(row, "Use work-claude")).toBeUndefined();
        const bind = action(row, "Use account…");
        expect(bind).toBeTruthy();
        bind?.onClick();
        expect(on._calls.bindAccount).toBe(1);
    });
});

describe("failureToRow: verdict", () => {
    it("a lapsed failure is one muted note with Retry and Dismiss, and no account action", () => {
        const on = mkActions();
        const row = failureToRow(
            mkFailure({ code: "rate_limited", title: "Rate limited" }),
            mkView({ verdict: "lapsed", agoLabel: "12 min ago" }),
            on,
        );
        expect(row.accent).toBe("idle");
        expect(row.title).toBe("Rate limited · 12 min ago");
        expect(row.actions.map((a) => (a.close ? "close" : a.label ?? a.glyph))).toEqual(["Retry", "close"]);
        row.actions[0].onClick?.();
        expect(on._calls.retry).toBe(1);
    });

    it("only a sign-in or usage-limit failure offers an account action, in any state of the view", () => {
        const accountWords = /Accounts|Connectors|Use |Log in|Login/;
        for (const code of ["rate_limited", "overloaded", "network", "killed", "no_output", "unknown_non_zero", "max_turns", "context_exceeded", "agent_deleted"] as const) {
            for (const verdict of ["active", "lapsed", undefined] as const) {
                const row = failureToRow(mkFailure({ code }), mkView({ verdict, bindCandidates: [{ id: "a", name: "Work" }] }), mkActions());
                expect(row.actions.some((a) => accountWords.test(a.label ?? "")), `${code}/${verdict}`).toBe(false);
            }
        }
        for (const code of ["auth", "usage_limit"] as const) {
            const row = failureToRow(mkFailure({ code }), mkView({ verdict: "active" }), mkActions());
            expect(row.actions.some((a) => accountWords.test(a.label ?? ""))).toBe(true);
        }
    });
});
