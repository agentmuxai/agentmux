// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for runProviderLogin (retro-headless-login-browser-open-2026-07-20,
 * PLAN_LOGIN_SINGLE_PATH_CONSOLIDATION_2026_07_20.md §7).
 *
 * Pins the three-tier fallback that replaced the old "no URL captured ->
 * dead end, go click a different button" behavior of /login and
 * "Login Again": URL-capture, then a real terminal window polled for the
 * resulting credential — with real-account registration on success.
 * "Single point, not global": the credential must land in a real
 * IdentityAccount's own dir, not the shared default one. (A middle tier that
 * copied the user's personal ~/.claude was removed 2026-08-31 — see
 * docs/analysis/ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md #3.)
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    runCliLogin: vi.fn(),
    checkCliAuth: vi.fn(),
    cancelCliLogin: vi.fn(),
    getCliLoginStatus: vi.fn(),
    openPane: vi.fn(),
    openLoginTerminal: vi.fn(),
    getObject: vi.fn(),
    setProviderAuth: vi.fn(),
    ensureAccountDir: vi.fn(),
    upsertIdentityAccount: vi.fn(),
    identityAccountSignedIn: vi.fn(),
    linkAgentIdentity: vi.fn(),
    setMeta: vi.fn(),
    checkCliAuthCommand: vi.fn(),
}));

vi.mock("@/app/store/global", () => ({
    getSettingsKeyAtom: () => () => undefined,
    getApi: () => ({
        runCliLogin: hub.runCliLogin,
        checkCliAuth: hub.checkCliAuth,
        cancelCliLogin: hub.cancelCliLogin,
        getCliLoginStatus: hub.getCliLoginStatus,
        setProviderAuth: hub.setProviderAuth,
    }),
}));
// A sign-in terminal is a pane (never a window of the system's terminal): `openLoginTerminal` records what it was asked to run.
vi.mock("@/app/store/block-layout-actions", () => ({
    createBlock: async ({ meta }: { meta: Record<string, any> }) => {
        await hub.openLoginTerminal(meta.cmd, meta["cmd:args"], meta["cmd:env"]);
        return "blk";
    },
}));
vi.mock("@/app/store/services", () => ({ ObjectService: { GetObject: (...a: unknown[]) => hub.getObject(...a) } }));
vi.mock("./open-oauth-pane", () => ({ openOAuthBrowserPane: hub.openPane }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        EnsureAccountDirCommand: (...args: unknown[]) => hub.ensureAccountDir(...args),
        UpsertIdentityAccountCommand: (...args: unknown[]) => hub.upsertIdentityAccount(...args),
        IdentityAccountSignedInCommand: (...args: unknown[]) => hub.identityAccountSignedIn(...args),
        LinkAgentIdentityCommand: (...args: unknown[]) => hub.linkAgentIdentity(...args),
        SetMetaCommand: (...args: unknown[]) => hub.setMeta(...args),
        CheckCliAuthCommand: (...args: unknown[]) => hub.checkCliAuthCommand(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (kind: string, id: string) => `${kind}:${id}`,
    // The pane's env as the launch left it: the login must keep it
    // (REPORT_FORK_AGENT_ISOLATION_2026_10_12.md F2).
    getObjectValue: () => ({ meta: { "cmd:env": { AGENTMUX_AGENT_ID: "loap" } } }),
    getMuxObjectAtom: () => () => ({ meta: { "cmd:cwd": "/work" } }),
}));

import { PROVIDERS } from "../providers";
import { loginBackend } from "./login-backend";
import { runProviderLogin as runProviderLoginImpl } from "./run-provider-login";

// Existing tier-3 tests model the explicit terminal action. Keep that intent
// explicit without rewriting every fixture; browser-only regressions opt out
// below.
const runProviderLogin = (params: Parameters<typeof runProviderLoginImpl>[0]) =>
    runProviderLoginImpl({ allowTerminalFallback: true, ...params });

const claude = {
    id: "claude",
    authLoginCommand: ["auth", "login"],
    authConfigDirEnvVar: "CLAUDE_CONFIG_DIR",
    authCheckCommand: ["auth", "status"],
    requiresLoginTty: true,
} as any;

const codex = {
    id: "codex",
    authLoginCommand: ["login"],
    authConfigDirEnvVar: "CODEX_HOME",
    authCheckCommand: ["auth", "status"],
} as any;

const agy = {
    id: "agy",
    authLoginCommand: ["acp", "--login"],
    authConfigDirEnvVar: "AGENTMUX_AGY_HOME",
    authCheckCommand: ["usage"],
    authType: "cli-managed",
    requiresLoginTty: true,
} as any;

const MINTED = { accountId: "acct-new", dir: "C:/agentmux/identities/acct-new/claude" };

beforeEach(() => {
    hub.runCliLogin.mockReset();
    hub.checkCliAuth.mockReset();
    hub.cancelCliLogin.mockReset().mockResolvedValue(undefined);
    hub.getCliLoginStatus.mockReset().mockResolvedValue({ active: false, credential_changed: true });
    hub.openPane.mockReset().mockResolvedValue("pane");
    hub.openLoginTerminal.mockReset().mockResolvedValue(undefined);
    hub.getObject.mockReset().mockResolvedValue({});
    hub.setProviderAuth.mockReset().mockResolvedValue(undefined);
    hub.ensureAccountDir.mockReset().mockResolvedValue(MINTED);
    hub.upsertIdentityAccount.mockReset().mockResolvedValue({});
    hub.identityAccountSignedIn.mockReset().mockResolvedValue({ cleared: 0 });
    hub.linkAgentIdentity.mockReset().mockResolvedValue(undefined);
    hub.setMeta.mockReset().mockResolvedValue(undefined);
    // Default: the login completes and the CLI reports authenticated on the
    // first poll. Tests that exercise the not-yet / never-authenticates paths
    // override this explicitly.
    hub.checkCliAuthCommand.mockReset().mockResolvedValue({ authenticated: true });
});
afterEach(() => {
    vi.clearAllMocks();
    vi.useRealTimers();
});

describe("runProviderLogin", () => {
    it("returns 'opened' when tier 1 captures a URL — no fallback tier runs, but the account dir is STILL minted up front and reported via onAccountRegistered (reagent P0 on #2263: a provider whose tier 1 succeeds, e.g. gemini/copilot, must still land in an isolated dir with a real account behind it)", async () => {
        hub.runCliLogin.mockResolvedValue("https://claude.ai/oauth/authorize");
        const onAccountRegistered = vi.fn();

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });

        expect(outcome).toBe("opened");
        expect(hub.ensureAccountDir).toHaveBeenCalledTimes(1);
        // Tier 1 doesn't confirm completion — so it must NOT persist/link
        // the account itself (nothing has actually logged in yet); it only
        // reports the minted (not-yet-persisted) account to the caller.
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);
        expect(hub.openLoginTerminal).not.toHaveBeenCalled();
        // Tier 1 succeeded — nothing to cancel, and no fallback tier ran
        // that could race against a still-live tier-1 child.
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });

    // A clean-up can come after a newer sign-in has started (#51161): it names its own, which the host then ignores.
    it("names this sign-in when it starts it and in every cancel", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            allowTerminalFallback: false,
            loginId: "first",
        });

        expect(hub.runCliLogin.mock.calls[0]).toContain("first");
        expect(hub.cancelCliLogin.mock.calls).toEqual([["first"]]);
    });

    it("tier 1 points the login at the minted isolated dir, not whatever authEnv the caller originally passed", async () => {
        hub.runCliLogin.mockResolvedValue("https://claude.ai/oauth/authorize");

        await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/some-other-dir" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });

        expect(hub.runCliLogin).toHaveBeenCalledWith(
            "x",
            ["auth", "login"],
            { CLAUDE_CONFIG_DIR: MINTED.dir },
            true,
            // reagent P1 on PR #2410 (second round): threaded through so
            // capture_cred_baseline checks the right provider's config-dir
            // key, not a hardcoded "CLAUDE_CONFIG_DIR".
            "CLAUDE_CONFIG_DIR",
            expect.any(String),
        );
    });

    it("falls through to tier 3 — mints a real account dir and registers the account — when tier 1 captures no URL, for claude", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.ensureAccountDir).toHaveBeenCalledWith({}, { providerId: "claude", existingAccountId: undefined });
        expect(hub.upsertIdentityAccount).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ id: MINTED.accountId, provider: "claude", kind: "oauth" }),
        );
        // A confirmed login ends the account's agents' "signed out" (#2237).
        expect(hub.identityAccountSignedIn).toHaveBeenCalledWith({}, { account_id: MINTED.accountId });
        // Claude now falls straight to tier 3 like every other provider —
        // the tier-2 seed-from-personal-~/.claude shortcut is gone.
        expect(hub.openLoginTerminal).toHaveBeenCalledTimes(1);
        // Tier 1 timed out with no URL — its abandoned CLI child must be
        // cancelled before tier 3 opens a terminal against the same dir.
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
    });

    // REMOVED 2026-08-31 — two tier-2-only tests:
    //   - "retries persistSeededAccount once on a transient failure after a
    //     successful seed" (reagent P2)
    //   - "falls through to terminal ... if persistSeededAccount fails on both
    //     attempts"
    // Both drove the removed seed-from-global tier. The SAME one-retry
    // behaviour on tier 3 is still covered by "retries persistSeededAccount
    // once on tier 3 too" further down, which is where it now matters.

    it("mints the account dir exactly once (ensureAccountDir called once, not once per tier)", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });

        expect(hub.ensureAccountDir).toHaveBeenCalledTimes(1);
    });

    it("tier 3 reuses the SAME minted account instead of minting a second one after tier 1 fails", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
        await vi.advanceTimersByTimeAsync(5_000);
        const outcome = await promise;

        expect(outcome).toBe("terminal-success");
        // Exactly one mint for the whole call, not one per tier — the same
        // MINTED.accountId/dir is what both the tier-1 attempt and tier
        // 3's terminal poll operate against.
        expect(hub.ensureAccountDir).toHaveBeenCalledTimes(1);
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(1);
        expect(hub.upsertIdentityAccount).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ id: MINTED.accountId }),
        );
    });

    it("links the new account and updates block meta when a linkTarget is given", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            linkTarget: { blockId: "block-1", agentDefinitionId: "def-1" },
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.linkAgentIdentity).toHaveBeenCalledWith({}, {
            agent_id: "def-1",
            account_id: MINTED.accountId,
            provider: "claude",
        });
        expect(hub.setMeta).toHaveBeenCalledWith({}, {
            oref: "block:block-1",
            meta: { "cmd:env": { AGENTMUX_AGENT_ID: "loap", CLAUDE_CONFIG_DIR: MINTED.dir } },
        });
    });

    it("links the account but skips the block-meta update when linkTarget has no blockId (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.3 surface 3: Connectors callers with no live pane)", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            linkTarget: { agentDefinitionId: "def-1" },
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.linkAgentIdentity).toHaveBeenCalledWith({}, {
            agent_id: "def-1",
            account_id: MINTED.accountId,
            provider: "claude",
        });
        expect(hub.setMeta).not.toHaveBeenCalled();
    });

    it("mints an account dir for a non-claude provider and points the terminal at it directly, never stripping its config-dir env var", async () => {
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });

        const outcome = await runProviderLogin({
            provider: codex,
            cliPath: "x",
            authEnv: { CODEX_HOME: "C:/auth", OTHER: "keep" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            isCancelled: () => true, // abort tier 3's poll immediately, we only care it was opened
        });

        expect(hub.ensureAccountDir).toHaveBeenCalledTimes(1); // reagent P0: used to skip minting for non-claude entirely
        // The env var is KEPT and points at the minted isolated dir — not
        // stripped the way Claude's tier 3 strips it (codex has no global
        // login to copy back from, so the login must land directly here).
        expect(hub.openLoginTerminal).toHaveBeenCalledWith("x", ["login"], { OTHER: "keep", CODEX_HOME: MINTED.dir });
        expect(outcome).toBe("terminal-timeout");
    });

    it("non-claude tier 3 success: polls CheckCliAuthCommand against the isolated dir and persists the account once authenticated", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand
            .mockResolvedValueOnce({ authenticated: false }) // first poll: not yet
            .mockResolvedValueOnce({ authenticated: true }); // second poll: user finished in the terminal

        const promise = runProviderLogin({
            provider: codex,
            cliPath: "x",
            authEnv: { CODEX_HOME: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
        await vi.advanceTimersByTimeAsync(10_000);
        const outcome = await promise;

        expect(outcome).toBe("terminal-success");
        expect(hub.checkCliAuthCommand).toHaveBeenCalledWith(
            {},
            { cli_path: "x", auth_check_args: ["auth", "status"], auth_env: { CODEX_HOME: MINTED.dir } },
            { timeout: 10000 },
        );
        expect(hub.upsertIdentityAccount).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ id: MINTED.accountId, provider: "codex" }),
        );
    });

    it("a non-claude tier-3 login that never authenticates times out cleanly instead of crashing (reagent P0: the removed seed-from-global step used to be called unconditionally and threw for non-claude providers)", async () => {
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });

        const outcome = await runProviderLogin({
            provider: codex,
            cliPath: "x",
            authEnv: { CODEX_HOME: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            isCancelled: () => true,
        });

        expect(outcome).toBe("terminal-timeout");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("falls through to tier 3 (real terminal), mints an account dir up front, and registers it once the login lands on disk", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
        await vi.advanceTimersByTimeAsync(5_000);
        const outcome = await promise;

        expect(outcome).toBe("terminal-success");
        // INVERTED 2026-08-31 — this used to assert the config-dir var was
        // STRIPPED, so Claude's terminal login landed in the user's global
        // ~/.claude and was copied back. That copy-back was a per-channel
        // isolation bypass (ANALYSIS_PER_CHANNEL_AUTH_BYPASSES_2026_08_31.md
        // #3). Claude now behaves like every other provider: the var is KEPT,
        // pointed at the minted isolated dir, so the login writes there
        // directly and nothing is ever read from the user's personal dir.
        expect(hub.openLoginTerminal).toHaveBeenCalledWith("x", ["auth", "login"], {
            CLAUDE_CONFIG_DIR: MINTED.dir,
        });
        expect(hub.upsertIdentityAccount).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ id: MINTED.accountId, provider: "claude" }),
        );
    });

    // A cli-managed CLI keeps its own login (Pi through pi-acp): no account
    // dir is minted, the terminal points pi-acp at its pi, and the CLI's own
    // check decides, with nothing to persist
    // (SPEC_PI_HARNESS_VIA_PI_ACP_2026_10_06.md).
    it("polls a cli-managed CLI's own check after its terminal login, saving no account", async () => {
        hub.ensureAccountDir.mockResolvedValue({ accountId: "", dir: "" });
        const pi = {
            id: "pi",
            authType: "cli-managed",
            authLoginCommand: ["--terminal-login"],
            authConfigDirEnvVar: "PI_CODING_AGENT_DIR",
            authCheckCommand: ["--list-models"],
        } as any;

        const outcome = await runProviderLogin({
            provider: pi,
            cliPath: "C:/cli/pi/0.0.35/node_modules/.bin/pi-acp.cmd",
            authEnv: { PI_CODING_AGENT_DIR: "C:/shared/providers/pi" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
        });

        expect(outcome).toBe("terminal-cli-signed-in");
        const terminalEnv = {
            PI_ACP_PI_COMMAND: "C:/cli/pi/0.0.35/node_modules/.bin/pi.cmd",
            PI_CODING_AGENT_DIR: "C:/shared/providers/pi",
        };
        expect(hub.openLoginTerminal).toHaveBeenCalledWith(
            "C:/cli/pi/0.0.35/node_modules/.bin/pi-acp.cmd",
            ["--terminal-login"],
            terminalEnv,
        );
        expect(hub.checkCliAuthCommand).toHaveBeenCalledWith(
            {},
            {
                cli_path: "C:/cli/pi/0.0.35/node_modules/.bin/pi-acp.cmd",
                auth_check_args: ["--list-models"],
                auth_env: terminalEnv,
            },
            { timeout: 10000 },
        );
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        expect(hub.runCliLogin).not.toHaveBeenCalled();
    });

    it("returns 'terminal-timeout' without a full 5-minute wait when cancelled", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            isCancelled: () => true,
        });

        expect(outcome).toBe("terminal-timeout");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("returns 'terminal-unavailable' when the terminal itself can't be opened (e.g. unsupported platform)", async () => {
        hub.runCliLogin.mockResolvedValue(null);
        hub.openLoginTerminal.mockRejectedValue(new Error("open_login_terminal: not yet implemented on this platform"));

        const log = vi.fn();
        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log,
        });

        expect(outcome).toBe("terminal-unavailable");
        expect(log).toHaveBeenCalledWith("auth", expect.stringMatching(/couldn't open a terminal/i), "error");
    });

    it("skipTier1 skips the headless URL-capture attempt entirely and goes straight to tier 3", async () => {

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.runCliLogin).not.toHaveBeenCalled();
        expect(hub.openPane).not.toHaveBeenCalled();
    });

    it("an OAuth provider with no check command (Grok) is still asked through its credential file, not taken as signed in when its terminal closes", async () => {
        hub.ensureAccountDir.mockResolvedValue(MINTED);
        hub.getObject.mockRejectedValue(new Error("block not found"));
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        const grok = { id: "grok", authType: "oauth", authLoginCommand: ["login"], authConfigDirEnvVar: "GROK_HOME", authCheckCommand: [], requiresLoginTty: true } as any;

        const outcome = await runProviderLogin({ provider: grok, cliPath: "grok", authEnv: {}, setAuthUrl: vi.fn(), log: vi.fn(), skipTier1: true, allowTerminalFallback: true });

        expect(outcome).toBe("terminal-closed");
        expect(hub.checkCliAuthCommand).toHaveBeenCalled();
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("a wizard sign-in with no status command (Hermes setup) is over when its terminal closes, not at once (task #49936)", async () => {
        hub.ensureAccountDir.mockResolvedValue({ accountId: "", dir: "" });
        hub.getObject.mockResolvedValueOnce({}).mockRejectedValue(new Error("block not found"));
        const hermes = {
            id: "hermes",
            authType: "cli-managed",
            authLoginCommand: ["setup"],
            authConfigDirEnvVar: "HERMES_HOME",
            authCheckCommand: [],
            requiresLoginTty: true,
        } as any;
        vi.useFakeTimers();

        const done = runProviderLogin({ provider: hermes, cliPath: "hermes", authEnv: {}, setAuthUrl: vi.fn(), log: vi.fn(), skipTier1: true, allowTerminalFallback: true });
        await vi.advanceTimersByTimeAsync(5_000);

        // Its terminal closing is all that is known: not a sign-in the CLI confirmed.
        expect(await done).toBe("terminal-wizard-ended");
        expect(hub.openLoginTerminal).toHaveBeenCalledWith("hermes", ["setup"], {});
        expect(hub.checkCliAuthCommand).not.toHaveBeenCalled();
    });

    it("an agy account's login runs in a folder of its own: the home flag and the file-storage switch go with it (task #49920)", async () => {
        hub.ensureAccountDir.mockResolvedValue({ accountId: "acct-agy", dir: "C:/agentmux/identities/acct-agy/agy" });

        const outcome = await runProviderLogin({
            provider: agy,
            cliPath: "agy",
            authEnv: {},
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
            addAccount: true,
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.openLoginTerminal).toHaveBeenCalledWith(
            "agy",
            ["acp", "--login", "--gemini-dir=C:/agentmux/identities/acct-agy/agy"],
            { AGENTMUX_AGY_HOME: "C:/agentmux/identities/acct-agy/agy", AGY_CLI_FORCE_FILE_TOKEN_STORAGE: "1" },
        );
    });

    it("reconnecting an agy account waits for a new sign-in: the rejected one's file is still there (task #49930)", async () => {
        vi.useFakeTimers();
        hub.ensureAccountDir.mockResolvedValue({ accountId: "acct-agy", dir: "C:/agentmux/identities/acct-agy/agy" });
        hub.checkCliAuthCommand
            .mockReset()
            .mockResolvedValueOnce({ authenticated: true, sign_in_stamp: "old" }) // before the pane opens
            .mockResolvedValueOnce({ authenticated: true, sign_in_stamp: "old" }) // the person is still signing in
            .mockResolvedValue({ authenticated: true, sign_in_stamp: "new" });

        const promise = runProviderLogin({
            provider: agy,
            cliPath: "agy",
            authEnv: {},
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
            existingAccountId: "acct-agy",
        });
        await vi.advanceTimersByTimeAsync(0);
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(10_000);

        expect(await promise).toBe("terminal-success");
        expect(hub.checkCliAuthCommand).toHaveBeenCalledTimes(3);
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(1);
    });

    const reconnectAgy = () =>
        runProviderLogin({
            provider: agy,
            cliPath: "agy",
            authEnv: {},
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
            existingAccountId: "acct-agy",
        });

    it("an agy reconnect whose pane is closed with the old sign-in still there says nothing new was made (task #49930)", async () => {
        vi.useFakeTimers();
        hub.ensureAccountDir.mockResolvedValue({ accountId: "acct-agy", dir: "C:/agentmux/identities/acct-agy/agy" });
        hub.checkCliAuthCommand.mockReset().mockResolvedValue({ authenticated: true, sign_in_stamp: "old" });
        hub.getObject.mockRejectedValue(new Error("block not found")); // the person closed the pane

        const promise = reconnectAgy();
        await vi.advanceTimersByTimeAsync(10_000);

        expect(await promise).toBe("terminal-unchanged");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("an agy reconnect whose starting sign-in could not be read takes the first answer as it, not as success", async () => {
        vi.useFakeTimers();
        hub.ensureAccountDir.mockResolvedValue({ accountId: "acct-agy", dir: "C:/agentmux/identities/acct-agy/agy" });
        hub.checkCliAuthCommand
            .mockReset()
            .mockRejectedValueOnce(new Error("timeout")) // the read before the pane opens
            .mockResolvedValueOnce({ authenticated: true, sign_in_stamp: "old" })
            .mockResolvedValueOnce({ authenticated: true, sign_in_stamp: "old" })
            .mockResolvedValue({ authenticated: true, sign_in_stamp: "new" });

        const promise = reconnectAgy();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(10_000);

        expect(await promise).toBe("terminal-success");
        expect(hub.checkCliAuthCommand).toHaveBeenCalledTimes(4);
    });

    it("an agy agent's own sign-in panel stays the machine's agy login: no folder is made, the command is as it was (task #49920)", async () => {
        const outcome = await runProviderLogin({
            provider: agy,
            cliPath: "agy",
            authEnv: {},
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            skipTier1: true,
            allowTerminalFallback: true,
        });

        expect(hub.ensureAccountDir).not.toHaveBeenCalled();
        expect(outcome).toBe("terminal-cli-signed-in");
        expect(hub.openLoginTerminal).toHaveBeenCalledWith("agy", ["acp", "--login"], {});
    });

    it("reagent P1: fires onTierChange({tier: 'fallback'}) once tier 1 fails, so a caller's stale URL-capture countdown doesn't freeze while tier 3 (up to 5 more minutes) takes over", async () => {
        hub.runCliLogin.mockResolvedValue(null); // tier 1: no URL captured
        const onTierChange = vi.fn();

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onTierChange,
            allowTerminalFallback: true,
        });

        expect(outcome).toBe("terminal-success");
        expect(onTierChange).toHaveBeenCalledWith({ tier: "fallback" });
        // Tier 3 opened a terminal, so a "polling" event MUST follow the
        // fallback one (tier 2, which used to resolve before any terminal
        // opened, no longer exists).
        expect(onTierChange).toHaveBeenCalledWith(expect.objectContaining({ tier: "polling" }));
    });

    it("does not open a terminal when normal browser login captures no URL", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: agy,
            cliPath: "agy",
            authEnv: {},
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            allowTerminalFallback: false,
        });

        expect(outcome).toBe("browser-unavailable");
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
        expect(hub.openLoginTerminal).not.toHaveBeenCalled();
    });

    it("reagent P1: fires onTierChange({tier: 'polling', deadlineMs}) once the terminal actually opens, with a live ~5-minute deadline matching the real poll timeout", async () => {
        vi.useFakeTimers();
        const before = Date.now();
        hub.runCliLogin.mockResolvedValue(null);
        const onTierChange = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onTierChange,
            allowTerminalFallback: true,
        });
        await vi.advanceTimersByTimeAsync(5_000);
        await promise;

        expect(onTierChange).toHaveBeenCalledWith({ tier: "fallback" });
        const pollingCall = onTierChange.mock.calls.find((c) => c[0].tier === "polling");
        expect(pollingCall).toBeDefined();
        const { deadlineMs } = pollingCall![0];
        // Matches pollForCliAuthReady's own default timeoutMs (5 min) — if
        // that default ever changes, this assertion should move with it.
        expect(deadlineMs).toBeGreaterThanOrEqual(before + 5 * 60 * 1000 - 1000);
        expect(deadlineMs).toBeLessThanOrEqual(before + 5 * 60 * 1000 + 1000);
    });

    it("ends the wait within seconds when the person closes the sign-in terminal, instead of running out the five minutes", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        // srv finds the pane open for two looks, then gone.
        hub.getObject.mockResolvedValueOnce({}).mockResolvedValueOnce({}).mockRejectedValue(new Error("block not found"));
        const onTierChange = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onTierChange,
        });
        await vi.advanceTimersByTimeAsync(10_000);

        // Resolved long before the five-minute deadline, and not as a timeout.
        await expect(promise).resolves.toBe("terminal-closed");
        // Each look asks srv about the pane this sign-in opened.
        expect(hub.getObject).toHaveBeenCalledWith("block:blk");
        expect(hub.openLoginTerminal).toHaveBeenCalledTimes(1);
    });

    it("a pane srv cannot answer about (any failure but \"not found\") is not taken for closed", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        hub.getObject.mockRejectedValue(new Error("rpc timed out"));

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
        let settled = false;
        void promise.then(() => (settled = true));
        await vi.advanceTimersByTimeAsync(60_000);
        expect(settled).toBe(false);
        await vi.advanceTimersByTimeAsync(5 * 60_000);
        await expect(promise).resolves.toBe("terminal-timeout");
    });

    it("existingAccountId is threaded through to tier 3's account minting — reconnects the SAME account instead of minting a new one (reagent P1: retries were orphaning a new account every time)", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            existingAccountId: "acct-existing",
        });

        expect(hub.ensureAccountDir).toHaveBeenCalledWith(
            {},
            { providerId: "claude", existingAccountId: "acct-existing" },
        );
    });

    it("existingAccountId is threaded through to tier 3's account minting too", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            existingAccountId: "acct-existing",
        });
        await vi.advanceTimersByTimeAsync(5_000);
        await promise;

        expect(hub.ensureAccountDir).toHaveBeenCalledWith(
            {},
            { providerId: "claude", existingAccountId: "acct-existing" },
        );
    });

    it("onAccountRegistered fires with the account id + dir on tier 3 success — before finalizeAccount, so a caller can rebuild its own authEnv to recheck the NEW dir (reagent P0: a caller's stale authEnv otherwise reports authenticated:false right after a successful login)", async () => {
        hub.runCliLogin.mockResolvedValue(null);
        const onAccountRegistered = vi.fn();

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });

        expect(outcome).toBe("terminal-success");
        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);
    });

    it("onAccountRegistered fires on tier 3 success too, and NOT at all if persistSeededAccount fails", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        const onAccountRegistered = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });
        await vi.advanceTimersByTimeAsync(5_000);
        await promise;

        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);

        onAccountRegistered.mockClear();
        hub.identityAccountSignedIn.mockClear();
        // Rejects on BOTH attempts — tier 3 retries once (reagent P2,
        // a safety net against a transient persist hiccup), so a single-rejection
        // mock would now succeed on the retry and fire onAccountRegistered.
        hub.upsertIdentityAccount.mockRejectedValue(new Error("db error"));

        const promise2 = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });
        await vi.advanceTimersByTimeAsync(5_000);
        await promise2;
        expect(onAccountRegistered).not.toHaveBeenCalled();
        expect(hub.identityAccountSignedIn).not.toHaveBeenCalled();
    });

    it("retries persistSeededAccount once on a transient failure after terminal-success is detected (reagent P2)", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        hub.upsertIdentityAccount
            .mockRejectedValueOnce(new Error("transient RPC error"))
            .mockResolvedValueOnce({});
        const onAccountRegistered = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });
        await vi.advanceTimersByTimeAsync(5_000);
        const outcome = await promise;

        expect(outcome).toBe("terminal-success");
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(2);
        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);
    });

    it("onAccountRegistered fires on non-claude tier 3 success too", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(null);
        hub.checkCliAuthCommand
            .mockResolvedValueOnce({ authenticated: false })
            .mockResolvedValueOnce({ authenticated: true });
        const onAccountRegistered = vi.fn();

        const promise = runProviderLogin({
            provider: codex,
            cliPath: "x",
            authEnv: { CODEX_HOME: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            onAccountRegistered,
        });
        await vi.advanceTimersByTimeAsync(10_000);
        await promise;

        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);
    });
});

// The awaited in-app login session (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md
// §3.1): with `awaitTier1Completion`, a tier-1 URL capture doesn't return
// "opened" — the call stays alive as the session, polling for the login child
// exiting AND credential material landing in the minted isolated dir, then
// persists+links the account itself and resolves "inapp-success"/
// "inapp-timeout". The URL the pinned Claude CLI (2.1.198+) actually prints is
// used throughout; host-side capture of that URL (incl. OSC-8-wrapped) is
// pinned separately in cli_login.rs's extract_url_claude_authorize_tests.
describe("runProviderLogin — awaited in-app session (awaitTier1Completion)", () => {
    const CLAUDE_AUTHORIZE_URL =
        "https://claude.com/cai/oauth/authorize?code=true&client_id=abc&code_challenge=xyz&state=st";

    it("returns 'inapp-success' once the login child has exited and the credential is present — persists and links the account itself, reaps the child, and never touches tiers 2/3", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: true }); // child exited, credential written
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true }); // credential landed
        const onAccountRegistered = vi.fn();
        const setAuthUrl = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl,
            log: vi.fn(),
            awaitTier1Completion: true,
            onAccountRegistered,
            linkTarget: { blockId: "block-1", agentDefinitionId: "def-1" },
        });
        await vi.advanceTimersByTimeAsync(2_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-success");
        // The captured URL was surfaced for the caller's auth-url UI.
        expect(setAuthUrl).toHaveBeenCalledWith(CLAUDE_AUTHORIZE_URL);
        // The completion poll asked the CLI about the MINTED isolated dir.
        expect(hub.checkCliAuthCommand).toHaveBeenCalledWith(
            {},
            { cli_path: "x", auth_check_args: ["auth", "status"], auth_env: { CLAUDE_CONFIG_DIR: MINTED.dir } },
            { timeout: 10000 },
        );
        // Persisted + linked HERE (unlike the legacy "opened" contract,
        // where the caller does this via persistAndLinkAccount).
        expect(hub.upsertIdentityAccount).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ id: MINTED.accountId, provider: "claude", kind: "oauth" }),
        );
        expect(hub.linkAgentIdentity).toHaveBeenCalledWith({}, {
            agent_id: "def-1",
            account_id: MINTED.accountId,
            provider: "claude",
        });
        expect(onAccountRegistered).toHaveBeenCalledWith(MINTED.accountId, MINTED.dir);
        // Child reaped on the way out (idempotent host call), and no
        // fallback tier ever ran.
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
        expect(hub.openLoginTerminal).not.toHaveBeenCalled();
    });

    it("completion requires the CHILD EXIT, not just a positive credential probe — a reconnect into an existing dir whose stale token reports 'authenticated' must NOT complete (or reap the child) while the login is still running", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        // Stale-credential reconnect: the auth probe says "authenticated"
        // from tick 1 (present-but-expired token — force-login.ts's
        // documented false positive), but the login child is still alive
        // for two ticks before finishing.
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true });
        hub.getCliLoginStatus
            .mockResolvedValueOnce({ active: true, credential_changed: true })
            .mockResolvedValueOnce({ active: true, credential_changed: true })
            .mockResolvedValueOnce({ active: false, credential_changed: true });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            existingAccountId: "acct-existing",
        });
        await vi.advanceTimersByTimeAsync(6_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-success");
        // Three status probes = it genuinely waited for the child to exit
        // instead of trusting the first "authenticated" tick.
        expect(hub.getCliLoginStatus).toHaveBeenCalledTimes(3);
    });

    it("reagent P1 on PR #2410: a reconnect whose child crashes instantly must NOT report success off the OLD stale-but-still-shaped credential — completion also requires credential_changed", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        // The reconnect's stale token already on disk BEFORE this attempt
        // started reports "authenticated" throughout — present-but-expired
        // tokens don't fail this local presence check (force-login.ts's
        // documented false positive) — but the child dies on tick 1 without
        // ever touching the credential file, so credential_changed stays
        // false the whole time.
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true });
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: false });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            existingAccountId: "acct-existing",
        });
        // The same grace after the first child-gone observation as the "no credential ever landing" case.
        await vi.advanceTimersByTimeAsync(24_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-ended");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("reagent P1 on PR #2410 (second round): a FRESH mint whose credential_changed never flips true (macOS Keychain-backed Claude login — no .credentials.json ever appears) still succeeds, because it wasn't authenticated before this attempt started", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        // Never authenticated before (fresh mint) — the upfront probe
        // captures this — and the login writes to the macOS Keychain, so
        // credential_changed (file-mtime based) stays false throughout.
        hub.checkCliAuthCommand
            .mockResolvedValueOnce({ authenticated: false }) // upfront capture
            .mockResolvedValue({ authenticated: true }); // after the child exits
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: false, generation: 1 });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });
        await vi.advanceTimersByTimeAsync(2_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-success");
    });

    it("reagent P1 on PR #2410 (second round): a RECONNECT that was already authenticated before this attempt started still requires credential_changed — the Keychain fallback only covers the not-previously-authenticated case", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        // Already authenticated before this attempt (stale reconnect) —
        // the upfront probe captures THAT — and credential_changed never
        // flips true (crashed child, or the same macOS Keychain gap).
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true });
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: false, generation: 1 });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            existingAccountId: "acct-existing",
        });
        await vi.advanceTimersByTimeAsync(24_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-ended");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("reagent P2 on PR #2410 (second round): captures the login generation BEFORE the first poll delay — a supersede during that very first sleep is still detected, not attributed to this attempt", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        hub.getCliLoginStatus
            // Upfront capture, BEFORE any sleep — establishes generation 5
            // as this attempt's own, before another surface can supersede.
            .mockResolvedValueOnce({ active: true, credential_changed: true, generation: 5 })
            // First in-loop read, AFTER the first sleep — a different
            // surface has already superseded by generation 6.
            .mockResolvedValueOnce({ active: false, credential_changed: true, generation: 6 });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });
        await vi.advanceTimersByTimeAsync(2_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-timeout");
        // The whole point: must not reap a login that isn't this attempt's.
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });

    it("fails fast with 'inapp-ended' (not a timeout) when the child exits WITHOUT a credential ever landing (login crashed/failed) — after grace re-checks, well before the full window", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: false });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });
        // The grace after the first child-gone observation (20 s) is nowhere near the 5-minute window.
        await vi.advanceTimersByTimeAsync(24_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-ended");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
        // No automatic tier 3 fallback — the user already has the URL.
        expect(hub.openLoginTerminal).not.toHaveBeenCalled();
    });

    it("keeps waiting after the child is gone, and completes when the credential is written 10 s later (a CLI that writes after its login process exits)", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: true });
        let written = false;
        hub.checkCliAuthCommand.mockImplementation(async () => ({ authenticated: written }));

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });
        // Past the old 6 s cut-off, still no credential: not ended yet.
        await vi.advanceTimersByTimeAsync(10_000);
        written = true;
        await vi.advanceTimersByTimeAsync(4_000);
        const outcome = await promise;

        expect(outcome).not.toBe("inapp-ended");
        expect(outcome).not.toBe("inapp-timeout");
    });

    it("returns 'inapp-timeout' promptly when cancelled, reaping the child", async () => {
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            isCancelled: () => true,
        });

        expect(outcome).toBe("inapp-timeout");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
    });

    it("feature-gate: when NO URL is captured within the window (older CLI, ≤2.1.183 behavior), falls through to tier 3 exactly as without the flag — the in-app wait never starts", async () => {
        hub.runCliLogin.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });

        expect(outcome).toBe("terminal-success");
        expect(hub.getCliLoginStatus).not.toHaveBeenCalled();
    });

    it("fires onTierChange({tier:'inapp-waiting', deadlineMs}) when the awaited session starts, so a caller's phase line can show a live deadline", async () => {
        vi.useFakeTimers();
        const before = Date.now();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: true });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true });
        const onTierChange = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            onTierChange,
        });
        await vi.advanceTimersByTimeAsync(2_000);
        await promise;

        const call = onTierChange.mock.calls.find((c) => c[0].tier === "inapp-waiting");
        expect(call).toBeDefined();
        const { deadlineMs } = call![0];
        expect(deadlineMs).toBeGreaterThanOrEqual(before + 5 * 60 * 1000 - 1000);
        expect(deadlineMs).toBeLessThanOrEqual(before + 5 * 60 * 1000 + 1000);
    });

    it("persist failure on both attempts still resolves 'inapp-success' (credential is genuinely on disk) but does NOT fire onAccountRegistered — callers gate their success messaging on that, same as the terminal-success contract", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: false, credential_changed: true });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: true });
        hub.upsertIdentityAccount.mockRejectedValue(new Error("db error"));
        const onAccountRegistered = vi.fn();
        const log = vi.fn();

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log,
            awaitTier1Completion: true,
            onAccountRegistered,
        });
        await vi.advanceTimersByTimeAsync(2_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-success");
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(2); // one retry
        expect(onAccountRegistered).not.toHaveBeenCalled();
        expect(log).toHaveBeenCalledWith(
            "auth",
            expect.stringMatching(/couldn't save the account record/i),
            "error",
        );
    });

    it("downgrades to the legacy 'opened' contract when the account-dir mint failed — no isolated dir to poll or persist against", async () => {
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.ensureAccountDir.mockResolvedValue(null);

        const outcome = await runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });

        expect(outcome).toBe("opened");
        expect(hub.getCliLoginStatus).not.toHaveBeenCalled();
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("codex P2 on PR #2410: when a DIFFERENT surface's login supersedes this one mid-poll (host generation advances), does not call cancelCliLogin — that would kill the newer, unrelated login instead of reaping this one", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(CLAUDE_AUTHORIZE_URL);
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        hub.getCliLoginStatus
            // First read establishes this poll's own baseline generation.
            .mockResolvedValueOnce({ active: true, credential_changed: true, generation: 5 })
            // A different surface starts a new login — host generation
            // advances. From here on, active/credential_changed describe
            // THAT newer child, not this poll's own.
            .mockResolvedValueOnce({ active: false, credential_changed: true, generation: 6 });

        const promise = runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
        });
        await vi.advanceTimersByTimeAsync(4_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-timeout");
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
        // The whole point: must NOT reap a login that isn't this attempt's.
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });
});

// The sign-in reached the code but the CLI could not keep it (macOS with no login keychain): the person is told
// what happened, not that they were too slow.
describe("runProviderLogin — a sign-in that cannot be stored", () => {
    const URL = "https://claude.com/cai/oauth/authorize?code=true&client_id=abc&code_challenge=xyz&state=st";
    const run = (isCancelled?: () => boolean) =>
        runProviderLogin({
            provider: claude,
            cliPath: "x",
            authEnv: { CLAUDE_CONFIG_DIR: "C:/auth" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
            awaitTier1Completion: true,
            isCancelled,
        });

    it("says 'inapp-no-keychain' at once when the first check finds no login keychain, and reaps the child", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: true, credential_changed: false, generation: 1 });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false, store_problem: "no-default-keychain" });

        const promise = run();
        await vi.advanceTimersByTimeAsync(0);
        const outcome = await promise;

        expect(outcome).toBe("inapp-no-keychain");
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("does not report it, or reap anything, when another surface's login took over while the check was away", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        hub.getCliLoginStatus
            .mockResolvedValueOnce({ active: true, credential_changed: false, generation: 5 })
            .mockResolvedValueOnce({ active: true, credential_changed: false, generation: 6 });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false, store_problem: "no-default-keychain" });

        const promise = run();
        await vi.advanceTimersByTimeAsync(0);
        const outcome = await promise;

        expect(outcome).toBe("inapp-timeout");
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });

    it("says 'inapp-unfinished' when the code was sent and the login is still alive a minute later, not 'timeout'", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: true, credential_changed: false, generation: 1 });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });

        const promise = run();
        await vi.advanceTimersByTimeAsync(4_000);
        await loginBackend().submitCode("claude", "the-code");
        expect(hub.setProviderAuth).toHaveBeenCalledWith("claude", "the-code");
        await vi.advanceTimersByTimeAsync(18_000);
        await vi.advanceTimersByTimeAsync(4_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-unfinished");
        expect(hub.cancelCliLogin).toHaveBeenCalledTimes(1);
    });

    it("does not call a login unfinished, or reap it, when another surface's login took over after the code", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        let generation = 1;
        let codeSentAt = Infinity;
        hub.getCliLoginStatus.mockImplementation(async () => ({ active: true, credential_changed: false, generation }));
        // Another window starts its login while the check that would call this one unfinished is away.
        hub.checkCliAuthCommand.mockImplementation(async () => {
            if (Date.now() - codeSentAt >= 20_000) generation = 2;
            return { authenticated: false };
        });

        const promise = run();
        await vi.advanceTimersByTimeAsync(4_000);
        await loginBackend().submitCode("claude", "the-code");
        codeSentAt = Date.now();
        await vi.advanceTimersByTimeAsync(22_000);
        const outcome = await promise;

        expect(outcome).toBe("inapp-timeout");
        expect(hub.cancelCliLogin).not.toHaveBeenCalled();
    });

    it("keeps waiting for a person who has not sent a code, however long the authorize page takes", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: true, credential_changed: false, generation: 1 });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        let cancelled = false;

        const promise = run(() => cancelled);
        await vi.advanceTimersByTimeAsync(120_000);
        cancelled = true;
        await vi.advanceTimersByTimeAsync(2_000);

        expect(await promise).toBe("inapp-timeout");
    });

    it("forgets a code from an earlier login when a new one starts", async () => {
        vi.useFakeTimers();
        hub.runCliLogin.mockResolvedValue(URL);
        hub.getCliLoginStatus.mockResolvedValue({ active: true, credential_changed: false, generation: 1 });
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        await loginBackend().submitCode("claude", "old-code");
        let cancelled = false;

        const promise = run(() => cancelled);
        await vi.advanceTimersByTimeAsync(90_000);
        cancelled = true;
        await vi.advanceTimersByTimeAsync(2_000);

        expect(await promise).toBe("inapp-timeout");
    });
});

describe("runProviderLogin, a harness with no sign-in command (Gemini CLI)", () => {
    const run = () =>
        runProviderLogin({
            provider: PROVIDERS.gemini,
            cliPath: "gemini",
            authEnv: { GEMINI_API_KEY: "vault:k" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
    const startsNothing = () => {
        expect(hub.runCliLogin).not.toHaveBeenCalled();
        expect(hub.openLoginTerminal).not.toHaveBeenCalled();
    };

    it("starts nothing and saves no account when there is no key", async () => {
        hub.checkCliAuthCommand.mockResolvedValue({ authenticated: false });
        expect(await run()).toBe("no-sign-in");
        startsNothing();
        expect(hub.upsertIdentityAccount).not.toHaveBeenCalled();
    });

    it("starts nothing and saves the account when a key is there", async () => {
        expect(await run()).toBe("inapp-success");
        startsNothing();
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(1);
    });

    it("tells the check the agent's folder, so a project's .env is seen, and never a key's value", async () => {
        await runProviderLogin({
            provider: PROVIDERS.gemini,
            cliPath: "gemini",
            authEnv: { GEMINI_API_KEY: "secret-value", UNRELATED: "x" },
            linkTarget: { blockId: "block-1", agentDefinitionId: "agent-1" },
            setAuthUrl: vi.fn(),
            log: vi.fn(),
        });
        expect(hub.checkCliAuthCommand.mock.calls[0][1].auth_env).toEqual({
            GEMINI_API_KEY: "set",
            GEMINI_CLI_HOME: MINTED.dir,
            AGENTMUX_CHECK_CWD: "/work",
        });
    });

    it("does not call it signed out when the check can't tell", async () => {
        hub.checkCliAuthCommand.mockRejectedValue(new Error("can't tell"));
        expect(await run()).toBe("inapp-success");
        startsNothing();
        expect(hub.upsertIdentityAccount).toHaveBeenCalledTimes(1);
    });
});
