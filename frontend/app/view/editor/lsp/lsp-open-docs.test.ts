// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One language server serves every pane of a project, so a file shown in two panes is one open document: it is opened
 * once, and closed when the last pane showing it lets go.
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
const hearers = new Set<(envelope: unknown) => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_: string, f: (envelope: unknown) => void) => {
        hearers.add(f);
        return () => hearers.delete(f);
    },
}));

import { LspClient, NOT_ON_HOST_NOTICE } from "./lsp-client";

type Sent = { method?: string; id?: number; params?: any };
let sent: Sent[] = [];
const hear = (message: unknown) => [...hearers].forEach((f) => f({ server_id: "srv-1", message }));
const about = (method: string) => sent.filter((m) => m.method === `textDocument/${method}`);
const URI = "file:///proj/src/a.ts";
const diagnostics = { uri: URI, diagnostics: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } }, message: "no" }] };

async function aReadyClient() {
    const client = new LspClient("typescript", "/proj/src/a.ts");
    expect(await client.start()).toBe(true);
    return client;
}

/** Two panes' clients on one server, both showing the same file with the same text. */
async function twoPanes() {
    const first = await aReadyClient();
    await first.didOpen("/proj/src/a.ts", "let a", "typescript");
    const second = await aReadyClient();
    await second.didOpen("/proj/src/a.ts", "let a", "typescript");
    return [first, second] as const;
}

describe("a file open in two panes on one language server", () => {
    beforeEach(() => {
        sent = [];
        hearers.clear();
        start.mockReset().mockResolvedValue({ server_id: "srv-1", workspace_root: "/proj" });
        stop.mockReset().mockResolvedValue(undefined);
        send.mockReset().mockImplementation(async (_client: unknown, req: { message: Sent }) => {
            sent.push(req.message);
            if (req.message.method === "initialize") queueMicrotask(() => hear({ id: req.message.id, result: { capabilities: {} } }));
        });
    });

    it("is opened once, and closed only when the last pane lets go", async () => {
        const [first, second] = await twoPanes();
        expect(about("didOpen")).toHaveLength(1);
        await second.dispose();
        expect(about("didClose"), "the first pane still shows it").toHaveLength(0);
        await first.dispose();
        expect(about("didClose")).toHaveLength(1);
    });

    it("stays open for one pane when the other moves to another file", async () => {
        const [first, second] = await twoPanes();
        await second.didClose("/proj/src/a.ts");
        await second.didOpen("/proj/src/b.ts", "let b", "typescript");
        expect(about("didClose")).toHaveLength(0);
        expect(about("didOpen").map((m) => m.params.textDocument.uri)).toEqual([URI, "file:///proj/src/b.ts"]);
        await second.dispose();
        await first.dispose();
    });

    it("gives a pane that joins the marks the server has already sent", async () => {
        const first = await aReadyClient();
        await first.didOpen("/proj/src/a.ts", "let a", "typescript");
        hear({ method: "textDocument/publishDiagnostics", params: diagnostics });
        const second = await aReadyClient();
        await second.didOpen("/proj/src/a.ts", "let a", "typescript");
        const got = vi.fn();
        second.onDiagnostics(got);
        expect(got).toHaveBeenCalledWith(diagnostics);
        await first.dispose();
        await second.dispose();
    });

    it("numbers the document's versions across both panes, and takes the text of a pane that differs", async () => {
        const first = await aReadyClient();
        await first.didOpen("/proj/src/a.ts", "let a", "typescript");
        await first.didChange("/proj/src/a.ts", "let a = 1");
        const second = await aReadyClient();
        await second.didOpen("/proj/src/a.ts", "let a", "typescript");
        await second.didChange("/proj/src/a.ts", "let a = 2");
        expect(about("didChange").map((m) => [m.params.textDocument.version, m.params.contentChanges[0].text])).toEqual([
            [2, "let a = 1"],
            [3, "let a"],
            [4, "let a = 2"],
        ]);
        await first.dispose();
        await second.dispose();
    });

    it("is opened again for a new client after the panes holding it stopped being served", async () => {
        const first = await aReadyClient();
        await first.didOpen("/proj/src/a.ts", "let a", "typescript");
        hear({ method: NOT_ON_HOST_NOTICE, params: {} });
        const second = await aReadyClient();
        await second.didOpen("/proj/src/a.ts", "let a", "typescript");
        expect(about("didOpen")).toHaveLength(2);
        await second.dispose();
        await first.dispose();
    });
});
