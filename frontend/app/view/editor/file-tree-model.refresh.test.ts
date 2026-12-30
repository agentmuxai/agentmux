// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A Refresh or a rename re-reads the open folders; their rows stay while the new listing is on its way. */

import { describe, expect, it, vi } from "vitest";

const listDir = vi.hoisted(() => vi.fn());
vi.mock("@/app/fs/list-dir", () => ({ listDir: (path: string) => listDir(path) }));

import { FileTreeModel } from "./file-tree-model";

describe("FileTreeModel.refresh", () => {
    it("keeps a folder's entries while it is re-read, then shows the new ones", async () => {
        const entry = (name: string) => ({ name, is_dir: false, is_symlink: false });
        listDir.mockResolvedValue({ path: "/w", entries: [entry("a.ts")] });
        const model = new FileTreeModel();
        await model.expandFolder("/w");

        let answer!: (v: unknown) => void;
        listDir.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        const refreshing = model.refresh();

        expect(model.getNodeData("/w")?.entries?.map((e) => e.name)).toEqual(["a.ts"]);
        answer({ path: "/w", entries: [entry("b.ts")] });
        await refreshing;
        expect(model.getNodeData("/w")?.entries?.map((e) => e.name)).toEqual(["b.ts"]);
    });
});
