// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The srv side of the login backend (SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09.md
// L4): the flow's primitives mapped onto srv's auth.* commands, one login at a
// time; and which backend a host gets.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const createBlock = vi.hoisted(() => vi.fn(async () => "block-1"));
vi.mock("@/app/store/block-layout-actions", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/block-layout-actions")>()),
    createBlock,
}));

const openPanes = vi.hoisted(() => new Set<string>());
const closeNode = vi.hoisted(() => vi.fn(async (_id: string) => {}));
const closeBlockInStack = vi.hoisted(() => vi.fn(async (_layout: unknown, _node: string, _block: string) => {}));
vi.mock("@/layout/lib/layoutStack", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/layout/lib/layoutStack")>()),
    closeBlockInStack,
}));
const deleteBlock = vi.hoisted(() => vi.fn(async (_id: string) => {}));
const layoutNodes = vi.hoisted(() => new Map<string, string>());
vi.mock("@/layout/index", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/layout/index")>()),
    getLayoutModelForStaticTab: () => ({ getNodeByBlockId: (id: string) => (layoutNodes.has(id) ? { id: layoutNodes.get(id) } : undefined), closeNode }),
}));
const getObject = vi.hoisted(() =>
    vi.fn(async (oref: string) => {
        if (openPanes.has(oref.replace(/^block:/, ""))) return { oid: oref };
        throw new Error(`not found: ${oref}`);
    }),
);
vi.mock("@/app/store/services", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/services")>()),
    ObjectService: { GetObject: getObject, DeleteBlock: deleteBlock },
}));

import { RpcApi } from "@/app/store/rpc-api";
import { __test, loginBackend, type LoginStart } from "./login-backend";

const START: LoginStart = {
    providerId: "claude",
    cliPath: "/bin/claude",
    loginArgs: ["auth", "login"],
    checkArgs: ["auth", "status"],
    authEnv: { CLAUDE_CONFIG_DIR: "/accounts/a" },
    requiresTty: true,
    authConfigDirEnvVar: "CLAUDE_CONFIG_DIR",
};

function fakeRpc(polls: Array<Record<string, unknown>> = [], startUrl?: string) {
    let n = 0;
    const rpc = {
        AuthStartCommand: vi.fn(async () => ({ sessionId: `s${++n}`, authUrl: startUrl })),
        AuthPollCommand: vi.fn(async () => polls.shift() ?? { status: "pending" }),
        AuthSubmitCallbackCommand: vi.fn(async () => ({ success: true })),
        AuthCancelCommand: vi.fn(async () => ({})),
    };
    return { rpc, backend: __test.makeSrvBackend(rpc as any, () => ({}) as any) };
}

describe("srv login backend", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it("reads the RPC client on every call, so one assigned after the backend was made is used", async () => {
        // TabRpcClient is assigned by initWshrpc after the module loads; a
        // client captured at construction stayed undefined and every sign-in on
        // a browser page failed on `rpcCall`.
        const { rpc } = fakeRpc([], "https://auth.example/x");
        let client: unknown;
        const backend = __test.makeSrvBackend(rpc as any, () => client as any);
        client = { late: true };
        await backend.start(START);
        expect(rpc.AuthStartCommand).toHaveBeenCalledWith(client, expect.anything());
    });

    it("starts through auth.start with the flow's own account dir, and returns its URL", async () => {
        const { rpc, backend } = fakeRpc([], "https://auth.example/x");
        await expect(backend.start(START)).resolves.toEqual({ url: "https://auth.example/x" });
        expect(rpc.AuthStartCommand).toHaveBeenCalledWith(expect.anything(), {
            providerId: "claude",
            cliPath: "/bin/claude",
            authLoginArgs: ["auth", "login"],
            authCheckArgs: ["auth", "status"],
            authEnv: { CLAUDE_CONFIG_DIR: "/accounts/a" },
            requiresTty: true,
        });
    });

    it("answers a login's first question with Enter once, only when the login asks one", async () => {
        const asking = fakeRpc([], "https://auth.example/x");
        await asking.backend.start({ ...START, enterFirst: true });
        expect(asking.rpc.AuthSubmitCallbackCommand).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(asking.rpc.AuthSubmitCallbackCommand).toHaveBeenCalledTimes(1);
        expect(asking.rpc.AuthSubmitCallbackCommand).toHaveBeenCalledWith(expect.anything(), { sessionId: "s1", callbackUrl: "" });

        const plain = fakeRpc([], "https://auth.example/x");
        await plain.backend.start(START);
        await vi.advanceTimersByTimeAsync(2_000);
        expect(plain.rpc.AuthSubmitCallbackCommand).not.toHaveBeenCalled();
    });

    it("sends no Enter for a login that was cancelled or replaced before it was due", async () => {
        const cancelled = fakeRpc([], "https://auth.example/x");
        await cancelled.backend.start({ ...START, enterFirst: true });
        await cancelled.backend.cancel();
        await vi.advanceTimersByTimeAsync(2_000);
        expect(cancelled.rpc.AuthSubmitCallbackCommand).not.toHaveBeenCalled();

        const replaced = fakeRpc([], "https://auth.example/x");
        await replaced.backend.start({ ...START, enterFirst: true });
        await replaced.backend.start(START);
        await vi.advanceTimersByTimeAsync(2_000);
        expect(replaced.rpc.AuthSubmitCallbackCommand).not.toHaveBeenCalled();
    });

    it("polls for a URL that appears later, a device code's included", async () => {
        const { backend } = fakeRpc([
            { status: "pending" },
            { status: "code-emitted", verificationUrl: "https://dev/x", deviceCode: "ABCD-1234" },
        ]);
        const url = backend.start(START);
        await vi.advanceTimersByTimeAsync(1_000);
        // The code rides on the link, so the panel that keeps only the link can show it.
        await expect(url).resolves.toEqual({ url: "https://dev/x?user_code=ABCD-1234", deviceCode: "ABCD-1234" });
    });

    it("gives up with null when no URL appears in the capture window", async () => {
        const { backend } = fakeRpc();
        const url = backend.start(START);
        await vi.advanceTimersByTimeAsync(16_000);
        await expect(url).resolves.toBeNull();
    });

    it("a new start cancels the running one and bumps the generation", async () => {
        const { rpc, backend } = fakeRpc([], "https://u");
        await backend.start(START);
        const first = (await backend.status()).generation;
        await backend.start(START);
        expect(rpc.AuthCancelCommand).toHaveBeenCalledWith(expect.anything(), { sessionId: "s1" });
        expect((await backend.status()).generation).toBe(first + 1);
    });

    it("of two overlapping starts, the later one owns the slot and the earlier one's session is cancelled", async () => {
        const { rpc, backend } = fakeRpc([], "https://u");
        let releaseFirst!: () => void;
        rpc.AuthStartCommand.mockImplementationOnce(
            () =>
                new Promise((resolve) => {
                    releaseFirst = () => resolve({ sessionId: "slow", authUrl: "https://slow" });
                }),
        );
        const first = backend.start(START);
        await expect(backend.start(START)).resolves.toEqual({ url: "https://u" });
        releaseFirst();
        await expect(first).resolves.toEqual({ superseded: true });
        expect(rpc.AuthCancelCommand).toHaveBeenCalledWith(expect.anything(), { sessionId: "slow" });
        await backend.submitCode("claude", "abc");
        expect(rpc.AuthSubmitCallbackCommand).toHaveBeenCalledWith(expect.anything(), {
            sessionId: "s1",
            callbackUrl: "abc",
        });
    });

    it("a cancel while srv is still starting the login gives that session up", async () => {
        const { rpc, backend } = fakeRpc([], "https://u");
        let release!: () => void;
        rpc.AuthStartCommand.mockImplementationOnce(
            () => new Promise((resolve) => (release = () => resolve({ sessionId: "late", authUrl: "https://late" }))),
        );
        const started = backend.start(START);
        await backend.cancel({ closeTerminal: true });
        release();
        await expect(started).resolves.toEqual({ superseded: true });
        expect(rpc.AuthCancelCommand).toHaveBeenCalledWith(expect.anything(), { sessionId: "late" });
        expect(await backend.status()).toMatchObject({ active: false });
    });

    it("a URL from a poll that a newer start overtook isn't returned", async () => {
        const { rpc, backend } = fakeRpc();
        let releasePoll!: () => void;
        rpc.AuthPollCommand.mockImplementationOnce(
            () => new Promise((resolve) => (releasePoll = () => resolve({ status: "url-available", authUrl: "https://old" }))),
        );
        const first = backend.start(START);
        await vi.advanceTimersByTimeAsync(500); // the first poll is now in flight
        rpc.AuthStartCommand.mockResolvedValueOnce({ sessionId: "s2", authUrl: "https://new" });
        await expect(backend.start(START)).resolves.toEqual({ url: "https://new" });
        releasePoll();
        await expect(first).resolves.toEqual({ superseded: true });
        await backend.submitCode("claude", "abc");
        expect(rpc.AuthSubmitCallbackCommand).toHaveBeenCalledWith(expect.anything(), { sessionId: "s2", callbackUrl: "abc" });
    });

    it("delivers a pasted code to the running session", async () => {
        const { rpc, backend } = fakeRpc([], "https://u");
        await expect(backend.submitCode("claude", "abc")).rejects.toThrow(/no sign-in/);
        await backend.start(START);
        await backend.submitCode("claude", "abc");
        expect(rpc.AuthSubmitCallbackCommand).toHaveBeenCalledWith(expect.anything(), {
            sessionId: "s1",
            callbackUrl: "abc",
        });
        rpc.AuthSubmitCallbackCommand.mockResolvedValueOnce({ success: false, error: "bad code" } as any);
        await expect(backend.submitCode("claude", "x")).rejects.toThrow("bad code");
    });

    it("reports active until the session ends, and credentials only on success", async () => {
        const { backend } = fakeRpc([{ status: "url-available" }, { status: "success" }, { status: "failed" }], "https://u");
        expect(await backend.status()).toMatchObject({ active: false, credential_changed: false });
        await backend.start(START);
        expect(await backend.status()).toMatchObject({ active: true, credential_changed: false });
        expect(await backend.status()).toMatchObject({ active: false, credential_changed: true });
        expect(await backend.status()).toMatchObject({ active: false, credential_changed: false });
    });

    it("cancel stops the session once; status is idle after", async () => {
        const { rpc, backend } = fakeRpc([], "https://u");
        await backend.start(START);
        await backend.cancel({ closeTerminal: true });
        await backend.cancel({ closeTerminal: true });
        expect(rpc.AuthCancelCommand).toHaveBeenCalledTimes(1);
        expect(await backend.status()).toMatchObject({ active: false });
    });
});

describe("srv login: a cancel that names a sign-in", () => {
    it("leaves the running session alone when it names another one", async () => {
        const { rpc, backend } = fakeRpc([], "https://auth.example/x");
        await backend.start({ ...START, loginId: "b" });
        await backend.cancel({ loginId: "a" });
        expect(rpc.AuthCancelCommand).not.toHaveBeenCalled();
        await backend.cancel({ loginId: "b" });
        expect(rpc.AuthCancelCommand).toHaveBeenCalledTimes(1);
    });
});

describe("srv login terminal (L3)", () => {
    it("opens a terminal pane that srv runs the login in, with the account's environment", async () => {
        const { backend } = fakeRpc();
        await backend.openTerminal("/bin/claude", ["auth", "login"], { CLAUDE_CONFIG_DIR: "/accounts/a" });
        expect(createBlock).toHaveBeenCalledWith({
            meta: expect.objectContaining({
                view: "term",
                controller: "cmd",
                cmd: "/bin/claude",
                "cmd:args": ["auth", "login"],
                "cmd:env": { CLAUDE_CONFIG_DIR: "/accounts/a" },
                "cmd:interactive": true,
                "cmd:runonstart": true,
                "cmd:closeonexit": true,
            }),
        });
    });
});

describe("srv login terminal: is it still open", () => {
    it("tells a sign-in with no status command (Hermes' wizard) is over when its pane is gone", async () => {
        const { backend } = fakeRpc();
        openPanes.clear();
        openPanes.add("block-1");
        const watch = await backend.openTerminal("/bin/hermes", ["setup"], { HERMES_HOME: "/h" });
        expect(typeof watch).toBe("number");
        expect(await backend.status(watch)).toMatchObject({ terminal_open: true });
        openPanes.delete("block-1");
        expect(await backend.status(watch)).toMatchObject({ terminal_open: false });
        // No number, nothing to say: it is not "closed".
        expect((await backend.status()).terminal_open).toBeUndefined();
        // A failed lookup is not "gone": srv down or slow ends no wait.
        openPanes.add("block-1");
        getObject.mockRejectedValueOnce(new Error("connection reset"));
        expect(await backend.status(watch)).toMatchObject({ terminal_open: true });
    });
});

describe("the desktop host: a start it gave up before the CLI ran", () => {
    const original = window.api;
    afterEach(() => {
        window.api = original;
    });
    // The host's own words (cli_login_group.rs `REPLACED`): reworded there, a replaced start is an error here again.
    const REPLACED = "the sign-in was cancelled or replaced before its CLI started";
    const failing = (why: unknown) => {
        window.api = { runCliLogin: vi.fn(async () => Promise.reject(why)) } as any;
    };

    it("is superseded, not an error", async () => {
        for (const why of [new Error(REPLACED), REPLACED]) {
            failing(why);
            expect(await __test.hostBackend.start(START)).toEqual({ superseded: true });
        }
    });

    it("leaves any other failure an error", async () => {
        failing(new Error("spawn failed"));
        await expect(__test.hostBackend.start(START)).rejects.toThrow("spawn failed");
    });
});

describe("the desktop host's sign-in terminal", () => {
    const original = window.api;
    afterEach(() => {
        window.api = original;
    });

    it("is a Sign in pane, never a window of the system's terminal, and its closing is asked of srv", async () => {
        const getCliLoginStatus = vi.fn(async () => ({ active: true, credential_changed: true, generation: 4 }));
        window.api = { getCliLoginStatus } as any;
        createBlock.mockClear();
        openPanes.clear();
        openPanes.add("block-1");

        const watch = await __test.hostBackend.openTerminal("/bin/codex", ["login"], { CODEX_HOME: "/c" });

        expect(createBlock).toHaveBeenCalledWith({
            meta: expect.objectContaining({ view: "term", cmd: "/bin/codex", "cmd:args": ["login"], "cmd:env": { CODEX_HOME: "/c" }, "frame:title": "Sign in" }),
        });
        // Open while the pane is; the host's own login state (generation) is kept, but it is not "active" or "changed" by a pane.
        expect(await __test.hostBackend.status(watch)).toEqual({ active: false, credential_changed: false, generation: 4, terminal_open: true });
        openPanes.delete("block-1");
        expect(await __test.hostBackend.status(watch)).toMatchObject({ terminal_open: false });
    });

    it("gives two sign-ins that open at once a number each, so closing one pane is not taken for the other's", async () => {
        window.api = { getCliLoginStatus: vi.fn(async () => ({ active: false, credential_changed: false, generation: 1 })) } as any;
        createBlock.mockReset();
        createBlock.mockResolvedValueOnce("pane-a").mockResolvedValueOnce("pane-b");
        openPanes.clear();
        openPanes.add("pane-a");
        openPanes.add("pane-b");
        const [a, b] = await Promise.all([
            __test.hostBackend.openTerminal("/bin/codex", ["login"], {}),
            __test.hostBackend.openTerminal("/bin/grok", ["login"], {}),
        ]);
        expect(a).not.toBe(b);
        openPanes.delete("pane-a");
        expect(await __test.hostBackend.status(a)).toMatchObject({ terminal_open: false });
        expect(await __test.hostBackend.status(b)).toMatchObject({ terminal_open: true });
        createBlock.mockReset().mockResolvedValue("block-1");
    });

    it("closes the Sign in panes it opened when the person cancels, and leaves them for any other cancel", async () => {
        const cancelCliLogin = vi.fn(async () => undefined);
        window.api = { cancelCliLogin } as any;
        createBlock.mockReset().mockResolvedValue("block-1");
        closeBlockInStack.mockClear();
        deleteBlock.mockClear();
        layoutNodes.clear();
        openPanes.clear();
        openPanes.add("block-1");
        await __test.hostBackend.openTerminal("/bin/codex", ["login"], {});

        await __test.hostBackend.cancel();
        expect(deleteBlock).not.toHaveBeenCalled();
        await __test.hostBackend.cancel({ closeTerminal: true });
        expect(deleteBlock).toHaveBeenCalledWith("block-1");
        expect(cancelCliLogin).toHaveBeenCalledTimes(2);
    });

    it("cancels by name: only that sign-in's pane closes, and the host is told which one", async () => {
        const cancelCliLogin = vi.fn(async () => undefined);
        window.api = { cancelCliLogin } as any;
        createBlock.mockReset().mockResolvedValueOnce("block-mine").mockResolvedValueOnce("block-other");
        deleteBlock.mockClear();
        layoutNodes.clear();
        openPanes.clear();
        openPanes.add("block-mine");
        openPanes.add("block-other");
        await __test.hostBackend.openTerminal("/bin/codex", ["login"], {}, "mine");
        await __test.hostBackend.openTerminal("/bin/codex", ["login"], {}, "other");

        await __test.hostBackend.cancel({ closeTerminal: true, loginId: "mine" });

        expect(deleteBlock.mock.calls).toEqual([["block-mine"]]);
        expect(cancelCliLogin).toHaveBeenCalledWith("mine");
        createBlock.mockReset().mockResolvedValue("block-1");
    });

    it("asks the host about a login of its own (no pane), as before", async () => {
        const getCliLoginStatus = vi.fn(async () => ({ active: true, credential_changed: false, generation: 2 }));
        window.api = { getCliLoginStatus } as any;
        expect(await __test.hostBackend.status()).toEqual({ active: true, credential_changed: false, generation: 2 });
        expect(getCliLoginStatus).toHaveBeenCalledWith();
    });
});

describe("srv login terminal: Cancel", () => {
    beforeEach(() => {
        closeBlockInStack.mockClear();
        deleteBlock.mockClear();
        layoutNodes.clear();
        openPanes.clear();
    });

    it("closes only the sign-in block of the pane when it is in the tab on screen (a pane it was stacked with keeps its other members)", async () => {
        const { backend } = fakeRpc();
        openPanes.add("block-1");
        layoutNodes.set("block-1", "node-1");
        await backend.openTerminal("/bin/hermes", ["setup"], { HERMES_HOME: "/h" });
        await backend.cancel({ closeTerminal: true });
        expect(closeBlockInStack).toHaveBeenCalledWith(expect.anything(), "node-1", "block-1");
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    it("leaves the panes alone for a cancel that is not the person's (a pane closing, a fallback)", async () => {
        const { backend } = fakeRpc();
        openPanes.add("block-1");
        layoutNodes.set("block-1", "node-1");
        await backend.openTerminal("/bin/hermes", ["setup"], { HERMES_HOME: "/h" });
        await backend.cancel();
        expect(closeBlockInStack).not.toHaveBeenCalled();
        expect(deleteBlock).not.toHaveBeenCalled();
    });

    it("deletes the block of one that is not in the tab on screen, and leaves a pane that is already gone alone", async () => {
        const { backend } = fakeRpc();
        openPanes.add("block-1");
        await backend.openTerminal("/bin/hermes", ["setup"], { HERMES_HOME: "/h" });
        await backend.cancel({ closeTerminal: true });
        expect(deleteBlock).toHaveBeenCalledWith("block-1");
        deleteBlock.mockClear();
        openPanes.clear();
        await backend.cancel({ closeTerminal: true });
        expect(deleteBlock).not.toHaveBeenCalled();
        expect(closeBlockInStack).not.toHaveBeenCalled();
    });

    it("is not stopped by a pane that can't be closed", async () => {
        const { backend } = fakeRpc();
        openPanes.add("block-1");
        await backend.openTerminal("/bin/hermes", ["setup"], { HERMES_HOME: "/h" });
        deleteBlock.mockRejectedValueOnce(new Error("srv down"));
        await expect(backend.cancel({ closeTerminal: true })).resolves.toBeUndefined();
    });
});

describe("loginBackend()", () => {
    const original = window.api;
    afterEach(() => {
        window.api = original;
    });

    it("is the host's unless the host says it has no login", () => {
        window.api = undefined as any;
        expect(loginBackend()).toBe(__test.hostBackend);
        window.api = { getHostCaps: () => ({ hostLogin: true }) } as any;
        expect(loginBackend()).toBe(__test.hostBackend);
        window.api = { getHostCaps: () => ({ hostLogin: false }) } as any;
        expect(loginBackend()).not.toBe(__test.hostBackend);
    });
});

describe("a container agent's sign-in", () => {
    const original = window.api;
    afterEach(() => {
        window.api = original;
        vi.restoreAllMocks();
    });

    it("is asked of srv with the pane named, and a login of the host's names none", async () => {
        const { rpc, backend } = fakeRpc([], "https://portal.example/x");
        await backend.start({ ...START, containerBlockId: "pane-1" });
        expect(rpc.AuthStartCommand).toHaveBeenLastCalledWith(expect.anything(), expect.objectContaining({ containerBlockId: "pane-1" }));
        await backend.start(START);
        expect((rpc.AuthStartCommand.mock.lastCall as unknown[])[1]).not.toHaveProperty("containerBlockId");
    });

    it("goes to srv on a host that has a login of its own, and its status and cancel follow it there", async () => {
        const host = {
            runCliLogin: vi.fn(async () => null),
            cancelCliLogin: vi.fn(async () => ({})),
            getCliLoginStatus: vi.fn(async () => ({ active: true, credential_changed: false, generation: 1 })),
        };
        window.api = { getHostCaps: () => ({ hostLogin: true }), ...host } as any;
        const start = vi.spyOn(RpcApi, "AuthStartCommand").mockResolvedValue({ sessionId: "s1", authUrl: "https://portal.example/x" } as any);
        vi.spyOn(RpcApi, "AuthPollCommand").mockResolvedValue({ status: "success" } as any);
        const cancel = vi.spyOn(RpcApi, "AuthCancelCommand").mockResolvedValue({} as any);

        const started = await loginBackend().start({ ...START, providerId: "hermes", containerBlockId: "pane-1" });
        expect(started).toEqual({ url: "https://portal.example/x" });
        expect(start.mock.calls[0][1]).toMatchObject({ providerId: "hermes", containerBlockId: "pane-1" });
        expect(host.runCliLogin).not.toHaveBeenCalled();
        // The host knows nothing of this login: srv's session is what is asked and ended.
        expect(await loginBackend().status()).toMatchObject({ active: false, credential_changed: true });
        expect(host.getCliLoginStatus).not.toHaveBeenCalled();
        await loginBackend().cancel();
        expect(cancel.mock.calls[0][1]).toEqual({ sessionId: "s1" });
        expect(host.cancelCliLogin).not.toHaveBeenCalled();

        // A terminal opened after it is the host's own: its status and cancel are the host's too.
        window.api = { ...window.api, getHostCaps: () => ({ hostLogin: true }) } as any;
        await loginBackend().openTerminal("/bin/hermes", ["setup"], {});
        host.getCliLoginStatus.mockClear();
        await loginBackend().status();
        expect(host.getCliLoginStatus).toHaveBeenCalledTimes(1);
        host.getCliLoginStatus.mockClear();

        // The next login of the host's is the host's again.
        await loginBackend().start(START);
        expect(host.runCliLogin).toHaveBeenCalledTimes(1);
        await loginBackend().status();
        expect(host.getCliLoginStatus).toHaveBeenCalledTimes(1);
    });
});
