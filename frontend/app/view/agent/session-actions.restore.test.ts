// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const pushed: any[] = [];
let restoreImpl: () => Promise<any> = async () => ({});
let archiveImpl: () => Promise<any> = async () => ({});

vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: (n: any) => pushed.push(n) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SessionRestoreCommand: () => restoreImpl(), SessionArchiveCommand: () => archiveImpl() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: vi.fn() }));
vi.mock("@/app/i18n/i18n", () => ({
    t: (key: string, vars?: Record<string, unknown>) =>
        vars ? `${key} ${Object.entries(vars).map(([k, v]) => `${k}=${v}`).join(" ")}` : key,
}));

import { archiveSession, restoreMessage, restoreSession } from "./session-actions";

const result = (over: Record<string, unknown>) => ({
    block_id: "b",
    restored_bytes: 0,
    outcome: "restored",
    lines: 0,
    archived_at_ms: 0,
    ...over,
});

describe("what a Restore says", () => {
    beforeEach(() => {
        pushed.length = 0;
    });

    it("names the lines restored and the archive's date", () => {
        const m = restoreMessage(result({ lines: 12, archived_at_ms: Date.UTC(2026, 10, 7, 12) }));
        expect(m.type).toBe("info");
        expect(m.text).toContain("session.restore.restored");
        expect(m.text).toContain("lines=12");
        expect(m.text).not.toContain("date=an earlier");
    });

    it("says why nothing came back when the pane's own transcript is newer", () => {
        const m = restoreMessage(result({ outcome: "kept_live", lines: 340, archived_at_ms: Date.UTC(2026, 10, 7, 12) }));
        expect(m.type).toBe("warning");
        expect(m.text).toContain("session.restore.keptLive");
        expect(m.text).toContain("lines=340");
    });

    it("has words for an archive with no date", () => {
        expect(restoreMessage(result({ lines: 1 })).text).toContain("session.restore.anEarlierDate");
    });

    it("shows the result as a notification after every Restore", async () => {
        restoreImpl = async () => result({ outcome: "kept_live", lines: 5, archived_at_ms: 1 });
        await restoreSession("b");
        expect(pushed).toHaveLength(1);
        expect(pushed[0].type).toBe("warning");
    });

    it("shows a failed Restore as an error, and still reports it to the caller", async () => {
        restoreImpl = async () => {
            throw new Error("archive file is gone");
        };
        await expect(restoreSession("b")).rejects.toThrow("archive file is gone");
        expect(pushed).toHaveLength(1);
        expect(pushed[0].type).toBe("error");
        expect(pushed[0].message).toContain("archive file is gone");
    });

    it("shows a failed Archive as an error, and still reports it to the caller", async () => {
        archiveImpl = async () => {
            throw new Error("No space left on device");
        };
        await expect(archiveSession("b")).rejects.toThrow("No space left on device");
        expect(pushed).toHaveLength(1);
        expect(pushed[0]).toMatchObject({ type: "error", title: "session.archive.failedTitle", message: "No space left on device" });
    });
});
