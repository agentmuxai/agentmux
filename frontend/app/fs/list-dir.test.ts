// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import type { FsEntry } from "@/types/rpc/FsEntry";

const h = vi.hoisted(() => ({ pages: [] as unknown[], calls: [] as unknown[] }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FsListCommand: async (_c: unknown, req: unknown) => {
            h.calls.push(req);
            return h.pages.shift();
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { compareEntries, listDir } from "./list-dir";

const entry = (name: string, is_dir = false): FsEntry => ({ name, is_dir, is_symlink: false, hidden: false, readonly: false });

beforeEach(() => {
    h.pages = [];
    h.calls = [];
});

describe("listDir", () => {
    it("reads every page and answers with folders first, then files, each by lower-cased name", async () => {
        h.pages = [
            { path: "/r", entries: [entry("b.ts"), entry("Zed", true), entry("A.ts")], cursor: "c1" },
            { path: "/r", entries: [entry("alpha", true), entry("a.md")] },
        ];
        const listing = await listDir("~");
        expect(listing.path).toBe("/r");
        expect(listing.entries.map((e) => e.name)).toEqual(["alpha", "Zed", "a.md", "A.ts", "b.ts"]);
        expect(h.calls).toEqual([
            { path: "~", cursor: undefined, limit: 5000 },
            { path: "~", cursor: "c1", limit: 5000 },
        ]);
    });

    it("throws the folder's error rather than answering with no entries", async () => {
        h.pages = [{ path: "/r", entries: [], error: { kind: "permission_denied", message: "Not allowed to open /r" } }];
        await expect(listDir("/r")).rejects.toThrow("Not allowed to open /r");
    });

    it("gives up on a folder whose pages never end", async () => {
        h.pages = Array.from({ length: 300 }, () => ({ path: "/r", entries: [], cursor: "more" }));
        await expect(listDir("/r")).rejects.toThrow(/too many entries/);
    });
});

describe("compareEntries", () => {
    it("puts folders before files and orders names the way the old listing did", () => {
        const names = [entry("b"), entry("A"), entry("c", true), entry("B", true)].sort(compareEntries).map((e) => e.name);
        expect(names).toEqual(["B", "c", "A", "b"]);
    });
});
