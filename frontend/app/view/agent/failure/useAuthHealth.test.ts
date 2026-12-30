// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import { createRoot, createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { describe, expect, it, vi } from "vitest";
import { useAuthHealth, useSyntheticAuthRow } from "./useAuthHealth";
import { useKeptSendReturn } from "./useKeptSendReturn";
import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "./refused-send";
import { registerComposerRestore } from "../composer-restore";

type Cmd = { type: string; failure?: PaneFailure["data"]; turnAttempted?: boolean };

/** A pane model reduced to `state.failure` and a dispatch that applies the two failure commands. */
function fakePane(initial: PaneFailure | null = null) {
    const [state, setState] = createStore<{ failure: PaneFailure | null; turnPhase: { kind: string } }>({
        failure: initial,
        turnPhase: { kind: "Idle" },
    });
    const dispatched: Cmd[] = [];
    const dispatchPane = (cmd: Cmd) => {
        dispatched.push(cmd);
        if (cmd.type === "FailureObserved") {
            setState("failure", { data: cmd.failure!, at: 0, turnAttempted: cmd.turnAttempted ?? true } as PaneFailure);
        } else if (cmd.type === "FailureCleared") {
            setState("failure", null);
        }
    };
    return { state, dispatchPane, dispatched, setFailure: (f: PaneFailure | null) => setState("failure", f) };
}

const failure = (code: string) => ({ data: { code, title: code }, at: 0, turnAttempted: true }) as unknown as PaneFailure;

describe("useSyntheticAuthRow", () => {
    it("raises the never-started 'Not signed in' row when auth is needed and nothing is showing", () => {
        const pane = fakePane();
        const dispose = createRoot((d) => {
            useSyntheticAuthRow({ canRetry: () => true, paneModel: pane as never });
            return d;
        });
        expect(pane.state.failure?.data.code).toBe("auth");
        expect(pane.dispatched[0]).toMatchObject({ type: "FailureObserved", turnAttempted: false });
        dispose();
    });

    it("retracts its own row once sign-in is no longer needed", () => {
        const pane = fakePane();
        const [canRetry, setCanRetry] = createSignal(true);
        const dispose = createRoot((d) => {
            useSyntheticAuthRow({ canRetry, paneModel: pane as never });
            return d;
        });
        setCanRetry(false);
        expect(pane.state.failure).toBeNull();
        expect(pane.dispatched.at(-1)).toMatchObject({ type: "FailureCleared" });
        dispose();
    });

    it("does nothing while no sign-in is needed", () => {
        const pane = fakePane();
        const dispose = createRoot((d) => {
            useSyntheticAuthRow({ canRetry: () => false, paneModel: pane as never });
            return d;
        });
        expect(pane.dispatched).toEqual([]);
        dispose();
    });
});

describe("useAuthHealth", () => {
    function mount(opts: {
        failure?: PaneFailure | null;
        canRetry?: boolean;
        recheck?: () => Promise<boolean>;
        account?: () => { id: string; status: string; updated_at: string } | undefined;
        signingIn?: boolean;
        container?: boolean;
    }) {
        const pane = fakePane(opts.failure ?? null);
        const notifyControllerHealthy = vi.fn();
        const refreshLinkedAccountId = vi.fn(async () => {});
        const handlers: Record<string, () => void> = {};
        const root = createRoot((dispose) => {
            const h = useAuthHealth({
                blockId: "b1",
                agentDefinitionId: () => "agent-1",
                paneModel: pane as never,
                status: {
                    canRetry: () => opts.canRetry ?? false,
                    notifyControllerHealthy,
                    recheckAuthAfterBind: opts.recheck ?? (async () => true),
                    loginWaiting: () => opts.signingIn ?? false,
                },
                account: { currentAccount: (opts.account ?? (() => undefined)) as never, refreshLinkedAccountId },
                deps: {
                    failureCode: () => pane.state.failure?.data.code,
                    subscribe: (eventType, handler) => {
                        handlers[eventType] = handler;
                        return () => delete handlers[eventType];
                    },
                    sleep: async () => {},
                    container: () => opts.container ?? false,
                },
            });
            return { ...h, dispose };
        });
        return { ...root, pane, notifyControllerHealthy, refreshLinkedAccountId, handlers };
    }

    it("declareAuthHealthy clears an auth failure", () => {
        const m = mount({ failure: failure("auth") });
        m.declareAuthHealthy();
        expect(m.notifyControllerHealthy).toHaveBeenCalled();
        expect(m.pane.state.failure).toBeNull();
        m.dispose();
    });

    it("declareAuthHealthy leaves an unrelated failure alone", () => {
        const m = mount({ failure: failure("rate_limited") });
        m.declareAuthHealthy();
        expect(m.notifyControllerHealthy).toHaveBeenCalled();
        expect(m.pane.state.failure?.data.code).toBe("rate_limited");
        m.dispose();
    });

    it("an identity change refreshes the linked account, and rechecks auth only when blocked", async () => {
        const recheck = vi.fn(async () => true);
        const idle = mount({ recheck });
        idle.handlers["agentidentities:changed:agent-1"]();
        await Promise.resolve();
        expect(idle.refreshLinkedAccountId).toHaveBeenCalled();
        expect(recheck).not.toHaveBeenCalled();
        idle.dispose();

        const blocked = mount({ failure: failure("auth"), recheck });
        blocked.handlers["agentidentities:changed:agent-1"]();
        await new Promise((r) => setTimeout(r, 0));
        expect(recheck).toHaveBeenCalled();
        // A passing recheck is proof of health: the auth row clears.
        expect(blocked.pane.state.failure).toBeNull();
        blocked.dispose();
    });

    it("an active turn does not restore a message kept for open_in_other_pane", () => {
        const box: string[] = [];
        const unregister = registerComposerRestore("b1", (text) => box.push(text));
        rememberRefusedSend("b1", { text: "held for other pane", attachments: [] });
        const m = mount({ failure: failure("open_in_other_pane") });

        m.declareAuthHealthy();

        expect(box).toEqual([]);
        expect(refusedSendOf("b1")).toBeDefined();

        unregister();
        forgetRefusedSend("b1");
        m.dispose();
    });

    it("an identity change drops the auth failure and useKeptSendReturn restores the kept send once after the wait, but not while loginWaiting", async () => {
        vi.useFakeTimers();
        try {
            const box: string[] = [];
            const unregister = registerComposerRestore("b1", (text) => box.push(text));
            rememberRefusedSend("b1", { text: "hello after refusal", attachments: [] });

            // 1. With loginWaiting true: link event clears the card, but message is not restored and stays kept.
            const recheck = vi.fn(async () => true);
            const blockedWaiting = mount({ failure: failure("auth"), recheck, signingIn: true });
            createRoot((d) => {
                useKeptSendReturn({
                    blockId: "b1",
                    loginWaiting: () => true,
                    paneModel: blockedWaiting.pane as never,
                });
                return d;
            });

            blockedWaiting.handlers["agentidentities:changed:agent-1"]();
            await vi.advanceTimersByTimeAsync(0);

            expect(recheck).toHaveBeenCalled();
            expect(blockedWaiting.pane.state.failure).toBeNull();
            await vi.advanceTimersByTimeAsync(2000);
            expect(box).toEqual([]);
            expect(refusedSendOf("b1")).toBeDefined();
            blockedWaiting.dispose();

            // 2. With loginWaiting false: linking drops the card and useKeptSendReturn restores text once after the wait.
            const blocked = mount({ failure: failure("auth"), recheck, signingIn: false });
            createRoot((d) => {
                useKeptSendReturn({
                    blockId: "b1",
                    loginWaiting: () => false,
                    paneModel: blocked.pane as never,
                });
                return d;
            });

            blocked.handlers["agentidentities:changed:agent-1"]();
            await vi.advanceTimersByTimeAsync(0);

            expect(blocked.pane.state.failure).toBeNull();
            expect(box).toEqual([]); // not yet before the 1-second wait
            await vi.advanceTimersByTimeAsync(1100);
            expect(box).toEqual(["hello after refusal"]);
            expect(refusedSendOf("b1")).toBeUndefined();

            // Further wait or events do not restore again:
            await vi.advanceTimersByTimeAsync(2000);
            expect(box).toEqual(["hello after refusal"]);

            unregister();
            forgetRefusedSend("b1");
            blocked.dispose();
        } finally {
            vi.useRealTimers();
        }
    });

    // A sign-in redone in Connectors changes the linked account and no link, so no identity event comes.
    type Linked = { id: string; status: string; updated_at: string; provider?: string; kind?: string };
    const linkedAt = (status: string, updated_at: string, id = "a1"): Linked => ({ id, status, updated_at });
    async function accountRedone(over: { from?: Linked; to: Linked; failure?: PaneFailure | null; signingIn?: boolean; container?: boolean }) {
        const recheck = vi.fn(async () => true);
        const [account, setAccount] = createSignal<Linked | undefined>(over.from ?? linkedAt("needs_reauth", "1"));
        const m = mount({
            recheck,
            failure: over.failure === undefined ? failure("auth") : over.failure,
            account,
            signingIn: over.signingIn,
            container: over.container,
        });
        setAccount(over.to);
        await new Promise((r) => setTimeout(r, 0));
        const left = m.pane.state.failure;
        m.dispose();
        return { recheck, left };
    }

    it("rechecks a signed-out pane when its linked account is signed in again", async () => {
        const redone = await accountRedone({ to: linkedAt("valid", "2") });
        expect(redone.recheck).toHaveBeenCalled();
        expect(redone.left).toBeNull();
        // Already "valid" (nothing had noticed the refusal): the new sign-in shows by its time alone.
        const again = await accountRedone({ from: linkedAt("valid", "1"), to: linkedAt("valid", "2") });
        expect(again.recheck).toHaveBeenCalled();
    });

    it.each([
        ["the account still needs a sign-in", { to: linkedAt("needs_reauth", "2") }],
        ["nothing about the account changed", { from: linkedAt("valid", "1"), to: linkedAt("valid", "1") }],
        ["the pane is not signed out", { to: linkedAt("valid", "2"), failure: null }],
        ["a sign-in made from this pane is under way", { to: linkedAt("valid", "2"), signingIn: true }],
        ["the agent signs in inside its container", { to: linkedAt("valid", "2"), container: true }],
        ["another account was linked (the identity event's job)", { to: linkedAt("valid", "2", "a2") }],
    ])("does not recheck on an account change when %s", async (_name, over) => {
        expect((await accountRedone(over)).recheck).not.toHaveBeenCalled();
    });

    const key = (status: string, updated_at: string): Linked => ({ ...linkedAt(status, updated_at), provider: "anthropic", kind: "api_key" });

    it.each([
        ["a host agent's key is replaced without a check", { from: key("invalid", "1"), to: key("unknown", "2") }],
        ["a container agent's key is made good", { from: key("invalid", "1"), to: key("valid", "2"), container: true }],
    ])("rechecks when %s", async (_name, over) => {
        expect((await accountRedone(over)).recheck).toHaveBeenCalled();
    });

    it("unsubscribes when disposed", () => {
        const m = mount({});
        expect(Object.keys(m.handlers)).toEqual(["agentidentities:changed:agent-1"]);
        m.dispose();
        expect(Object.keys(m.handlers)).toEqual([]);
    });
});
