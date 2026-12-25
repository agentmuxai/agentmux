// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Editor's language server client when a running server is no longer one the host may serve: srv refuses a
 * file that is a container agent's, and tells every client when it stops a server whose folder became one.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const start = vi.fn();
const send = vi.fn();
const stop = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        LspStartCommand: (...a: unknown[]) => start(...a),
        LspSendCommand: (...a: unknown[]) => send(...a),
        LspStopCommand: (...a: unknown[]) => stop(...a),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// Every client that listens hears a message, as every pane of the page does.
const listeners = new Set<(envelope: unknown) => void>();
const hear = (envelope: unknown) => listeners.forEach((f) => f(envelope));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_: string, f: (envelope: unknown) => void) => {
        listeners.add(f);
        return () => {
            listeners.delete(f);
        };
    },
}));

import { onSrvInfo } from "@/app/store/srv-info";
import { setPlatform } from "@/util/platformutil";
import { LspClient, resetOpenDocumentsForTests, NOT_A_FILE_ERROR, NOT_ON_HOST_ERROR, NOT_ON_HOST_NOTICE, SERVER_EXITED_NOTICE } from "./lsp-client";

// Every test's server is "srv-1": what one test left open is not the next one's.
beforeEach(() => {
    resetOpenDocumentsForTests();
    listeners.clear();
});

type Sent = { method?: string; id?: number; params?: { textDocument?: { uri?: string } } };

/** A server that answers `initialize`, and refuses what `refuse` gives a reason for. */
function aServer(refuse: (message: Sent) => string | null = () => null) {
    start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
    stop.mockResolvedValue(undefined);
    send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
        const why = refuse(req.message);
        if (why) throw new Error(why);
        if (req.message.method === "initialize") {
            queueMicrotask(() => hear({ server_id: "srv-1", message: { id: req.message.id, result: { capabilities: {} } } }));
        }
    });
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

async function aReadyClient() {
    const client = new LspClient("typescript", "/proj/src/a.ts");
    expect(await client.start()).toBe(true);
    expect(client.getState().kind).toBe("ready");
    return client;
}

describe("a running language server that may no longer serve a file", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("keeps serving a plain file of the project", async () => {
        aServer();
        const client = await aReadyClient();
        await client.didOpen("/proj/src/b.ts", "", "typescript");
        await settle();
        expect(client.getState().kind).toBe("ready");
    });

    it("shows the folder as a container agent's when srv refuses a file it was asked to open", async () => {
        aServer((m) => (m.method === "textDocument/didOpen" && m.params?.textDocument?.uri?.endsWith("/linked.ts") ? NOT_ON_HOST_ERROR : null));
        const client = await aReadyClient();
        await client.didOpen("/proj/src/linked.ts", "", "typescript");
        await settle();
        expect(client.getState()).toEqual({ kind: "notOnHost" });
    });

    it("still shows any other failed send as a crash", async () => {
        aServer((m) => (m.method === "textDocument/didChange" ? "the pipe is closed" : null));
        const client = await aReadyClient();
        await client.didChange("/proj/src/a.ts", "x");
        await settle();
        expect(client.getState()).toEqual({ kind: "crashed", error: "the pipe is closed" });
    });

    it("moves to the container agent's folder when srv stops its server, and ignores that for another server", async () => {
        aServer();
        const client = await aReadyClient();
        const notice = { jsonrpc: "2.0", method: NOT_ON_HOST_NOTICE, params: {} };
        hear({ server_id: "srv-other", message: notice });
        expect(client.getState().kind).toBe("ready");
        hear({ server_id: "srv-1", message: notice });
        expect(client.getState()).toEqual({ kind: "notOnHost" });
    });

    it("sends a server only the messages srv checks: none of them gives it a folder", async () => {
        aServer();
        const client = await aReadyClient();
        await client.didOpen("/proj/src/a.ts", "", "typescript");
        await client.didChange("/proj/src/a.ts", "x");
        await client.didClose("/proj/src/a.ts");
        await client.dispose();
        const methods = send.mock.calls.map((call) => (call[1] as { message: Sent }).message.method);
        expect(new Set(methods)).toEqual(
            new Set(["initialize", "initialized", "textDocument/didOpen", "textDocument/didChange", "textDocument/didClose"]),
        );
    });

    it("sends nothing more to a server srv stopped", async () => {
        aServer();
        const client = await aReadyClient();
        hear({ server_id: "srv-1", message: { jsonrpc: "2.0", method: NOT_ON_HOST_NOTICE, params: {} } });
        const calls = send.mock.calls.length;
        await client.didOpen("/proj/src/b.ts", "", "typescript");
        await client.didChange("/proj/src/b.ts", "x");
        expect(send.mock.calls.length).toBe(calls);
    });

    it("does not send a stop after the server exited by itself", async () => {
        aServer();
        const client = await aReadyClient();
        hear?.({ server_id: "srv-1", message: { jsonrpc: "2.0", method: SERVER_EXITED_NOTICE, params: {} } });
        expect(client.getState()).toEqual({ kind: "crashed", error: "the language server exited" });
        stop.mockClear();
        await client.dispose();
        expect(stop).not.toHaveBeenCalled();
    });

    it("does not send a stop after srv stopped the server for a container folder", async () => {
        aServer();
        const client = await aReadyClient();
        hear?.({ server_id: "srv-1", message: { jsonrpc: "2.0", method: NOT_ON_HOST_NOTICE, params: {} } });
        expect(client.getState()).toEqual({ kind: "notOnHost" });
        stop.mockClear();
        await client.dispose();
        expect(stop).not.toHaveBeenCalled();
    });

    it("still sends a stop after an ordinary crash", async () => {
        aServer((m) => (m.method === "textDocument/didChange" ? "the pipe is closed" : null));
        const client = await aReadyClient();
        await client.didChange("/proj/src/a.ts", "x");
        await settle();
        expect(client.getState().kind).toBe("crashed");
        await client.dispose();
        expect(stop).toHaveBeenCalledTimes(1);
    });
});

describe("a file's address as the server is given it", () => {
    const opened = async (path: string) => {
        aServer();
        resetOpenDocumentsForTests(); // each open here stands alone
        const client = await aReadyClient();
        await client.didOpen(path, "", "typescript");
        await settle();
        const did = send.mock.calls.map((c) => c[1].message as Sent).find((m) => m.method === "textDocument/didOpen");
        return did?.params?.textDocument?.uri;
    };

    it("is file:/// and the drive for a Windows drive path", async () => {
        expect(await opened("C:\\proj\\src\\a b.ts")).toBe("file:///C:/proj/src/a%20b.ts");
    });

    it("is file://server/share/ for a Windows network path, the server being the host", async () => {
        expect(await opened("\\\\fileserver\\share\\src\\a b.ts")).toBe("file://fileserver/share/src/a%20b.ts");
    });

    it("is file:// and the path for a POSIX path", async () => {
        expect(await opened("/proj/src/a.ts")).toBe("file:///proj/src/a.ts");
    });

    it("is file://server/share/ for the Editor's own form of a network path (//server/share/) on Windows only", async () => {
        setPlatform("win32");
        expect(await opened("//fileserver/share/src/a b.ts")).toBe("file://fileserver/share/src/a%20b.ts");
        send.mockClear();
        setPlatform("linux");
        expect(await opened("//proj/src/a.ts")).toBe("file:////proj/src/a.ts");
        // A page on a Mac whose server is on Windows: the file is the server's.
        send.mockClear();
        setPlatform("darwin");
        onSrvInfo({ version: "0.0.1", platform: "win32" });
        expect(await opened("//fileserver/share/src/a b.ts")).toBe("file://fileserver/share/src/a%20b.ts");
        onSrvInfo({ version: "0.0.1", platform: "" });
    });
});

describe("a document srv says is not a file", () => {
    it("is not served, and the server and the Editor go on, not shown as a crash", async () => {
        aServer((m) => (m.method === "textDocument/didOpen" ? `${NOT_A_FILE_ERROR}: srv-1` : null));
        const client = await aReadyClient();
        await client.didOpen("/proj/src/a.ts", "", "typescript");
        await settle();
        expect(client.getState().kind).toBe("ready");
    });
});

describe("a running language server that exits by itself", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("shows crashed when srv sends the serverExited notice", async () => {
        aServer();
        const client = await aReadyClient();
        hear({
            server_id: "srv-1",
            message: { jsonrpc: "2.0", method: SERVER_EXITED_NOTICE, params: {} },
        });
        expect(client.getState()).toEqual({ kind: "crashed", error: "the language server exited" });
    });
});

describe("a client disposed while start waits for srv", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("sends one stop when the start answer arrives, and does not subscribe or initialize", async () => {
        let resolveStart!: (value: { server_id: string; workspace_root: string }) => void;
        start.mockReturnValue(new Promise((resolve) => (resolveStart = resolve)));
        stop.mockResolvedValue(undefined);
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") {
                queueMicrotask(() => hear({ server_id: "srv-1", message: { id: req.message.id, result: { capabilities: {} } } }));
            }
        });
        const client = new LspClient("typescript", "/proj/src/a.ts");
        const starting = client.start();
        await Promise.resolve();
        await client.dispose();
        resolveStart({ server_id: "srv-1", workspace_root: "/proj" });

        expect(await starting).toBe(false);
        await settle();
        expect(stop).toHaveBeenCalledTimes(1);
        expect(stop).toHaveBeenCalledWith(expect.anything(), { server_id: "srv-1" });
        expect(client.getState()).toEqual({ kind: "disposed" });
        expect(send).not.toHaveBeenCalled();
    });
});

describe("a client disposed while initialize is in flight", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("stays disposed and sends no initialized or didOpen when the initialize answer arrives", async () => {
        start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        let releaseStop!: () => void;
        stop.mockReturnValue(new Promise<void>((resolve) => (releaseStop = resolve)));
        let initId: number | undefined;
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") initId = req.message.id;
        });
        const client = new LspClient("typescript", "/proj/src/a.ts");
        const starting = client.start();
        await settle();
        expect(initId).toBeDefined();
        const disposing = client.dispose();
        hear({ server_id: "srv-1", message: { id: initId, result: { capabilities: {} } } });

        expect(await starting).toBe(false);
        expect(client.getState()).toEqual({ kind: "disposed" });
        releaseStop();
        await disposing;
        await settle();
        expect(client.getState()).toEqual({ kind: "disposed" });
        const methods = () => send.mock.calls.map((call) => (call[1] as { message: Sent }).message.method);
        expect(methods()).toContain("initialize");
        expect(methods()).not.toContain("initialized");
        await client.didOpen("/proj/src/a.ts", "x", "typescript");
        expect(methods()).not.toContain("textDocument/didOpen");
    });

    it("stays disposed when initialize fails after dispose", async () => {
        start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        let releaseStop!: () => void;
        stop.mockReturnValue(new Promise<void>((resolve) => (releaseStop = resolve)));
        let initId: number | undefined;
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") initId = req.message.id;
        });
        const client = new LspClient("typescript", "/proj/src/a.ts");
        const starting = client.start();
        await settle();
        const disposing = client.dispose();
        hear({
            server_id: "srv-1",
            message: { id: initId, error: { code: -32603, message: "closed" } },
        });
        expect(await starting).toBe(false);
        expect(client.getState()).toEqual({ kind: "disposed" });
        releaseStop();
        await disposing;
        await settle();
        expect(client.getState()).toEqual({ kind: "disposed" });
    });
});

describe("a server reused from another pane or a reconnect", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("treats a second initialize's MethodNotFound as already ready and sends no initialized", async () => {
        start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        stop.mockResolvedValue(undefined);
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") {
                queueMicrotask(() =>
                    hear({
                        server_id: "srv-1",
                        message: { id: req.message.id, error: { code: -32601, message: "unknown request" } },
                    }),
                );
            }
        });
        const client = new LspClient("language", "/proj/src/a.rs");
        expect(await client.start()).toBe(true);
        await settle();
        expect(client.getState()).toEqual({ kind: "ready", capabilities: {} });
        const methods = () => send.mock.calls.map((call) => (call[1] as { message: Sent }).message.method);
        expect(methods()).toEqual(["initialize"]);
        await client.didOpen("/proj/src/a.rs", "fn main() {}", "rust");
        expect(methods()).toContain("textDocument/didOpen");
    });

    it("still shows another initialize error as crashed", async () => {
        start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        stop.mockResolvedValue(undefined);
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") {
                queueMicrotask(() =>
                    hear({
                        server_id: "srv-1",
                        message: { id: req.message.id, error: { code: -32603, message: "initialize failed" } },
                    }),
                );
            }
        });
        const client = new LspClient("typescript", "/proj/src/a.ts");
        expect(await client.start()).toBe(false);
        await settle();
        expect(client.getState()).toEqual({ kind: "crashed", error: "initialize failed" });
    });
});

describe("diagnostics for a Windows file", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    it("takes diagnostics when the server writes the drive letter small and the colon encoded", async () => {
        aServer();
        const client = await aReadyClient();
        await client.didOpen("C:\\foo\\a.ts", "", "typescript");
        const seen: unknown[] = [];
        client.onDiagnostics((params) => seen.push(params));
        hear({
            server_id: "srv-1",
            message: {
                jsonrpc: "2.0",
                method: "textDocument/publishDiagnostics",
                params: {
                    uri: "file:///c%3A/foo/a.ts",
                    diagnostics: [{ message: "Type error" }],
                },
            },
        });
        expect(seen).toHaveLength(1);
    });
});

describe("answers on a server two clients share", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    /** A server that answers nothing by itself; the ids of the `initialize` requests sent to it. */
    function aSilentServer(): number[] {
        const asked: number[] = [];
        start.mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        stop.mockResolvedValue(undefined);
        send.mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            if (req.message.method === "initialize") asked.push(req.message.id!);
        });
        return asked;
    }

    async function twoStarting() {
        const clients = [new LspClient("typescript", "/proj/src/a.ts"), new LspClient("typescript", "/proj/src/a.ts")];
        clients.forEach((c) => void c.start());
        await settle();
        return clients;
    }

    const answer = (id: number) => hear({ server_id: "srv-1", message: { jsonrpc: "2.0", id, result: { capabilities: {} } } });

    it("settles only the client that asked", async () => {
        const asked = aSilentServer();
        const [first, second] = await twoStarting();
        expect(new Set(asked).size).toBe(2);
        for (const id of asked) expect(id).toBeGreaterThan(0);
        for (const id of asked) expect(id).toBeLessThan(2 ** 31);
        answer(asked[0]);
        await settle();
        expect(first.getState().kind).toBe("ready");
        expect(second.getState().kind).toBe("initializing");
    });

    it("does not take a request of the server's own for an answer", async () => {
        const asked = aSilentServer();
        const [first] = await twoStarting();
        hear({ server_id: "srv-1", message: { jsonrpc: "2.0", id: asked[0], method: "workspace/configuration", params: {} } });
        await settle();
        expect(first.getState().kind).toBe("initializing");
        answer(asked[0]);
        await settle();
        expect(first.getState().kind).toBe("ready");
    });
});

describe("one file open in two panes of one server", () => {
    beforeEach(() => {
        start.mockReset();
        send.mockReset();
        stop.mockReset();
    });

    const methods = () =>
        send.mock.calls
            .map((c) => (c[1] as { message: Sent & { params?: { textDocument?: { version?: number } } } }).message)
            .filter((m) => m.method?.startsWith("textDocument/"))
            .map((m) => `${m.method!.slice("textDocument/".length)} ${m.params?.textDocument?.version ?? ""}`.trim());

    it("opens the document once, and closes it only when the last pane leaves it", async () => {
        aServer();
        const first = await aReadyClient();
        const second = await aReadyClient();
        await first.didOpen("/proj/src/shared.ts", "a", "typescript");
        await second.didOpen("/proj/src/shared.ts", "a", "typescript");
        await first.didChange("/proj/src/shared.ts", "ab");
        await second.dispose();
        // One open, then changes under one rising version: the server holds one document, not one per pane.
        expect(methods()).toEqual(["didOpen 1", "didChange 2", "didChange 3"]);
        await first.didClose("/proj/src/shared.ts");
        expect(methods().at(-1)).toBe("didClose");
    });

    it("shows a pane that joins the errors the server already reported for the file, at once", async () => {
        aServer();
        const first = await aReadyClient();
        await first.didOpen("/proj/src/shared.ts", "a", "typescript");
        const published = { uri: "file:///proj/src/shared.ts", diagnostics: [{ message: "nope" }] };
        hear({ server_id: "srv-1", message: { jsonrpc: "2.0", method: "textDocument/publishDiagnostics", params: published } });
        const second = await aReadyClient();
        await second.didOpen("/proj/src/shared.ts", "a", "typescript");
        const seen: unknown[] = [];
        second.onDiagnostics((params) => seen.push(params));
        expect(seen).toEqual([published]);
    });

    it.each([SERVER_EXITED_NOTICE, NOT_ON_HOST_NOTICE])("opens the document anew on the server that follows one gone with %s", async (method) => {
        aServer();
        const first = await aReadyClient();
        const second = await aReadyClient();
        await first.didOpen("/proj/src/shared.ts", "a", "typescript");
        await second.didOpen("/proj/src/shared.ts", "a", "typescript");
        hear({ server_id: "srv-1", message: { jsonrpc: "2.0", method, params: {} } });
        // One pane starts over, on a server under the same id, while the other still shows the old one's end.
        await first.dispose();
        const again = await aReadyClient();
        send.mockClear();
        await again.didOpen("/proj/src/shared.ts", "a", "typescript");
        expect(methods()).toEqual(["didOpen 1"]);
    });
});
