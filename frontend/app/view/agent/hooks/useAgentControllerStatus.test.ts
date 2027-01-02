// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Recovery-flow tests for `useAgentControllerStatus` — principally the
 * `loginWaiting()` signal that `useAgentCommands.ts`'s fast-fail guard
 * (`canRetry() || loginWaiting()`) reads, so a message typed mid-recovery
 * can't reach `AgentInputCommand` on a credential the pane already distrusts.
 *
 * Historical origin (reagent P1 on PR #2338): a third recovery entry point,
 * `useGlobalLogin()`, never set `loginWaiting` while its async credential-seed
 * work was in flight, leaving that guard no signal to check. That function was
 * removed outright 2026-08-31 (per-channel auth enforcement — see
 * ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31), so the
 * remaining flows here are `relogin()` and `loginViaTerminal()`.
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

const hub = vi.hoisted(() => ({
    runProviderLogin: vi.fn(),
    // undefined by default (matches every existing test's assumption that
    // this agent has no definition id) — set per-test to exercise
    // existingAccountIdFor's ListAgentIdentitiesCommand lookup.
    agentDefinitionId: undefined as string | undefined,
    agentMode: undefined as string | undefined,
    // The CLI path in block meta; "" is a pane whose launch never stored one.
    cliPath: "claude-cli",
}));

vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/global", () => ({
    getApi: () => ({
        cancelCliLogin: () => Promise.resolve(),
        ensureAuthDir: () => Promise.resolve("/tmp/auth-dir"),
    }),
    getBlockMetaKeyAtom: (_blockId: string, key: string) => () => {
        if (key === "cmd") return hub.cliPath;
        if (key === "agentId") return hub.agentDefinitionId;
        if (key === "agentMode") return hub.agentMode;
        return undefined;
    },
    staticTabId: () => "tab-1",
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ControllerResyncCommand: vi.fn().mockResolvedValue(undefined),
        LinkAgentIdentityCommand: vi.fn().mockResolvedValue(undefined),
        ListAgentIdentitiesCommand: vi.fn().mockResolvedValue([]),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
        ResolveCliCommand: vi.fn(),
        AgentAccountSwitchCommand: vi.fn().mockResolvedValue({ failed: [], status: "done", account_label: "work" }),
    },
}));
vi.mock("@/app/view/identity/account-agents", () => ({ notifyLinksChanged: vi.fn() }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({
    BlockService: { GetControllerStatus: vi.fn().mockResolvedValue(undefined) },
}));
vi.mock("@/app/store/mos", () => ({ makeORef: () => ({}) }));
vi.mock("../flows/launch-flow", () => ({ runLaunchFlow: vi.fn(), prestartContainerAgent: vi.fn(), boundAccountDir: vi.fn() }));
vi.mock("../flows/run-provider-login", () => ({
    persistAndLinkAccount: vi.fn(),
    runProviderLogin: (...args: unknown[]) => hub.runProviderLogin(...args),
}));

import { forgetRefusedSend, rememberRefusedSend } from "../failure/refused-send";
import { noteSrvHolds, noteSrvRuns, rememberOwnSend } from "../offline/own-send";
import { useAgentControllerStatus } from "./useAgentControllerStatus";
import { RpcApi } from "@/app/store/rpc-api";
import { prestartContainerAgent } from "../flows/launch-flow";

const claude = { id: "claude" } as any; // no authConfigDirEnvVar — skips the link-env sub-path

afterEach(() => {
    vi.clearAllMocks();
    vi.useRealTimers();
    hub.agentDefinitionId = undefined;
    hub.agentMode = undefined;
    hub.cliPath = "claude-cli";
});

/** The pane as "Log in" finds it: its launch found nobody signed in. */
async function launchSignedOut(status: ReturnType<typeof useAgentControllerStatus>) {
    const { runLaunchFlow } = await import("../flows/launch-flow");
    vi.mocked(runLaunchFlow).mockResolvedValueOnce("auth_failed");
    await status.startLaunchFlow();
}

describe("useAgentControllerStatus — binding an account answers the transcript's sign-in line", () => {
    const account = { id: "acct-1", name: "work", display_name: "Work (me@example.com)" } as any;

    it("tells the pane which account was bound, once the move is in effect", async () => {
        hub.agentDefinitionId = "def-1";
        const onAccountBound = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onAccountBound });
            await status.bindExistingAccount(account);
            expect(onAccountBound).toHaveBeenCalledWith("Work (me@example.com)");
            dispose();
        });
    });

    it("starts a container agent's container once the account is bound, and no other agent's", async () => {
        hub.agentDefinitionId = "def-1";
        hub.agentMode = "container";
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            await status.bindExistingAccount(account);
            expect(prestartContainerAgent).toHaveBeenCalledTimes(1);
            expect(vi.mocked(prestartContainerAgent).mock.calls[0][0]).toBe("block-1");
            hub.agentMode = "host";
            await status.bindExistingAccount(account);
            expect(prestartContainerAgent).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("sends a container agent's starter prompt after a bind that answered its sign-in, and after no other", async () => {
        const { runLaunchFlow } = await import("../flows/launch-flow");
        hub.agentDefinitionId = "def-1";
        hub.agentMode = "container";
        // A send fast-fails while the pane counts as signed out or a recovery flow is in flight.
        const sendable: boolean[] = [];
        let read: () => boolean = () => false;
        const onReady = vi.fn(() => sendable.push(read()));
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onReady });
            read = () => !status.canRetry() && !status.loginWaiting();
            // A plain account switch on a pane that was never waiting on a sign-in starts nothing new.
            await status.bindExistingAccount(account);
            expect(onReady).not.toHaveBeenCalled();
            // The launch flow stopped at "sign in": the bind is what starts the agent, so it sends the starter prompt.
            vi.mocked(runLaunchFlow).mockImplementationOnce(async (o: any) => {
                o.setLaunchPhase({ kind: "first-login" });
                return "auth_failed";
            });
            await status.startLaunchFlow();
            expect(onReady).not.toHaveBeenCalled();
            await status.bindExistingAccount(account);
            expect(onReady).toHaveBeenCalledOnce();
            expect(sendable).toEqual([true]);
            dispose();
        });
    });

    it("starts nothing when a pane did not restart on the account", async () => {
        hub.agentDefinitionId = "def-1";
        hub.agentMode = "container";
        vi.mocked(RpcApi.AgentAccountSwitchCommand).mockResolvedValueOnce({ failed: ["could not restart"], status: "done", account_label: "work" } as any);
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            await status.bindExistingAccount(account);
            expect(prestartContainerAgent).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("waits out a slow switch: a bind that srv finishes after 7.6 s is a bind, not a failure", async () => {
        hub.agentDefinitionId = "def-1";
        vi.useFakeTimers();
        try {
            vi.mocked(RpcApi.AgentAccountSwitchCommand).mockImplementationOnce(
                () => new Promise((resolve) => setTimeout(() => resolve({ failed: [], status: "switched", account_label: "work" } as any), 7600)),
            );
            const onAccountBound = vi.fn();
            const log = vi.fn();
            await createRoot(async (dispose) => {
                const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log, onAccountBound });
                const bound = status.bindExistingAccount(account);
                await vi.advanceTimersByTimeAsync(7600);
                await bound;
                expect(onAccountBound).toHaveBeenCalledOnce();
                expect(log).not.toHaveBeenCalledWith("auth", expect.stringContaining("Couldn't bind"), "error");
                dispose();
            });
        } finally {
            vi.useRealTimers();
        }
    });

    it("says nothing when a pane did not restart on the account", async () => {
        hub.agentDefinitionId = "def-1";
        vi.mocked(RpcApi.AgentAccountSwitchCommand).mockResolvedValueOnce({ failed: ["could not restart"], status: "done", account_label: "work" } as any);
        const onAccountBound = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onAccountBound });
            await status.bindExistingAccount(account);
            expect(onAccountBound).not.toHaveBeenCalled();
            dispose();
        });
    });
});

// REMOVED 2026-08-31 — three describes that exercised `useGlobalLogin()`:
//   - "useGlobalLogin sets loginWaiting while in flight" (reagent P1, PR #2338)
//   - "loginWaiting clears BEFORE onRecovered fires" (reagent P0, PR #2338)
//   - "overlapping recovery flows share one counter" (codex P2, PR #2338 r4)
//
// `useGlobalLogin()` itself is gone: it seeded this agent from the operator's
// personal ~/.claude, defeating per-channel isolation (see
// ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31 #3). These
// tests could not be retargeted verbatim — the third one's whole premise was
// TWO independent in-flight guards (seedInFlight vs. reloginInFlight), and only
// reloginInFlight now remains.
//
// The invariants they protected are NOT left uncovered. `loginWaiting()`'s
// shared-counter semantics are still exercised below by the relogin /
// useTerminalInstead / in-app-session suites — in particular "reagent P1 on PR
// #2413 (round 3)", which covers the surviving cross-flow overlap case
// (a /login-driven session never touches reloginInFlight, only the shared
// counter). Anyone reintroducing a second concurrent recovery flow must
// restore an equivalent of the third test with it.

describe("useAgentControllerStatus — existingAccountIdFor canonicalizes provider IDs (codex P1 on PR #2377, second round)", () => {
    it("relogin() passes the alias-linked account_id as existingAccountId, not undefined", async () => {
        // Before this fix, existingAccountIdFor's strict `l.provider ===
        // providerId` comparison missed a link stored under a legacy alias
        // ("claude-code"), so runProviderLogin would mint a brand-new
        // canonical account instead of reusing/refreshing the existing one —
        // leaving both rows present, and since spawn injection processes the
        // canonical row first and the alias row last, the stale alias
        // directory would silently overwrite the freshly-authenticated one.
        hub.agentDefinitionId = "def-1";
        vi.mocked(RpcApi.ListAgentIdentitiesCommand).mockResolvedValue([
            { provider: "claude-code", account_id: "acct-under-alias" },
        ] as any);
        hub.runProviderLogin.mockResolvedValue("terminal-unavailable");

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            await status.relogin({ retryAfterLogin: false });

            expect(hub.runProviderLogin).toHaveBeenCalledWith(
                expect.objectContaining({ existingAccountId: "acct-under-alias" }),
            );
            dispose();
        });
    });
});

describe("useAgentControllerStatus — in-app login session (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.3 surface 2)", () => {
    it("relogin() requests the awaited in-app session, not the hand-rolled 'opened' poll", async () => {
        hub.runProviderLogin.mockResolvedValue("terminal-unavailable");

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });
            await status.relogin({ retryAfterLogin: false });
            expect(hub.runProviderLogin).toHaveBeenCalledWith(
                expect.objectContaining({ awaitTier1Completion: true }),
            );
            dispose();
        });
    });

    it("'inapp-success' drives the same success path as 'seeded'/'terminal-success' — refreshes the controller and clears the failure banner", async () => {
        // runProviderLogin persists+links internally for this outcome (see
        // its own doc comment) and reports back via onAccountRegistered
        // exactly like tiers 2/3 — relogin() must not require a distinct
        // completion poll for it to recognize success.
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.setAuthUrl?.("https://claude.com/cai/oauth/authorize?code=true");
            opts.onAccountRegistered?.("acct-inapp", "/tmp/acct-inapp");
            return "inapp-success";
        });
        const onRefusalAnswered = vi.fn();

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onRefusalAnswered,
            });
            await status.relogin({ retryAfterLogin: false });

            expect(RpcApi.ControllerResyncCommand).toHaveBeenCalled();
            // The old refusal goes before the restart, not after it: the pane would show it again meanwhile.
            expect(onRefusalAnswered.mock.invocationCallOrder[0]).toBeLessThan(
                vi.mocked(RpcApi.ControllerResyncCommand).mock.invocationCallOrder.at(-1)!,
            );
            expect(status.authNotice()).toBeNull();
            // codex P2 on PR #2413: AuthUrlBox must not stay mounted (still
            // offering paste/cancel/"use terminal instead") after a login
            // that already succeeded.
            expect(status.authUrl()).toBeNull();
            dispose();
        });
    });

    it("sends what was typed while signed out, after a sign-in made here before any turn", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-inapp", "/tmp/acct-inapp");
            return "inapp-success";
        });
        rememberRefusedSend("block-1", { text: "hi", attachments: [] });
        const onReady = vi.fn();
        const onSignedInUnsent = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onReady, onSignedInUnsent });
            await status.relogin({ retryAfterLogin: false });
            expect(onSignedInUnsent).toHaveBeenCalledOnce();
            expect(onReady).not.toHaveBeenCalled();
            forgetRefusedSend("block-1");
            await status.relogin({ retryAfterLogin: false });
            expect(onReady).toHaveBeenCalledOnce();
            expect(onSignedInUnsent).toHaveBeenCalledOnce();
            dispose();
        });
    });

    it("'inapp-timeout' surfaces a notice pointing back at the still-open login, not a generic failure, and clears the now-dead auth URL", async () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.setAuthUrl?.("https://claude.com/cai/oauth/authorize?code=true");
            return "inapp-timeout";
        });

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });
            await status.relogin({ retryAfterLogin: false });

            expect(status.authNotice()).toMatch(/login link timed out/i);
            expect(RpcApi.ControllerResyncCommand).not.toHaveBeenCalled();
            // codex P2 on PR #2413: runProviderLogin already cancelled and
            // reaped the login child by the time it returns "inapp-timeout"
            // — the URL/paste box must not stay mounted implying it still
            // works (a paste at this point goes nowhere).
            expect(status.authUrl()).toBeNull();
            dispose();
        });
    });

    it("useTerminalInstead waits for the in-flight relogin to actually finish before starting the terminal flow, even past a short fixed bound (codex P2 on PR #2413)", async () => {
        let resolveFirstAttempt: (v: string) => void;
        const firstAttempt = new Promise<string>((res) => { resolveFirstAttempt = res; });
        let secondAttemptStarted = false;

        hub.runProviderLogin
            .mockImplementationOnce(() => firstAttempt) // relogin()'s own call — held open
            .mockImplementationOnce(async () => {
                secondAttemptStarted = true;
                return "terminal-success";
            }); // loginViaTerminal()'s call, fired from useTerminalInstead

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            const reloginPromise = status.relogin({ retryAfterLogin: false });
            const terminalPromise = status.useTerminalInstead();

            // Held well past the old fixed ~4.5s bound (simulated instantly
            // here since runProviderLogin is mocked, not timed) — the
            // second attempt must NOT have started while the first is
            // still unresolved. Flush several microtask ticks (relogin()'s
            // own setup does a few awaited hops before reaching
            // runProviderLogin) rather than asserting after just one.
            for (let i = 0; i < 10; i++) await Promise.resolve();
            expect(secondAttemptStarted).toBe(false);

            resolveFirstAttempt!("inapp-timeout");
            await reloginPromise;
            await terminalPromise;

            expect(secondAttemptStarted).toBe(true);
            dispose();
        });
    });

    it("reagent P2 on PR #2413 (re-review): clears authUrl on the persist-FAILURE branch too, not just the success branch", async () => {
        // registeredAccountId/Dir never get set — onAccountRegistered
        // simply doesn't fire, mirroring a persist failure inside
        // runProviderLogin (REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_
        // WORKING_2026_07_27.md) — the credential is on disk but the
        // account row couldn't be saved.
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.setAuthUrl?.("https://claude.com/cai/oauth/authorize?code=true");
            return "inapp-success";
        });

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });
            await status.relogin({ retryAfterLogin: false });

            expect(status.authNotice()).toMatch(/couldn't save the account record/i);
            // The whole point: AuthUrlBox must not stay mounted (offering
            // paste/cancel/"use terminal instead") against a session
            // runProviderLogin already reaped.
            expect(status.authUrl()).toBeNull();
            dispose();
        });
    });

    it("reagent P2 on PR #2413 (re-review): useTerminalInstead surfaces an explicit failure instead of silently no-op'ing when the 20s teardown backstop fires on a genuinely wedged relogin", async () => {
        vi.useFakeTimers();
        // relogin() never resolves within this test — simulates a
        // genuinely wedged teardown (e.g. getCliLoginStatus() itself hung).
        hub.runProviderLogin.mockImplementation(() => new Promise(() => {}));

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            void status.relogin({ retryAfterLogin: false });
            await vi.advanceTimersByTimeAsync(10);
            const terminalPromise = status.useTerminalInstead();
            await vi.advanceTimersByTimeAsync(20_000);
            await terminalPromise;

            expect(status.authNotice()).toMatch(/taking longer than expected/i);
            dispose();
        });
    });

    it("reagent P1 on PR #2413 (round 3): useTerminalInstead waits out a /login-driven session too, not just relogin()'s — /login never touches reloginInFlight/reloginDonePromise, only the shared loginWaiting() counter", async () => {
        // /login (commands/global/login.ts) drives beginRecoveryFlow/
        // endRecoveryFlow directly — it never calls relogin(), so
        // reloginInFlight stays false throughout. Before this fix,
        // useTerminalInstead awaited reloginDonePromise, which is
        // ALREADY RESOLVED in this scenario (relogin() was never called),
        // so it fell straight through to loginViaTerminal() — and since
        // reloginInFlight is false, that guard didn't catch it either,
        // starting a second concurrent login child while /login's own
        // poll was still tearing the first one down.
        let secondAttemptStarted = false;
        hub.runProviderLogin.mockImplementation(async () => {
            secondAttemptStarted = true;
            return "terminal-success";
        }); // only ever hit by loginViaTerminal(), fired from useTerminalInstead

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            // Simulates /login's in-flight session.
            status.beginRecoveryFlow();
            expect(status.loginWaiting()).toBe(true);

            const terminalPromise = status.useTerminalInstead();

            // Give the poll a few real ticks to run — it must NOT proceed
            // to loginViaTerminal() while the simulated /login session is
            // still marked in-flight.
            await new Promise((r) => setTimeout(r, 50));
            expect(secondAttemptStarted).toBe(false);
            expect(hub.runProviderLogin).not.toHaveBeenCalled();

            // Simulates /login's own poll finishing and tearing down.
            status.endRecoveryFlow();
            await terminalPromise;

            expect(secondAttemptStarted).toBe(true);
            dispose();
        });
    });

    it("reagent P2 on PR #2413 (round 3): 'inapp-timeout' from a relogin() cancelled via useTerminalInstead does not overwrite the terminal flow's own notice with the generic timeout message", async () => {
        let resolveFirstAttempt: (v: string) => void;
        const firstAttempt = new Promise<string>((res) => { resolveFirstAttempt = res; });

        hub.runProviderLogin
            .mockImplementationOnce((opts: any) => {
                opts.setAuthUrl?.("https://claude.com/cai/oauth/authorize?code=true");
                return firstAttempt;
            }) // relogin()'s own call — held open
            .mockImplementationOnce(async () => "terminal-success"); // loginViaTerminal()'s call

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            const reloginPromise = status.relogin({ retryAfterLogin: false });
            // Fires cancelLogin() synchronously (loginCancelled = true)
            // before the still-in-flight relogin() resolves below — exactly
            // the ordering a real click produces.
            const terminalPromise = status.useTerminalInstead();

            // The cancellation is what makes runProviderLogin's own poll
            // resolve "inapp-timeout" in practice (run-provider-login.ts);
            // simulated directly here since runProviderLogin is mocked.
            resolveFirstAttempt!("inapp-timeout");
            await reloginPromise;

            // Before this fix, relogin()'s "inapp-timeout" branch
            // unconditionally overwrote whatever notice the cancel/terminal
            // flow had just set (or was about to set) with "the login link
            // timed out" — telling the user their login failed when they'd
            // simply asked to switch to a terminal.
            expect(status.authNotice() ?? "").not.toMatch(/login link timed out/i);

            await terminalPromise;
            dispose();
        });
    });
});

describe("useAgentControllerStatus — loginViaTerminal clears canRetry on success (reagent P1 on PR #2951)", () => {
    // Deadlock guard. `relogin` clears canRetry synchronously on click;
    // loginViaTerminal never did. The only other clear is
    // notifyControllerHealthy, which requires an ACTIVE TURN — and
    // checkAuthGuard refuses to start one while canRetry is true. So a
    // successful terminal login left canRetry stuck true forever and every
    // later send was fast-failed as "not logged in" on an agent that had just
    // logged in successfully.
    //
    // Only reachable since PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02
    // exposed "Sign in with terminal" on the pre-launch row — the old blue bar
    // offered "Log in" (relogin) alone.

    it("clears canRetry after a successful terminal login", async () => {
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });

            // Reach the pre-launch state the consolidated row represents:
            // canRetry TRUE. A FAILED no-retry relogin is what restores it
            // (:894) — a succeeding one would leave it false and make this
            // test vacuous, which an earlier version of it was.
            hub.runProviderLogin.mockResolvedValue("terminal-unavailable");
            await launchSignedOut(status);
            await status.relogin({ retryAfterLogin: false });
            expect(status.canRetry()).toBe(true); // precondition, not the assertion

            hub.runProviderLogin.mockImplementation(async (opts: any) => {
                opts.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            await status.loginViaTerminal();

            // The regression: this read `true`, and nothing could ever clear it
            // — notifyControllerHealthy needs a turn the guard won't allow.
            expect(status.canRetry()).toBe(false);
            dispose();
        });
    });

    it("leaves canRetry alone when the terminal login does NOT succeed", async () => {
        // Cleared on success only — deliberately not at the start like relogin,
        // which pairs its early clear with a restore-on-failure. Dropping it
        // here on failure would remove both the send guard and the failure row
        // for an agent that is still unauthenticated.
        hub.runProviderLogin.mockResolvedValue("terminal-unavailable");

        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
            });
            await status.relogin({ retryAfterLogin: false });
            const before = status.canRetry();

            await status.loginViaTerminal();

            expect(status.canRetry()).toBe(before);
            dispose();
        });
    });
});

describe("useAgentControllerStatus — loginViaTerminal routes by retryAfterLogin, like relogin (reagent + manoz P1 on PR #2951)", () => {
    // The cross-hook race both reviewers found: loginViaTerminal used to call
    // onRecovered unconditionally, leaving the caller to infer retry-vs-startup
    // from pane state AFTER the fact. But this branch's own setCanRetry(false)
    // is an unbatched Solid write that synchronously flushes agent-view's
    // effect, which clears the very failure that inference read — so the
    // pre-launch case silently fell back to "retry" and resent a stale message.
    //
    // Fixed by removing the inference rather than timing it: the caller decides
    // at click time, exactly as relogin has always worked. These pin the
    // routing, which is what makes the decision independent of effect ordering.
    const terminalSuccess = () => {
        hub.runProviderLogin.mockImplementation(async (opts: any) => {
            opts.onAccountRegistered?.("acct-term", "/tmp/acct-term");
            return "terminal-success";
        });
    };

    it("retryAfterLogin:false routes to onReady (startup), never onRecovered (retry)", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onRecovered,
                onReady,
            });
            terminalSuccess();
            await status.loginViaTerminal({ retryAfterLogin: false });

            // The stale-resend bug is exactly onRecovered firing here.
            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });

    it("retryAfterLogin:true routes to onRecovered (retry), matching the mid-turn 401 case", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onRecovered,
                onReady,
            });
            terminalSuccess();
            await status.loginViaTerminal({ retryAfterLogin: true });

            expect(onRecovered).toHaveBeenCalled();
            dispose();
        });
    });

    it("says srv runs what it held, though the restarted agent accepts it before the restart is answered", async () => {
        rememberOwnSend("block-held", { id: "m1", text: "deploy X" });
        noteSrvHolds("block-held", "m1");
        vi.mocked(RpcApi.ControllerResyncCommand).mockImplementationOnce(async () => noteSrvRuns("block-held", "m1"));
        const onRecovered = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-held", provider: () => claude, log: () => {}, onRecovered });
            terminalSuccess();
            await status.loginViaTerminal({ retryAfterLogin: true });

            expect(RpcApi.ControllerResyncCommand).toHaveBeenCalled();
            expect(onRecovered).toHaveBeenCalledWith(true);
            dispose();
        });
    });

    it("defaults to retry when the caller says nothing (pre-existing behaviour)", async () => {
        const onRecovered = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onRecovered,
            });
            terminalSuccess();
            await status.loginViaTerminal();

            expect(onRecovered).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a guard-rejected loginViaTerminal must not corrupt the live intent (reagent P1 + manoz on PR #2951)", () => {
    // loginViaTerminal wrote inFlightRetryAfterLogin BEFORE checking
    // reloginInFlight, so a call the guard rejected still clobbered the flag on
    // its way out. Reachable through the inline transcript CTA this PR keeps
    // (surface C), which can coexist with a different-valued row:
    //   1. old inline "Login Again"        -> relogin(true), in flight
    //   2. row's "Sign in with terminal"      -> (false) no-ops, used to write false
    //   3. "Use terminal instead" on (1)'s panel -> read false -> onReady()
    // i.e. silently dropping the retry of a turn that genuinely ran.
    it("keeps the live flow's intent when a differently-valued call is rejected mid-flight", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });

            let release!: () => void;
            const gate = new Promise<void>((r) => { release = r; });
            hub.runProviderLogin.mockImplementation(async () => {
                await gate;
                return "terminal-unavailable";
            });

            const live = status.relogin({ retryAfterLogin: true });   // in flight
            await status.loginViaTerminal({ retryAfterLogin: false }); // rejected by the guard
            const escape = status.useTerminalInstead();
            release();
            await live;

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            await escape;

            expect(onRecovered).toHaveBeenCalled();
            expect(onReady).not.toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — the recovery intent is scoped to one flow (reagent P1 on PR #2951)", () => {
    // `/login` drives its own OAuth, shares only the activeRecoveryFlows
    // counter, and never writes inFlightRetryAfterLogin — yet its session
    // shows the same AuthUrlBox and so the same "Use terminal instead"
    // handler. The flag used to survive between flows, so a /login session
    // read whatever an unrelated earlier relogin had left behind.
    it("does not leak a previous flow's intent into a later one that never declared one", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onRecovered,
                onReady,
            });

            // An earlier mid-turn recovery records retryAfterLogin:true and
            // fully completes.
            hub.runProviderLogin.mockResolvedValue("terminal-unavailable");
            await status.relogin({ retryAfterLogin: true });

            // A later flow that declares nothing (the /login shape) escapes to
            // the terminal and succeeds. It must NOT inherit that true.
            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            onRecovered.mockClear();
            onReady.mockClear();
            await status.useTerminalInstead();

            // Inheriting `true` would resend the agent's last message.
            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — 'Use terminal instead' carries the LIVE flow's intent (reagent P1 on PR #2951)", () => {
    // Models the real lifecycle: the user clicks "Use terminal instead" on the
    // AuthUrlBox WHILE the originating flow is still in flight. An earlier
    // version of these tests awaited the relogin to completion first, which is
    // not how the panel is reached — and once the intent became flow-scoped,
    // that shape stopped exercising the mechanism at all (it read the cleared
    // resting value and would have passed either way). reagent flagged the
    // sequential-only coverage; this is the fix for the tests, not just the code.
    const inFlightLogin = () => {
        let release!: () => void;
        const gate = new Promise<void>((r) => { release = r; });
        hub.runProviderLogin.mockImplementation(async () => {
            await gate;
            return "terminal-unavailable";
        });
        return { release };
    };
    const terminalSucceeds = () => {
        hub.runProviderLogin.mockImplementation(async (o: any) => {
            o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
            return "terminal-success";
        });
    };

    it("escaping a PRE-LAUNCH relogin routes to onReady, never a retry", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });
            const { release } = inFlightLogin();
            const live = status.relogin({ retryAfterLogin: false }); // in flight
            const escape = status.useTerminalInstead();              // clicked NOW
            release();
            await live;
            terminalSucceeds();
            await escape;

            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });

    it("escaping a MID-TURN relogin still retries the failed turn", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });
            const { release } = inFlightLogin();
            const live = status.relogin({ retryAfterLogin: true });
            const escape = status.useTerminalInstead();
            release();
            await live;
            terminalSucceeds();
            await escape;

            // The mirror-image bug: dropping a retry that genuinely was owed.
            expect(onRecovered).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a caller-declared intent survives to the terminal escape (manoz on PR #2951)", () => {
    // `/login` drives its own OAuth and never writes the intent directly, but
    // its session shows the same AuthUrlBox and so the same "Use terminal
    // instead". With the flag resting at false, that escape called onReady()
    // and silently dropped a retry that WAS owed when a real auth failure was
    // pending — while the row's own "Sign in with terminal" retried in the
    // identical state. Same situation, opposite outcome, by entry point.
    //
    // Also a behaviour CHANGE rather than a pre-existing gap: before this PR
    // that handler defaulted to true and the retry happened.
    it("beginRecoveryFlow(true) makes the escape retry, matching the row button", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });
            // What /login now does when a real auth failure is pending.
            status.beginRecoveryFlow(true);

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            // The escape waits for THIS flow to tear down before starting the
            // terminal one — so end it while the wait is in progress, which is
            // the real sequence (cancelLogin -> flow unwinds -> terminal runs).
            const escape = status.useTerminalInstead();
            status.endRecoveryFlow();
            await escape;

            expect(onRecovered).toHaveBeenCalled();
            expect(onReady).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("beginRecoveryFlow(false) keeps the no-retry branch for a pure credential operation", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });
            status.beginRecoveryFlow(false); // /login with no pending failure

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            const escape = status.useTerminalInstead();
            status.endRecoveryFlow();
            await escape;

            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a no-provider bail-out leaves no intent behind (reagent P2 on PR #2951)", () => {
    // Same rule as the in-flight guard: a call that returns WITHOUT starting a
    // flow must not record its intent. There is no beginRecoveryFlow on that
    // path, hence no paired endRecoveryFlow to clear it, so the value would
    // persist until some unrelated flow happened to finish — and a later
    // /login session (which declares its own intent only when a failure is
    // pending) could read it from "Use terminal instead".
    it("relogin with no provider does not record an intent", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => undefined, // no provider: bails immediately
                log: () => {},
                onRecovered,
                onReady,
            });
            await status.relogin({ retryAfterLogin: true });
            dispose();
        });

        // A separate pane whose provider IS available: if the bail-out above
        // had recorded `true`, this flow — which declares nothing — would
        // inherit it and retry.
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-2", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });
            status.beginRecoveryFlow(); // no declared intent, as /login does with no failure
            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            const escape = status.useTerminalInstead();
            status.endRecoveryFlow();
            await escape;

            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a joining flow cannot redefine a live flow's intent (reagent P1 on PR #2951)", () => {
    // /login is never gated by reloginInFlight, so it can begin while a
    // relogin is mid-flow. beginRecoveryFlow used to overwrite the shared
    // intent unconditionally, so that declaration clobbered the running
    // flow's — and "Use terminal instead" on the RUNNING flow's panel then
    // read the wrong value.
    //
    // Note this bug was introduced by the fix that let /login declare an
    // intent at all: the previous round closed a divergence and opened a
    // clobber. First-flow-wins closes it for every caller, not just /login.
    it("keeps the running flow's intent when a second flow declares a different one", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });

            let release!: () => void;
            const gate = new Promise<void>((r) => { release = r; });
            hub.runProviderLogin.mockImplementation(async () => {
                await gate;
                return "terminal-unavailable";
            });

            const live = status.relogin({ retryAfterLogin: true }); // in flight, retry owed
            status.beginRecoveryFlow(false);                        // /login joins, says otherwise
            const escape = status.useTerminalInstead();
            status.endRecoveryFlow();                               // /login's own flow ends
            release();
            await live;

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            await escape;

            // Clobbered, this dropped a retry that was genuinely owed.
            expect(onRecovered).toHaveBeenCalled();
            expect(onReady).not.toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — first-flow-wins holds in BOTH orderings (reagent P1 on PR #2951)", () => {
    // The previous fix guarded inside beginRecoveryFlow only, so it closed
    // relogin-then-/login but not /login-then-relogin: relogin and
    // loginViaTerminal wrote the intent directly and bypassed the guard.
    // Both orderings are reachable — /login is never gated by reloginInFlight,
    // and the row's buttons are never disabled while loginWaiting() is true.
    it("/login first, then a row button: the row button must not redefine /login's intent", async () => {
        const onRecovered = vi.fn();
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({
                blockId: "block-1", provider: () => claude, log: () => {},
                onRecovered, onReady,
            });

            // /login begins first and declares "no turn owed".
            status.beginRecoveryFlow(false);

            // User then clicks the row's "Sign in with terminal", which declares
            // the opposite. It must NOT redefine the running flow's intent.
            let release!: () => void;
            const gate = new Promise<void>((r) => { release = r; });
            hub.runProviderLogin.mockImplementation(async () => {
                await gate;
                return "terminal-unavailable";
            });
            const second = status.loginViaTerminal({ retryAfterLogin: true });

            // /login's own escape hatch reads the intent.
            const escape = status.useTerminalInstead();
            status.endRecoveryFlow();
            release();
            await second;

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct-term", "/tmp/acct-term");
                return "terminal-success";
            });
            await escape;

            // Clobbered, this would have retried a turn nothing said was owed.
            expect(onRecovered).not.toHaveBeenCalled();
            expect(onReady).toHaveBeenCalled();
            dispose();
        });
    });
});

describe("useAgentControllerStatus — launch-phase reducer wiring", () => {
    it("a double-clicked Log in starts one login", async () => {
        let release!: () => void;
        const gate = new Promise<void>((r) => { release = r; });
        hub.runProviderLogin.mockImplementation(async () => {
            await gate;
            return "terminal-unavailable";
        });
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            const first = status.relogin({ retryAfterLogin: false });
            const second = status.relogin({ retryAfterLogin: false });
            const third = status.loginViaTerminal({ retryAfterLogin: false });
            release();
            await Promise.all([first, second, third]);
            expect(hub.runProviderLogin).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("cancel mid-login clears the phase, and a later tier change doesn't bring it back", async () => {
        let release!: () => void;
        const gate = new Promise<void>((r) => { release = r; });
        hub.runProviderLogin.mockImplementation(async (o: any) => {
            await gate;
            o.onTierChange?.({ tier: "fallback" });
            o.onTierChange?.({ tier: "polling", deadlineMs: Date.now() + 1000 });
            return "terminal-timeout";
        });
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            await launchSignedOut(status);
            const live = status.relogin({ retryAfterLogin: false });
            for (let i = 0; i < 10; i++) await Promise.resolve();
            expect(status.launchPhase()?.kind).toBe("waiting-for-login-link");
            expect(status.loginWaiting()).toBe(true);

            status.cancelLogin();
            expect(status.launchPhase()).toBeNull();
            expect(status.isCancelled()).toBe(true);

            release();
            await live;
            expect(status.launchPhase()).toBeNull();
            // The user left the flow: no "no login detected" notice.
            expect(status.authNotice()).toBeNull();
            expect(status.loginWaiting()).toBe(false);
            // A pre-launch Log in that didn't sign in puts the Log in state back.
            expect(status.canRetry()).toBe(true);
            dispose();
        });
    });

    it("startLaunchFlow runs once at a time, calls onReady while the flow still counts as running, then ends it", async () => {
        const { runLaunchFlow } = await import("../flows/launch-flow");
        let release!: (v: string) => void;
        vi.mocked(runLaunchFlow).mockImplementation(
            (o: any) => {
                o.setLaunchPhase?.({ kind: "verifying" });
                o.onAuthCheckResult?.(true);
                return new Promise((r) => { release = r as any; });
            },
        );
        await createRoot(async (dispose) => {
            let flowRunningAtReady: boolean | undefined;
            const status = useAgentControllerStatus({
                blockId: "block-1",
                provider: () => claude,
                log: () => {},
                onReady: () => { flowRunningAtReady = status.flowRunning(); },
            });
            const first = status.startLaunchFlow();
            const second = status.startLaunchFlow();
            await second;
            for (let i = 0; i < 10; i++) await Promise.resolve();
            expect(status.launchPhase()).toEqual({ kind: "verifying" });
            expect(status.isLoading()).toBe(true);
            release("success");
            await first;
            expect(runLaunchFlow).toHaveBeenCalledTimes(1);
            expect(flowRunningAtReady).toBe(true);
            expect(status.flowRunning()).toBe(false);
            expect(status.launchPhase()).toBeNull();
            expect(status.authStatus()).toBe("authenticated");
            expect(status.isLoading()).toBe(false);
            dispose();
        });
    });

    it("an auth_failed launch leaves the Log in state, and a successful Log in clears it", async () => {
        const { runLaunchFlow } = await import("../flows/launch-flow");
        vi.mocked(runLaunchFlow).mockResolvedValue("auth_failed");
        const onReady = vi.fn();
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onReady });
            await status.startLaunchFlow();
            expect(status.canRetry()).toBe(true);
            expect(status.authStatus()).toBe("unauthenticated");
            expect(onReady).not.toHaveBeenCalled();

            hub.runProviderLogin.mockImplementation(async (o: any) => {
                o.onAccountRegistered?.("acct", "/dir");
                return "inapp-success";
            });
            await status.relogin({ retryAfterLogin: false });
            expect(status.canRetry()).toBe(false);
            expect(status.authStatus()).toBe("authenticated");
            expect(onReady).toHaveBeenCalledOnce();
            dispose();
        });
    });
});


describe("useAgentControllerStatus — recheckAuthAfterBind for a container agent", () => {
    // A container agent has no host CLI, so there is nothing to run the auth
    // check with; before this the bind left its "Not signed in" row up for good
    // (SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md, P4 and P10).
    it("trusts the bind: reports healthy without a host check", async () => {
        hub.agentMode = "container";
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            expect(await status.recheckAuthAfterBind()).toBe(true);
            dispose();
        });
    });

    it("still needs a real host check for a host agent (the mocked check can't confirm, so it stays blocked)", async () => {
        hub.agentMode = "host";
        await createRoot(async (dispose) => {
            const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
            expect(await status.recheckAuthAfterBind()).toBe(false);
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a sign-in that is still starting when it stops being wanted", () => {
    /** A "Log in" held while the pane looks for (or installs) the CLI it signs in with. */
    async function startingSignIn() {
        hub.cliPath = "";
        let found: () => void = () => {};
        vi.mocked(RpcApi.ResolveCliCommand).mockReturnValue(
            new Promise((resolve) => (found = () => resolve({ cli_path: "claude-cli" } as any))) as any,
        );
        hub.runProviderLogin.mockResolvedValue("terminal-unavailable");
        const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {} });
        await launchSignedOut(status);
        const flow = status.relogin({ retryAfterLogin: false });
        return { status, flow, found: () => found() };
    }

    it("opens no browser sign-in once the agent was signed in elsewhere, and leaves the pane signed in", async () => {
        await createRoot(async (dispose) => {
            const { status, flow, found } = await startingSignIn();
            await vi.waitFor(() => expect(RpcApi.ResolveCliCommand).toHaveBeenCalled());
            expect(status.signInPending()).toBe(true);
            status.endSignInDoneElsewhere();
            found();
            await flow;
            expect(hub.runProviderLogin).not.toHaveBeenCalled();
            expect(status.canRetry()).toBe(false);
            expect(status.authStatus()).toBe("authenticated");
            expect(status.signInPending()).toBe(false);
            expect(status.loginWaiting()).toBe(false);
            dispose();
        });
    });

    it("opens no browser sign-in after Cancel either, and offers Log in again", async () => {
        await createRoot(async (dispose) => {
            const { status, flow, found } = await startingSignIn();
            await vi.waitFor(() => expect(RpcApi.ResolveCliCommand).toHaveBeenCalled());
            status.cancelLogin();
            found();
            await flow;
            expect(hub.runProviderLogin).not.toHaveBeenCalled();
            expect(status.canRetry()).toBe(true);
            dispose();
        });
    });
});

describe("useAgentControllerStatus — a launch stopped on a rejected key", () => {
    /** The pane as a rejected key leaves it, and what it takes to watch it launch again. */
    async function stoppedOnKey(onReady = vi.fn()) {
        const { runLaunchFlow } = await import("../flows/launch-flow");
        vi.mocked(runLaunchFlow).mockReset();
        vi.mocked(runLaunchFlow).mockImplementationOnce(async (o: any) => {
            o.onStoppedOnKey();
            return "auth_failed";
        });
        vi.mocked(runLaunchFlow).mockResolvedValue("success");
        const status = useAgentControllerStatus({ blockId: "block-1", provider: () => claude, log: () => {}, onReady });
        await status.startLaunchFlow();
        return { status, launches: () => vi.mocked(runLaunchFlow).mock.calls.length, onReady };
    }
    const boundKey = async (keyValid: boolean) => {
        const { boundAccountDir } = await import("../flows/launch-flow");
        vi.mocked(boundAccountDir).mockResolvedValue({ key: true, keyValid });
        hub.agentDefinitionId = "def-1";
    };

    it("launches once the key is good again, and only once", async () => {
        await boundKey(true);
        await createRoot(async (dispose) => {
            const { status, launches, onReady } = await stoppedOnKey();
            expect(launches()).toBe(1);
            expect(await status.recheckAuthAfterBind()).toBe(true);
            await vi.waitFor(() => expect(onReady).toHaveBeenCalledTimes(1));
            expect(await status.recheckAuthAfterBind()).toBe(true);
            expect(launches()).toBe(2);
            dispose();
        });
    });

    it("stays stopped while the key is still rejected", async () => {
        await boundKey(false);
        await createRoot(async (dispose) => {
            const { status, launches } = await stoppedOnKey();
            expect(await status.recheckAuthAfterBind()).toBe(false);
            expect(launches()).toBe(1);
            dispose();
        });
    });

    it("leaves a container agent's starter prompt to that launch when another account is picked", async () => {
        hub.agentDefinitionId = "def-1";
        hub.agentMode = "container";
        await createRoot(async (dispose) => {
            const { status, onReady } = await stoppedOnKey();
            await status.bindExistingAccount({ id: "acct-2", name: "other" } as any);
            expect(onReady).not.toHaveBeenCalled();
            expect(await status.recheckAuthAfterBind()).toBe(true);
            await vi.waitFor(() => expect(onReady).toHaveBeenCalledTimes(1));
            dispose();
        });
    });
});
