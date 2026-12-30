// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pins the no-auto-login fix: runLaunchFlow's Phase 2 must NEVER call
 * runProviderLogin (or open a browser/terminal) on its own. Before this
 * fix, an unauthenticated agent's mount-time flow silently launched a
 * login attempt with no click and no way to decline — this is the exact
 * behavior the user reported as broken across multiple test rounds
 * ("it will launch the browser immediately without my clicking login").
 * The flow must instead post a notification, set a terminal phase
 * (first-login / auth-expired), and return "auth_failed" immediately —
 * an actual login only ever starts from the user's own click on the
 * "Log in" button (agent-view.tsx), wired to relogin() in
 * useAgentControllerStatus.ts, not from this function. See
 * docs/specs/SPEC_AGENT_PANE_AUTH_NOTIFICATIONS_2026_07_26.md §8 Q6.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    resolveCli: vi.fn(),
    setMeta: vi.fn(),
    checkCliAuth: vi.fn(),
    listAgentIdentities: vi.fn(),
    getIdentityAccount: vi.fn(),
    controllerResync: vi.fn(),
    getControllerStatus: vi.fn(),
    cancelCliLogin: vi.fn(),
    ensureCapability: vi.fn(),
    getCapability: vi.fn(),
    muxEventSubscribe: vi.fn(),
    getMuxObjectAtom: vi.fn(),
    getObjectValue: vi.fn(),
    agentInput: vi.fn(),
    getAgentContent: vi.fn(),
}));

vi.mock("@/app/errors/translate", () => ({
    translateError: (err: any) => ({ title: "Error", message: err?.message ?? String(err), retry: null }),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ResolveCliCommand: (...args: unknown[]) => hub.resolveCli(...args),
        SetMetaCommand: (...args: unknown[]) => hub.setMeta(...args),
        CheckCliAuthCommand: (...args: unknown[]) => hub.checkCliAuth(...args),
        ListAgentIdentitiesCommand: (...args: unknown[]) => hub.listAgentIdentities(...args),
        GetIdentityAccountCommand: (...args: unknown[]) => hub.getIdentityAccount(...args),
        ControllerResyncCommand: (...args: unknown[]) => hub.controllerResync(...args),
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        GetAgentContentCommand: (...args: unknown[]) => hub.getAgentContent(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/toolchain-capabilities", () => ({
    ensureCapability: (...args: unknown[]) => hub.ensureCapability(...args),
    getCapability: (...args: unknown[]) => hub.getCapability(...args),
}));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = { muxEventSubscribe: (...args: unknown[]) => hub.muxEventSubscribe(...args) };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { InstallProgress: "install_progress" } }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (kind: string, id: string) => `${kind}:${id}`,
    getMuxObjectAtom: (...args: unknown[]) => hub.getMuxObjectAtom(...args),
    getObjectValue: (...args: unknown[]) => hub.getObjectValue(...args),
}));
vi.mock("@/app/store/services", () => ({
    BlockService: { GetControllerStatus: (...args: unknown[]) => hub.getControllerStatus(...args) },
}));
vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/global", () => ({
    getApi: () => ({ cancelCliLogin: hub.cancelCliLogin }),
    staticTabId: () => "tab-1",
}));

import { PROVIDERS } from "../providers";
import { beginAgentOpen, finishAgentOpen, openTraceEnv, resetAgentOpenTracesForTests } from "../open-trace";
import { RUNTIME_CHECK_ATTEMPTS, RUNTIME_CHECK_RETRY_MS, boundAccountDir, runLaunchFlow } from "./launch-flow";

const claude = {
    id: "claude",
    displayName: "Claude",
    cliCommand: "claude",
    authCheckCommand: ["auth", "status"],
    authLoginCommand: ["auth", "login"],
    authType: "oauth",
    authConfigDirEnvVar: "CLAUDE_CONFIG_DIR",
    baseUrlEnvVar: "ANTHROPIC_BASE_URL",
    requiresLoginTty: true,
    // No headlessLoginUrlUnsupported: mirrors the real catalog since
    // SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.2 dropped it for Claude
    // (2.1.198+ prints the authorize URL). Inert for these tests either way —
    // launch-flow no longer auto-logins (login starts only from the user's
    // own click), so no tier-1 decision is ever made here.
} as any;

beforeEach(() => {
    hub.getObjectValue.mockReset();
    hub.resolveCli.mockReset().mockResolvedValue({ cli_path: "x", source: "found", version: "1.0" });
    hub.setMeta.mockReset().mockResolvedValue(undefined);
    hub.checkCliAuth.mockReset().mockResolvedValue({ authenticated: false });
    hub.listAgentIdentities.mockReset().mockResolvedValue([]);
    hub.getIdentityAccount.mockReset().mockResolvedValue({ id: "unused", secret_ref: { backend: "env", env_var: "UNUSED" } });
    hub.controllerResync.mockReset().mockResolvedValue(undefined);
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    hub.getControllerStatus.mockReset().mockResolvedValue({ shellprocstatus: "init" });
    hub.cancelCliLogin.mockReset().mockResolvedValue(undefined);
    hub.ensureCapability.mockReset().mockResolvedValue(undefined);
    hub.getCapability.mockReset().mockReturnValue({ status: "available" });
    hub.muxEventSubscribe.mockReset().mockReturnValue(() => {});
    // Default: a brand-new agent that has never resolved its CLI before
    // (no "cmd" in meta) — see the first-login vs auth-expired tests below
    // for the "has run before" case.
    hub.getMuxObjectAtom.mockReset().mockReturnValue(() => ({ meta: { agentMode: "host", agentId: "agent-1" } }));
});
afterEach(() => {
    vi.clearAllMocks();
});

describe("runLaunchFlow — no auto-login on Phase 2", () => {
    it("returns auth_failed immediately on an unauthenticated first-ever login, without opening anything", async () => {
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
        });

        expect(result).toBe("auth_failed");
        expect(phases).toEqual(["resolving-cli", "checking-auth", "first-login"]);
        // No login attempt of any kind — no terminal-opening / polling phases.
        expect(phases).not.toContain("opening-login-terminal");
        expect(phases).not.toContain("waiting-for-login-link");
        expect(phases).not.toContain("waiting-for-login-completion");
        expect(notices[0].style).toBe("info");
        expect(notices[0].text).toMatch(/sign in/i);
        // srv is told the launch is waiting for a sign-in (a message to the agent is held, not "no controller").
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ oref: "block:block-1", meta: expect.objectContaining({ "agent:launch_blocked": "sign_in" }) }),
        );
    });

    it("returns auth_failed with auth-expired (not first-login) when a real account link already exists for this agent+provider", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude", account_id: "acct-1" }]);
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
        });

        expect(result).toBe("auth_failed");
        expect(phases).toContain("auth-expired");
        expect(phases).not.toContain("first-login");
        expect(notices[0].style).toBe("warning");
        expect(notices[0].text).toMatch(/expired/i);
    });

    it("does not throw or hang when onNotify/setLaunchPhase are omitted (both optional)", async () => {
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
        });

        expect(result).toBe("auth_failed");
    });
});

describe("runLaunchFlow, a container agent of a harness with no container build", () => {
    const codex = { ...claude, id: "codex", displayName: "Codex CLI", cliCommand: "codex", authConfigDirEnvVar: "CODEX_HOME" };
    const asContainer = () => hub.getMuxObjectAtom.mockReturnValue(() => ({ meta: { agentMode: "container", agentId: "agent-1" } }));

    it("is refused with the native-only line, not asked to sign in", async () => {
        asContainer();
        const setLaunchPhase = vi.fn();
        const onNotify = vi.fn();
        const result = await runLaunchFlow({ blockId: "block-1", provider: codex, log: vi.fn(), authEnv: {}, setLaunchPhase, onNotify });
        expect(result).toBe("fatal");
        const why = "Codex CLI can only run as a Native agent. Make it a Native agent (runtime: native).";
        expect(setLaunchPhase).toHaveBeenCalledWith({ kind: "failed", reason: why });
        expect(onNotify).toHaveBeenCalledWith(why, "warning");
        expect(onNotify).not.toHaveBeenCalledWith(expect.anything(), expect.anything(), "sign-in");
    });

    it("leaves a native Codex agent and a container Claude agent to the sign-in as before", async () => {
        expect(await runLaunchFlow({ blockId: "block-1", provider: codex, log: vi.fn(), authEnv: {} })).toBe("auth_failed");
        asContainer();
        expect(await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} })).toBe("auth_failed");
    });
});

describe("runLaunchFlow, an agent with its own model server", () => {
    // srv takes the Claude sign-in out of such a spawn (spawn_env/endpoint.rs), so asking for one would
    // stop a local-model agent for a login it never uses.
    const pointedAt = (url: string, name = "ANTHROPIC_BASE_URL") =>
        hub.getObjectValue.mockReturnValue({ meta: { "cmd:env": { [name]: url } } });
    const run = () => runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });

    it("starts a host agent without checking or asking for a sign-in", async () => {
        pointedAt("http://127.0.0.1:11434");
        expect(await run()).toBe("success");
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
    });

    it("starts a container agent with no account bound", async () => {
        hub.getMuxObjectAtom.mockReturnValue(() => ({ meta: { agentMode: "container", agentId: "agent-1" } }));
        pointedAt("http://models.lan:1234", "anthropic_base_url");
        expect(await run()).toBe("success");
    });

    it.each(["https://api.anthropic.com", "https://API.anthropic.com:443/v1", "  "])(
        "still asks for a sign-in when the address is %j",
        async (url) => {
            pointedAt(url);
            expect(await run()).toBe("auth_failed");
        },
    );

    it("still asks for a sign-in of a provider that takes no server address", async () => {
        pointedAt("http://127.0.0.1:11434");
        const result = await runLaunchFlow({ blockId: "block-1", provider: { ...claude, baseUrlEnvVar: undefined }, log: vi.fn() });
        expect(result).toBe("auth_failed");
    });
});

describe("runLaunchFlow, an Antigravity CLI agent whose person set a route in its environment", () => {
    const agy = { ...claude, id: "agy", cliCommand: "agy", authCheckCommand: ["usage"], authType: "cli-managed", authConfigDirEnvVar: "AGENTMUX_AGY_HOME", baseUrlEnvVar: undefined } as any;
    const withEnv = (env: Record<string, string>) => hub.getObjectValue.mockReturnValue({ meta: { "cmd:env": env } });

    it("sends the route with the sign-in check, and only the route, so srv does not ask for a sign-in", async () => {
        withEnv({ GEMINI_API_KEY: "vault:k1", AGENTMUX_AUTH_KEY: "secret", PATH: "/bin" });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, auth_method: "set in the agent's environment" });
        const result = await runLaunchFlow({ blockId: "block-1", provider: agy, log: vi.fn(), authEnv: {} });
        expect(result).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ auth_env: { GEMINI_API_KEY: "vault:k1" } }), expect.anything());
    });

    it("sends nothing of the agent's environment for an agent with no route, or for another harness", async () => {
        withEnv({ PATH: "/bin", GOOGLE_CLOUD_LOCATION: "global" });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true });
        await runLaunchFlow({ blockId: "block-1", provider: agy, log: vi.fn(), authEnv: {} });
        expect(hub.checkCliAuth).toHaveBeenLastCalledWith(expect.anything(), expect.objectContaining({ auth_env: {} }), expect.anything());
        withEnv({ GEMINI_API_KEY: "vault:k1" });
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });
        expect(hub.checkCliAuth).toHaveBeenLastCalledWith(expect.anything(), expect.objectContaining({ auth_env: {} }), expect.anything());
    });
});

describe("runLaunchFlow, an agent on a model route", () => {
    // The route's key answers for it and srv's launch gate lets it through, so a sign-in would be asked for nothing.
    const route = (content: string | null) => {
        hub.getMuxObjectAtom.mockReturnValue(() => ({ meta: { agentId: "agent-1" } }));
        hub.getAgentContent.mockReset().mockResolvedValue(content === null ? null : { content });
    };
    afterEach(() => hub.getAgentContent.mockReset());
    const run = () => runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });

    it("starts without checking or asking for a sign-in", async () => {
        route('{"route":"openrouter","model":"z-ai/glm-5"}');
        expect(await run()).toBe("success");
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        expect(hub.getAgentContent).toHaveBeenCalledWith({}, { agent_id: "agent-1", content_type: "agent:model_route" });
    });

    it("still asks an agent with no route to sign in", async () => {
        route(null);
        expect(await run()).toBe("auth_failed");
    });
});

describe("runLaunchFlow — Phase 3 (already authenticated)", () => {
    beforeEach(() => {
        hub.checkCliAuth.mockReset().mockResolvedValue({ authenticated: true, email: "user@example.com" });
    });

    it("says in the pane why, when the CLI can't be found or installed", async () => {
        hub.resolveCli.mockRejectedValue(new Error("no cli"));
        const onNotify = vi.fn();
        const result = await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {}, onNotify });
        expect(result).toBe("fatal");
        expect(onNotify).toHaveBeenCalledWith(expect.stringContaining("no cli"), "warning");
    });

    it("reports a launchPhase for every visible phase, and never leaves a stale non-terminal phase behind on success", async () => {
        const phases: string[] = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
        });

        expect(result).toBe("success");
        expect(phases).toEqual(["resolving-cli", "checking-auth", "verifying", "fresh-ready"]);
    });

    it("sets resumed-ready (not fresh-ready) when GetControllerStatus reports a prior turn (shellprocstatus: done), and posts no transcript notification", async () => {
        // No "Resumed..." notification anymore (removed per
        // docs/specs/REPORT_AGENT_PANE_SYNTHESIZED_TEXT_AUDIT_2026_08_06.md —
        // it narrated nothing the user couldn't already see and rendered
        // indistinguishably from the agent's own words). The phase
        // transition is the behavioral contract that must survive; the
        // notification was never anything more than an artifact of it.
        hub.getControllerStatus.mockResolvedValue({ shellprocstatus: "done" });
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
        });

        expect(result).toBe("success");
        expect(phases[phases.length - 1]).toBe("resumed-ready");
        expect(phases).not.toContain("fresh-ready");
        expect(notices).toEqual([]);
    });

    it("reagent P1 on PR #2303: also sets resumed-ready for shellprocstatus 'running' — a persistent controller can resume while still alive/mid-turn, not just 'done'", async () => {
        hub.getControllerStatus.mockResolvedValue({ shellprocstatus: "running" });
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
        });

        expect(result).toBe("success");
        expect(phases[phases.length - 1]).toBe("resumed-ready");
        expect(phases).not.toContain("fresh-ready");
        expect(notices).toEqual([]);
    });

    it("reagent P1 on PR #2304: never posts a cheerful ready/resumed notification when ControllerResync itself fails", async () => {
        // Before this fix, a thrown resync (e.g. the commit-pressure admission
        // gate refusing the controller) was logged but still fell through to
        // the unconditional ready/resumed-ready notification — misrepresenting
        // a failed, possibly-unusable agent as ready.
        hub.controllerResync.mockRejectedValue(new Error("memory full"));
        const notices: Array<{ text: string; style: string }> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            onNotify: (text, style) => notices.push({ text, style }),
        });

        expect(result).toBe("success");
        const last = notices[notices.length - 1];
        expect(last.style).toBe("warning");
        expect(last.text).not.toMatch(/^Ready/i);
        expect(last.text).not.toMatch(/^Resumed/i);
    });

    it("reports onAuthCheckResult(true) when CheckCliAuthCommand actually confirms authentication", async () => {
        const results: boolean[] = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            onAuthCheckResult: (confirmed) => results.push(confirmed),
        });

        expect(result).toBe("success");
        expect(results).toEqual([true]);
    });

    it("reagent/codex P2 on PR #2318: reports onAuthCheckResult(false) — not true — when the auth check itself throws, even though the flow still proceeds to 'success'", async () => {
        // Phase 2 deliberately doesn't fail launch on a transient auth-check
        // RPC error ("authentication status unknown — will attempt anyway"),
        // but the caller must be able to tell this apart from an actually
        // confirmed login — otherwise it shows a false "Logged in" tag.
        hub.checkCliAuth.mockReset().mockRejectedValue(new Error("timeout"));
        const results: boolean[] = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            onAuthCheckResult: (confirmed) => results.push(confirmed),
        });

        expect(result).toBe("success");
        expect(results).toEqual([false]);
    });
});

describe("runLaunchFlow — mount-time auth check resolves the linked account's own dir", () => {
    // Pins the fix for SPEC_AGENT_PANE_MOUNT_AUTH_CHECK_WRONG_DIR_2026_07_31.md:
    // before this fix, the mount-time check always validated `authEnv`'s
    // generic provider-default dir, even for an agent with a real bound
    // account whose own dir (what the real spawn actually uses) may already
    // be authenticated. Both SetMetaCommand's `cmd:env` and
    // CheckCliAuthCommand's `auth_env` must reflect the linked account's own
    // dir, not the generic one, whenever a link exists. Reads the account's
    // stored `secret_ref.dir` via GetIdentityAccountCommand (codex P1 on PR
    // #2377) rather than reconstructing a path — see that finding's comment
    // in launch-flow.ts for why a reconstructed path can silently diverge
    // from the real stored one.
    it("overrides the generic authEnv dir with the linked account's own stored dir for both SetMetaCommand and CheckCliAuthCommand", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude", account_id: "acct-1" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-1",
            secret_ref: { backend: "oauth_config_dir", dir: "/per-account/acct-1" },
        });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });
        // What the launch put in cmd:env (agent-model.ts): kept, not replaced
        // (REPORT_FORK_AGENT_ISOLATION_2026_10_12.md F2).
        hub.getObjectValue.mockReturnValue({
            meta: { "cmd:env": { AGENTMUX_AGENT_ID: "loap-loap-2-loap-3", CLAUDE_CONFIG_DIR: "/stale" } },
        });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        // RpcApi.*Command(client, data, opts?) — the mock hub receives every
        // positional arg, client first.
        expect(hub.getIdentityAccount).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ id: "acct-1" }),
        );
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({
                meta: expect.objectContaining({
                    "cmd:env": { AGENTMUX_AGENT_ID: "loap-loap-2-loap-3", CLAUDE_CONFIG_DIR: "/per-account/acct-1" },
                }),
            }),
        );
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/per-account/acct-1" } }),
            expect.anything(),
        );
        // The linked-account lookup happens once up front and must not be
        // repeated — it was previously only looked up a second time inside
        // the (here, unreached) needsLogin branch.
        expect(hub.listAgentIdentities).toHaveBeenCalledTimes(1);
    });

    it("matches a link row stored under a legacy provider alias (codex P1 on PR #2377)", async () => {
        // A link persisted before providers.rs's alias table existed (or
        // carried forward from an older definition) may still store
        // "claude-code" rather than the canonical "claude" — the lookup must
        // canonicalize before comparing, the same way the backend spawn
        // resolver already does.
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude-code", account_id: "acct-legacy" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-legacy",
            secret_ref: { backend: "oauth_config_dir", dir: "/per-account/acct-legacy" },
        });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/per-account/acct-legacy" } }),
            expect.anything(),
        );
    });

    it("prefers the LAST canonical-equivalent link when both a canonical and legacy-alias row exist (codex P1 on PR #2377)", async () => {
        // ListAgentIdentitiesCommand mirrors the backend's own
        // `ORDER BY provider` — canonical "claude" sorts before the alias
        // "claude-code" lexicographically, matching this fixture's order.
        // inject_identity_env's injection loop iterates the same order and
        // overwrites the config-dir env var per binding (plain HashMap
        // insert), so the LAST one — the alias row here — is what the real
        // spawn actually ends up using. Array.prototype.find would wrongly
        // pick the first (canonical) row instead.
        hub.listAgentIdentities.mockResolvedValue([
            { provider: "claude", account_id: "acct-canonical" },
            { provider: "claude-code", account_id: "acct-alias" },
        ]);
        hub.getIdentityAccount.mockImplementation((_client: unknown, data: { id: string }) => {
            if (data.id === "acct-alias") {
                return Promise.resolve({ id: "acct-alias", secret_ref: { backend: "oauth_config_dir", dir: "/per-account/acct-alias" } });
            }
            return Promise.resolve({ id: "acct-canonical", secret_ref: { backend: "oauth_config_dir", dir: "/per-account/acct-canonical" } });
        });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.getIdentityAccount).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ id: "acct-alias" }));
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/per-account/acct-alias" } }),
            expect.anything(),
        );
    });

    it("never calls the account-dir lookup for an api-key provider, even one with authConfigDirEnvVar set (codex P2 on PR #2377)", async () => {
        // Kimi is api-key-class but still declares authConfigDirEnvVar for an
        // unrelated purpose — gating on authType (not the env-var field)
        // prevents calling GetIdentityAccountCommand/logging a spurious
        // "no isolated config dir" error for it.
        const kimi = { ...claude, id: "kimi", authType: "api-key", authConfigDirEnvVar: "KIMI_SHARE_DIR" };
        hub.listAgentIdentities.mockResolvedValue([{ provider: "kimi", account_id: "acct-kimi" }]);
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: kimi,
            log: vi.fn(),
            authEnv: { KIMI_SHARE_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.listAgentIdentities).not.toHaveBeenCalled();
        expect(hub.getIdentityAccount).not.toHaveBeenCalled();
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { KIMI_SHARE_DIR: "/generic/shared/dir" } }),
            expect.anything(),
        );
    });

    it("falls back to the generic authEnv dir when no account is linked yet (genuine first-login)", async () => {
        hub.listAgentIdentities.mockResolvedValue([]);
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.getIdentityAccount).not.toHaveBeenCalled();
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({
                meta: expect.objectContaining({ "cmd:env": { CLAUDE_CONFIG_DIR: "/generic/shared/dir" } }),
            }),
        );
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" } }),
            expect.anything(),
        );
    });

    it("falls back to the generic authEnv dir when the linked account's secret_ref isn't an oauth config dir (soft failure)", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude", account_id: "acct-1" }]);
        hub.getIdentityAccount.mockResolvedValue({ id: "acct-1", secret_ref: { backend: "env", env_var: "SOMETHING" } });
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" } }),
            expect.anything(),
        );
    });

    it("falls back to the generic authEnv dir when GetIdentityAccountCommand itself throws (soft failure)", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude", account_id: "acct-1" }]);
        hub.getIdentityAccount.mockRejectedValue(new Error("not found"));
        hub.checkCliAuth.mockResolvedValue({ authenticated: true, email: "user@example.com" });

        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
        });

        expect(result).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" } }),
            expect.anything(),
        );
    });
});

describe("runLaunchFlow — a container agent has no host CLI", () => {
    // SPEC_CONTAINER_AGENTS_AT_PARITY_2026_10_27.md (P10): the CLI is installed
    // inside the container on the first message, so launching must not install,
    // find or run the CLI on this computer.
    beforeEach(() => {
        hub.getMuxObjectAtom.mockReset().mockReturnValue(() => ({ meta: { agentMode: "container", agentId: "agent-1" } }));
        hub.listAgentIdentities.mockResolvedValue([{ provider: "claude", account_id: "acct-1" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-1",
            secret_ref: { backend: "oauth_config_dir", dir: "/per-account/acct-1" },
        });
    });

    it("never resolves, installs or auth-checks a host CLI, and still starts the pane with the account's dir", async () => {
        const phases: string[] = [];
        const confirmed: boolean[] = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            authEnv: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" },
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onAuthCheckResult: (ok) => confirmed.push(ok),
        });

        expect(result).toBe("success");
        expect(hub.resolveCli).not.toHaveBeenCalled();
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        // The pane's env carries the account dir, but no host `cmd` is recorded.
        const metas = hub.setMeta.mock.calls.map((c) => (c[1] as any).meta);
        expect(metas).toHaveLength(1);
        expect(metas[0]["cmd:env"]).toMatchObject({ CLAUDE_CONFIG_DIR: "/per-account/acct-1" });
        expect("cmd" in metas[0]).toBe(false);
        // Not reported as a confirmed sign-in: nothing was checked here.
        expect(confirmed).toEqual([false]);
        expect(phases).toEqual(["resolving-cli", "verifying", "fresh-ready"]);
    });

    it("begins starting the container once the pane is fresh, so the first message finds it ready", async () => {
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });
        expect(hub.agentInput).toHaveBeenCalledTimes(1);
        expect(hub.agentInput).toHaveBeenCalledWith({}, { blockid: "block-1", message: "", prestart: true });
    });

    it("does not start it again for a pane that already ran, nor when no account is linked", async () => {
        hub.getControllerStatus.mockResolvedValue({ shellprocstatus: "done" });
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });
        expect(hub.agentInput).not.toHaveBeenCalled();

        hub.getControllerStatus.mockResolvedValue({ shellprocstatus: "init" });
        hub.listAgentIdentities.mockResolvedValue([]);
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });
        expect(hub.agentInput).not.toHaveBeenCalled();
    });

    it("never starts a container for a host agent", async () => {
        hub.getMuxObjectAtom.mockReset().mockReturnValue(() => ({ meta: { agentMode: "host", agentId: "agent-1" } }));
        hub.checkCliAuth.mockResolvedValue({ authenticated: true });
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: {} });
        expect(hub.agentInput).not.toHaveBeenCalled();
    });

    it("asks to sign in, still without touching a host CLI, when no account is linked", async () => {
        hub.listAgentIdentities.mockResolvedValue([]);
        const phases: string[] = [];
        const notices: string[] = [];
        const kinds: Array<string | undefined> = [];
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, _style, kind) => { notices.push(text); kinds.push(kind); },
        });

        expect(result).toBe("auth_failed");
        expect(phases).toEqual(["resolving-cli", "first-login"]);
        expect(notices[0]).toMatch(/sign in/i);
        expect(kinds[0]).toBe("sign-in");
        expect(hub.resolveCli).not.toHaveBeenCalled();
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ oref: "block:block-1", meta: expect.objectContaining({ "agent:launch_blocked": "sign_in" }) }),
        );
    });

    it("still stops when no container runtime is available, and says so in the pane", async () => {
        hub.getCapability.mockReturnValue({ status: "missing" });
        const onNotify = vi.fn();
        const result = await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), onNotify });
        expect(result).toBe("fatal");
        expect(hub.resolveCli).not.toHaveBeenCalled();
        // The launch log drops these lines, so without a notice the pane says nothing at all.
        expect(onNotify).toHaveBeenCalledWith(expect.stringContaining("Docker or Podman"), "warning");
    });

    it("in a cloud workspace, says it can't run container agents instead of asking for Docker", async () => {
        const { onSrvInfo, UI_VERSION } = await import("@/app/store/srv-info");
        onSrvInfo({ version: UI_VERSION, serverKind: "web", caps: { "container.agents": "no" } });
        try {
            hub.getCapability.mockReturnValue({ status: "unavailable", probeFailed: false });
            const log = vi.fn();
            expect(await runLaunchFlow({ blockId: "block-1", provider: claude, log, authEnv: {} })).not.toBe("success");
            expect(log).toHaveBeenCalledWith("docker", expect.stringContaining("A cloud workspace can't run container agents"), "error");
            expect(log).not.toHaveBeenCalledWith("docker", expect.stringContaining("e.g. Docker"), "error");
        } finally {
            onSrvInfo({ version: UI_VERSION });
        }
    });

    // The pane that read "Working…" for ever: a restart re-created the containers, the daemon answered the
    // availability probe after its timeout, and the launch took that silence for "no runtime" and ended fatal,
    // which leaves the pane not ready for good.
    describe("a runtime check that gets no answer", () => {
        const noAnswer = { status: "unavailable", probeFailed: true };

        beforeEach(() => {
            vi.useFakeTimers();
        });
        afterEach(() => {
            vi.useRealTimers();
        });

        it("is not taken for a missing runtime: the launch goes on and starts the container", async () => {
            hub.getCapability.mockReturnValue(noAnswer);
            const log = vi.fn();
            const run = runLaunchFlow({ blockId: "block-1", provider: claude, log, authEnv: {} });
            await vi.advanceTimersByTimeAsync(RUNTIME_CHECK_RETRY_MS * RUNTIME_CHECK_ATTEMPTS);
            const result = await run;

            expect(result).toBe("success");
            expect(hub.ensureCapability).toHaveBeenCalledTimes(RUNTIME_CHECK_ATTEMPTS);
            expect(hub.agentInput).toHaveBeenCalledTimes(1);
            expect(log).toHaveBeenCalledWith("docker", expect.stringContaining("could not confirm"), "warn");
            expect(log).not.toHaveBeenCalledWith("docker", "Container runtime not found", "error");
        });

        it("is asked again, and the answer of the second ask decides", async () => {
            hub.getCapability.mockReturnValueOnce(noAnswer).mockReturnValue({ status: "available" });
            const log = vi.fn();
            const run = runLaunchFlow({ blockId: "block-1", provider: claude, log, authEnv: {} });
            await vi.advanceTimersByTimeAsync(RUNTIME_CHECK_RETRY_MS);

            expect(await run).toBe("success");
            expect(hub.ensureCapability).toHaveBeenCalledTimes(2);
            expect(log).toHaveBeenCalledWith("docker", "container runtime available");
        });

        it("a second ask that is answered with a no is still fatal", async () => {
            hub.getCapability.mockReturnValueOnce(noAnswer).mockReturnValue({ status: "unavailable", probeFailed: false });
            const run = runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn() });
            await vi.advanceTimersByTimeAsync(RUNTIME_CHECK_RETRY_MS);

            expect(await run).toBe("fatal");
            expect(hub.agentInput).not.toHaveBeenCalled();
        });
    });
});

const ownLogin = {
    id: "owntool",
    displayName: "Own Tool",
    cliCommand: "owntool",
    authCheckCommand: ["models"],
    authLoginCommand: [],
    authType: "cli-managed",
    authConfigDirEnvVar: "OWNTOOL_CONFIG_DIR",
} as any;

describe("runLaunchFlow, a CLI that keeps its own login", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("checks again before sending the pane to sign-in, and starts when the CLI then says it is signed in", async () => {
        hub.checkCliAuth
            .mockReset()
            .mockResolvedValueOnce({ authenticated: false })
            .mockResolvedValue({ authenticated: true });
        const running = runLaunchFlow({ blockId: "block-1", provider: ownLogin, log: vi.fn() });
        await vi.advanceTimersByTimeAsync(5000);
        expect(await running).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledTimes(2);
    });

    it("sends the pane to sign-in only after the checks keep saying it is not signed in", async () => {
        hub.checkCliAuth.mockReset().mockResolvedValue({ authenticated: false });
        const running = runLaunchFlow({ blockId: "block-1", provider: ownLogin, log: vi.fn() });
        await vi.advanceTimersByTimeAsync(5000);
        expect(await running).toBe("auth_failed");
        expect(hub.checkCliAuth).toHaveBeenCalledTimes(3);
    });

    it("starts as for an unknown status, not as signed in, when a second check cannot be answered", async () => {
        hub.checkCliAuth
            .mockReset()
            .mockResolvedValueOnce({ authenticated: false })
            .mockRejectedValue(new Error("timeout"));
        const results: boolean[] = [];
        const running = runLaunchFlow({
            blockId: "block-1",
            provider: ownLogin,
            log: vi.fn(),
            onAuthCheckResult: (confirmed) => results.push(confirmed),
        });
        await vi.advanceTimersByTimeAsync(5000);
        expect(await running).toBe("success");
        expect(results).toEqual([false]);
    });

    it("does not ask again of a provider whose login is an account of its own", async () => {
        hub.checkCliAuth.mockReset().mockResolvedValue({ authenticated: false });
        expect(await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn() })).toBe("auth_failed");
        expect(hub.checkCliAuth).toHaveBeenCalledTimes(1);
    });
});

describe("runLaunchFlow, the lookups that don't depend on each other", () => {
    // A restart mounts every agent pane at once. Run one after the other, the auth dir, the bound account and
    // ResolveCli cost each pane three round trips before the CLI answered; they are independent, so they start
    // together.
    it("sends ResolveCli before the auth dir or the bound account's lookup has answered", async () => {
        hub.listAgentIdentities.mockReturnValue(new Promise(() => {}));
        const authEnv = new Promise<Record<string, string>>(() => {});

        void runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv });
        await new Promise((r) => setTimeout(r, 0));

        expect(hub.listAgentIdentities).toHaveBeenCalledTimes(1);
        expect(hub.resolveCli).toHaveBeenCalledTimes(1);
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
    });

    it("still launches with the auth dir the caller's lookup answers", async () => {
        hub.checkCliAuth.mockResolvedValue({ authenticated: true });
        let answer!: (env: Record<string, string>) => void;
        const authEnv = new Promise<Record<string, string>>((r) => {
            answer = r;
        });

        const flow = runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv });
        await new Promise((r) => setTimeout(r, 0));
        answer({ CLAUDE_CONFIG_DIR: "/generic/shared/dir" });

        expect(await flow).toBe("success");
        expect(hub.checkCliAuth).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ auth_env: { CLAUDE_CONFIG_DIR: "/generic/shared/dir" } }),
            expect.anything(),
        );
    });

    it("keeps a ResolveCli failure from going unhandled while the other lookups are still out", async () => {
        hub.resolveCli.mockRejectedValue(new Error("no cli"));
        hub.listAgentIdentities.mockReturnValue(new Promise(() => {}));
        const authEnv = Promise.resolve({ CLAUDE_CONFIG_DIR: "/generic/shared/dir" });
        const phases: unknown[] = [];

        // The account lookup never answers, so the flow can't finish; the failure must not surface as unhandled.
        void runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv, setLaunchPhase: (p) => phases.push(p) });
        await new Promise((r) => setTimeout(r, 0));

        expect(hub.resolveCli).toHaveBeenCalledTimes(1);
        expect(phases).toEqual([{ kind: "resolving-cli" }]);
    });

    it("marks the CLI's arrival when ResolveCli answers, not when the flow gets to it after a slow account lookup", async () => {
        const saved = { ...openTraceEnv };
        let clock = 0;
        const lines: string[] = [];
        openTraceEnv.now = () => clock;
        openTraceEnv.log = (l) => lines.push(l);
        try {
            beginAgentOpen("block-1", "Agent", "mount");
            let answerLinks!: (links: unknown[]) => void;
            hub.listAgentIdentities.mockReturnValue(
                new Promise((r) => {
                    answerLinks = r;
                }),
            );
            hub.resolveCli.mockImplementation(async () => {
                clock = 40;
                return { cli_path: "x", source: "local_install", version: "1.0" };
            });

            const flow = runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), authEnv: Promise.resolve({}) });
            await new Promise((r) => setTimeout(r, 0));
            clock = 800;
            answerLinks([]);
            await flow;
            finishAgentOpen("block-1", "closed");

            expect(lines[0]).toContain("cli_sent=0 cli=40 cli_source=local_install");
        } finally {
            Object.assign(openTraceEnv, saved);
            resetAgentOpenTracesForTests();
        }
    });
});

describe("runLaunchFlow, Gemini CLI, which has no sign-in command", () => {
    const meta = (env: Record<string, string>) => ({ meta: { agentMode: "host", agentId: "agent-1", "cmd:cwd": "/work", "cmd:env": env } });

    it("says to add a key or move to Antigravity CLI when nothing is there", async () => {
        hub.getMuxObjectAtom.mockReturnValue(() => meta({}));
        hub.getObjectValue.mockReturnValue(meta({}));
        const notices: string[] = [];
        const result = await runLaunchFlow({ blockId: "block-1", provider: PROVIDERS.gemini, log: vi.fn(), onNotify: (text) => notices.push(text) });
        expect(result).toBe("auth_failed");
        expect(notices).toEqual([PROVIDERS.gemini.signInHelp]);
    });

    it("tells the check which ways in the agent's environment sets, never a key's value, and where it runs", async () => {
        const env = { GEMINI_API_KEY: "secret-value", GOOGLE_GENAI_USE_VERTEXAI: "true", UNRELATED: "x" };
        hub.getMuxObjectAtom.mockReturnValue(() => meta(env));
        hub.getObjectValue.mockReturnValue(meta(env));
        hub.checkCliAuth.mockReset().mockResolvedValue({ authenticated: true });
        await runLaunchFlow({ blockId: "block-1", provider: PROVIDERS.gemini, log: vi.fn() });
        expect(hub.checkCliAuth.mock.calls[0][1].auth_env).toEqual({
            GEMINI_API_KEY: "set",
            GOOGLE_GENAI_USE_VERTEXAI: "true",
            AGENTMUX_CHECK_CWD: "/work",
        });
    });
});

describe("runLaunchFlow — a start srv refuses", () => {
    /** The notices of a signed-in agent whose start fails with `error`. */
    async function noticesOfFailedStart(error: string): Promise<string[]> {
        hub.checkCliAuth.mockResolvedValue({ authenticated: true });
        hub.controllerResync.mockRejectedValue(new Error(error));
        const notices: string[] = [];
        await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), onNotify: (text) => notices.push(text) });
        expect(hub.controllerResync).toHaveBeenCalled();
        return notices;
    }

    // The row of the refused message gives the reason and what to do; reopening the pane would not help.
    it("adds no general setup warning to a refusal every send will explain", async () => {
        const notices = await noticesOfFailedStart(
            "This agent is set to use Google Cloud (AGY_ADC_AUTH) but names no project, so its spend can't be capped and it was not started. Set GOOGLE_CLOUD_PROJECT in the agent's Environment.",
        );
        expect(notices).toEqual([]);
    });

    it.each(["not enough memory to start another agent", "EC-TIME: timeout waiting for response"])(
        "keeps the general setup warning for %s",
        async (error) => {
            expect(await noticesOfFailedStart(error)).toEqual([expect.stringContaining("Something went wrong finishing setup")]);
        },
    );
});

describe("boundAccountDir", () => {
    it("returns key: true and keyValid: true for a valid or unknown API key account", async () => {
        hub.listAgentIdentities.mockResolvedValueOnce([{ provider: "anthropic", account_id: "acct-key-1" }]);
        hub.getIdentityAccount.mockResolvedValueOnce({
            id: "acct-key-1",
            provider: "anthropic",
            kind: "api_key",
            status: "valid",
        });
        const bound = await boundAccountDir("agent-1", "claude");
        expect(bound).toEqual({ accountId: "acct-key-1", key: true, keyValid: true, keyService: "anthropic" });
    });

    it("returns key: true and keyValid: false for an invalid or expired API key account", async () => {
        hub.listAgentIdentities.mockResolvedValueOnce([{ provider: "anthropic", account_id: "acct-key-2" }]);
        hub.getIdentityAccount.mockResolvedValueOnce({
            id: "acct-key-2",
            provider: "anthropic",
            kind: "api_key",
            status: "invalid",
        });
        const bound = await boundAccountDir("agent-1", "claude");
        expect(bound).toEqual({ accountId: "acct-key-2", key: true, keyValid: false, keyService: "anthropic" });
    });

    it("starts nothing on an invalid key: the pane is marked and says the key was rejected", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "anthropic", account_id: "acct-key-invalid" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-key-invalid",
            provider: "anthropic",
            kind: "api_key",
            status: "invalid",
        });
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        let authConfirmed: boolean | undefined;
        const onStoppedOnKey = vi.fn();
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
            onAuthCheckResult: (confirmed) => { authConfirmed = confirmed; },
            onStoppedOnKey,
        });

        expect(result).toBe("auth_failed");
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        expect(phases).not.toContain("auth-expired");
        expect(phases).not.toContain("first-login");
        expect(notices.filter((n) => /sign in|log in/i.test(n.text))).toHaveLength(0);
        expect(authConfirmed).toBe(false);
        expect(onStoppedOnKey).toHaveBeenCalledTimes(1);
        expect(notices.map((n) => n.text).join(" ")).toMatch(/The Anthropic API key was rejected.*Connectors/);
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ meta: expect.objectContaining({ "agent:launch_blocked": "sign_in" }) }),
        );
    });

    it("starts nothing on an expired key: the pane is marked and says the key was rejected", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "anthropic", account_id: "acct-key-expired" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-key-expired",
            provider: "anthropic",
            kind: "api_key",
            status: "expired",
        });
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        let authConfirmed: boolean | undefined;
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
            onAuthCheckResult: (confirmed) => { authConfirmed = confirmed; },
        });

        expect(result).toBe("auth_failed");
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        expect(phases).not.toContain("auth-expired");
        expect(phases).not.toContain("first-login");
        expect(notices.filter((n) => /sign in|log in/i.test(n.text))).toHaveLength(0);
        expect(authConfirmed).toBe(false);
        expect(notices.map((n) => n.text).join(" ")).toMatch(/The Anthropic API key was rejected.*Connectors/);
        expect(hub.setMeta).toHaveBeenCalledWith(
            expect.anything(),
            expect.objectContaining({ meta: expect.objectContaining({ "agent:launch_blocked": "sign_in" }) }),
        );
    });

    it.each(["host", "container"])("starts a %s agent on a model route whatever its linked key", async (agentMode) => {
        hub.getMuxObjectAtom.mockReturnValue(() => ({ meta: { agentMode, agentId: "agent-1" } }));
        hub.listAgentIdentities.mockResolvedValue([{ provider: "anthropic", account_id: "acct-key-invalid" }]);
        hub.getIdentityAccount.mockResolvedValue({ id: "acct-key-invalid", provider: "anthropic", kind: "api_key", status: "invalid" });
        hub.getAgentContent.mockResolvedValueOnce({ content: '{"route":"openrouter","model":"z-ai/glm-5"}' });
        const result = await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), setLaunchPhase: vi.fn(), onNotify: vi.fn() });
        expect(result).toBe("success");
    });

    it.each([
        ["host", { "ANTHROPIC_BASE_URL": "http://127.0.0.1:9" }, "success"],
        ["container", {}, "auth_failed"],
    ])("an invalid key, a %s agent with env %o: %s", async (agentMode, env, expected) => {
        hub.getMuxObjectAtom.mockReturnValue(() => ({ meta: { agentMode, agentId: "agent-1" } }));
        hub.getObjectValue.mockReturnValue({ meta: { "cmd:env": env } });
        hub.listAgentIdentities.mockResolvedValue([{ provider: "anthropic", account_id: "acct-key-invalid" }]);
        hub.getIdentityAccount.mockResolvedValue({ id: "acct-key-invalid", provider: "anthropic", kind: "api_key", status: "invalid" });
        const result = await runLaunchFlow({ blockId: "block-1", provider: claude, log: vi.fn(), setLaunchPhase: vi.fn(), onNotify: vi.fn() });
        expect(result).toBe(expected);
    });

    it("launch with a working key does not reach checkCliAuth, asks no sign-in, and reports confirmed as true", async () => {
        hub.listAgentIdentities.mockResolvedValue([{ provider: "anthropic", account_id: "acct-key-valid" }]);
        hub.getIdentityAccount.mockResolvedValue({
            id: "acct-key-valid",
            provider: "anthropic",
            kind: "api_key",
            status: "valid",
        });
        const phases: string[] = [];
        const notices: Array<{ text: string; style: string }> = [];
        let authConfirmed: boolean | undefined;
        const result = await runLaunchFlow({
            blockId: "block-1",
            provider: claude,
            log: vi.fn(),
            setLaunchPhase: (p) => { if (p) phases.push(p.kind); },
            onNotify: (text, style) => notices.push({ text, style }),
            onAuthCheckResult: (confirmed) => { authConfirmed = confirmed; },
        });

        expect(result).toBe("success");
        expect(hub.checkCliAuth).not.toHaveBeenCalled();
        expect(phases).not.toContain("auth-expired");
        expect(phases).not.toContain("first-login");
        expect(notices.filter((n) => /sign in|log in/i.test(n.text))).toHaveLength(0);
        expect(authConfirmed).toBe(true);
    });
});
