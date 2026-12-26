// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A copy or move that ended while the app was disconnected sent its last event to nobody.

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    reconnect: [] as (() => void)[],
    running: vi.fn(async (_c: unknown, _req: { op_ids: string[] }) => ({ running: [] as string[] })),
    next: 0,
    emit: (_data: unknown) => {},
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FsOpStartCommand: async () => ({ op_id: `op${++h.next}` }),
        FsOpRunningCommand: h.running,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: unknown, fn: (data: unknown) => void) => {
        h.emit = fn;
        return () => {};
    },
}));
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (fn: () => void) => {
        h.reconnect.push(fn);
        return () => void h.reconnect.splice(h.reconnect.indexOf(fn), 1);
    },
}));

import { appLocale, bindAppLocaleSetting } from "@/app/i18n/i18n";
import { FilesOps, opFinishedText, opProgressParts, type OpView } from "./files-ops";

const reconnect = async () => {
    for (const fn of h.reconnect) fn();
    for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

describe("file jobs after the app reconnects", () => {
    it("drops the one srv no longer runs, says so, and keeps the one still running", async () => {
        const ops = new FilesOps("block-1");
        const finished: OpView[] = [];
        ops.onFinished = (op) => finished.push(op);
        await ops.start("move", ["/a/report.pdf"], "/b");
        await ops.start("copy", ["/a/notes.md"], "/b");
        h.running.mockResolvedValueOnce({ running: ["op2"] });

        await reconnect();

        expect(h.running).toHaveBeenLastCalledWith({}, { op_ids: ["op1", "op2"] });
        expect(ops.ops().map((o) => o.op_id)).toEqual(["op2"]);
        expect(finished.map((o) => o.op_id)).toEqual(["op1"]);
        expect(opFinishedText(finished[0])).toEqual({ text: "The move of report.pdf ended while the app was reconnecting: check the folder", tone: "info" });
        ops.dispose();
        expect(h.reconnect).toEqual([]);
    });

    it("leaves every job when srv can't be asked", async () => {
        const ops = new FilesOps("block-2");
        await ops.start("copy", ["/a/notes.md"], "/b");
        h.running.mockRejectedValueOnce(new Error("timeout"));
        await reconnect();
        expect(ops.ops()).toHaveLength(1);
        ops.dispose();
    });
});

describe("a file job's status line", () => {
    const op = (over: Partial<OpView>): OpView =>
        ({ op_id: "o", kind: "copy", state: "done", done_items: 2, total_items: 3, done_bytes: 1, total_bytes: 4, label: "a.txt", ...over }) as OpView;
    const failures = (n: number) => Array.from({ length: n }, (_, i) => ({ path: `/a/f${i}`, ok: false, error: "denied" }));

    const all = () => [
        ...(["copy", "move"] as const).flatMap((kind) => [
            opProgressParts(op({ kind, state: "running" })).head,
            opProgressParts(op({ kind, state: "running" })).tail,
            opFinishedText(op({ kind })).text,
            opFinishedText(op({ kind, unseen: true })).text,
            opFinishedText(op({ kind, state: "canceled" })).text,
            opFinishedText(op({ kind, state: "failed" })).text,
            opFinishedText(op({ kind, done_items: 3, failures: failures(1) })).text,
            opFinishedText(op({ kind, done_items: 3, failures: failures(3) })).text,
        ]),
    ];

    it("reads as before in English", () => {
        expect(all().slice(0, 8)).toEqual([
            "Copying a.txt",
            " · 3 of 3 · 25%",
            "Copied a.txt",
            "The copy of a.txt ended while the app was reconnecting: check the folder",
            "Copy canceled after 2 of 3",
            "Couldn't copy: it failed",
            "Copied 2 of 3; f0: denied",
            "Copied 0 of 3; f0: denied (and 2 more)",
        ]);
        expect(all().slice(8, 11)).toEqual(["Moving a.txt", " · 3 of 3 · 25%", "Moved a.txt"]);
    });

    it("follows the app's language", async () => {
        const english = all();
        bindAppLocaleSetting(() => "en-XA", () => true);
        try {
            await vi.waitFor(() => expect(appLocale()).toBe("en-XA"));
            expect(all().filter((text, i) => text === english[i])).toEqual([]);
        } finally {
            bindAppLocaleSetting(() => undefined);
        }
    });

    it("counts several sources in the app's language", async () => {
        const started = async () => {
            const ops = new FilesOps("block-3");
            await ops.start("copy", ["/a/x", "/a/y"], "/b");
            const [first] = ops.ops();
            ops.dispose();
            return first.label;
        };
        expect(await started()).toBe("2 items");
        bindAppLocaleSetting(() => "en-XA", () => true);
        try {
            await vi.waitFor(() => expect(appLocale()).toBe("en-XA"));
            expect(await started()).not.toBe("2 items");
        } finally {
            bindAppLocaleSetting(() => undefined);
        }
    });
});

describe("what a finished job over SSH says is not kept", () => {
    const note = "Tags and other extended attributes aren't kept over SSH.";
    /** Starts a job between `where`, has srv end it as `end`, and answers what the status line says. */
    const said = async (kind: "copy" | "move", where: { sourceConnection?: string; connection?: string }, end: Partial<OpView> = {}) => {
        const ops = new FilesOps("block-3");
        const finished: OpView[] = [];
        ops.onFinished = (op) => finished.push(op);
        const op_id = await ops.start(kind, ["/a/notes.md"], "/b", where);
        h.emit({ op_id, kind, state: "done", done_items: 1, total_items: 1, done_bytes: 1, total_bytes: 1, ...end });
        ops.dispose();
        return opFinishedText(finished[0]).text;
    };

    it("says so for a copy or a move between two machines, and a copy on one host", async () => {
        expect(await said("copy", { connection: "me@box" })).toBe(`Copied notes.md. ${note}`);
        expect(await said("move", { sourceConnection: "me@box" })).toBe(`Moved notes.md. ${note}`);
        expect(await said("copy", { sourceConnection: "me@box", connection: "me@box" })).toBe(`Copied notes.md. ${note}`);
        expect(await said("move", { sourceConnection: "me@box", connection: "me@other" })).toBe(`Moved notes.md. ${note}`);
    });

    it("says nothing for a job on this computer, or a move on one host, which is a rename there", async () => {
        expect(await said("copy", {})).toBe("Copied notes.md");
        expect(await said("move", { sourceConnection: "me@box", connection: "me@box" })).toBe("Moved notes.md");
    });

    it("says it with the failures when something did land, and not when nothing did", async () => {
        const failures = [{ path: "/a/x", ok: false, error: "no" }];
        expect(await said("copy", { connection: "me@box" }, { done_items: 2, total_items: 2, failures })).toBe(`Copied 1 of 2; x: no. ${note}`);
        expect(await said("copy", { connection: "me@box" }, { failures })).toBe("Copied 0 of 1; x: no");
        expect(await said("copy", { connection: "me@box" }, { state: "failed", error: "gone" })).toBe("Couldn't copy: gone");
    });
});
