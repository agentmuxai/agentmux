// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's file entries (palette-files.ts), built from a fixture crawl:
// the crawl itself is the Files find's machinery (its tests cover it, `.git`/
// `node_modules` skipping included); here the palette's reading of a crawl is
// — files only, name as the label, folder as the detail, relative path as the
// words — and that choosing one opens it through the file opener.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { appendBatch, consentRootOf, fileEntries } from "./palette-files";
import type { FsEntry } from "@/types/rpc/FsEntry";

const h = vi.hoisted(() => ({
    openPathLink: vi.fn(async (..._args: unknown[]) => {}),
    mac: true,
}));

vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/util/platformutil")>()),
    isMacOS: () => h.mac,
}));

vi.mock("@/app/element/link-destinations", () => ({ openPathLink: h.openPathLink }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => {
    // Any other command is a no-op: modules in the import graph fire-and-forget at load, and only FsList matters here.
    const RpcApi = new Proxy(
        { FsListCommand: vi.fn(async () => ({ entries: [], cursor: null })) },
        { get: (target, prop) => (prop in target ? Reflect.get(target, prop) : async () => ({})) },
    );
    return { RpcApi };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

beforeEach(() => {
    h.openPathLink.mockClear();
    h.mac = true;
});

const file = (name: string): FsEntry => ({ name, is_dir: false, is_symlink: false, hidden: false, readonly: false });
const dir = (name: string): FsEntry => ({ name, is_dir: true, is_symlink: false, hidden: false, readonly: false });

const ROOT = "C:/work/project";

describe("file entries", () => {
    it("lists files only: the file's name as the label, its folder (relative) as the detail", () => {
        const entries = fileEntries(ROOT, [dir("src"), file("README.md"), file("src/main.ts"), file("src/lib/util.ts")]);
        expect(entries.map((e) => e.label)).toEqual(["README.md", "main.ts", "util.ts"]);
        expect(entries[0].detail).toBe("project");
        expect(entries[1].detail).toBe("src");
        expect(entries[2].detail).toBe("src/lib");
        expect(entries[0].category).toBe("WorkspaceFiles");
        expect(entries[2].keywords).toBe("src/lib/util.ts");
    });

    it("choosing a file opens it in the Editor at its path under the root", async () => {
        const entry = fileEntries(ROOT, [file("src/main.ts")])[0];
        await entry.execute({ forceNew: false });
        expect(h.openPathLink).toHaveBeenCalledWith("C:/work/project/src/main.ts", {});
    });

    it("Shift+Enter opens the file in a window of its own", async () => {
        const entry = fileEntries(ROOT, [file("README.md")])[0];
        await entry.execute({ forceNew: true });
        expect(h.openPathLink).toHaveBeenCalledWith("C:/work/project/README.md", { floating: true });
    });

    it("judges a folder's consent root as the Files pane does: known protected places and volumes, case aside", () => {
        const places = [
            { id: "home", kind: "home", path: "/Users/u" },
            { id: "desktop", kind: "known", path: "/Users/u/Desktop" },
            { id: "documents", kind: "known", path: "/Users/u/Documents" },
        ];
        expect(consentRootOf("/Users/u/Documents/report.txt", places)).toBe("/Users/u/Documents");
        expect(consentRootOf("/users/u/documents/report.txt", places)).toBe("/Users/u/Documents");
        expect(consentRootOf("/Users/u/Desktop", places)).toBe("/Users/u/Desktop");
        expect(consentRootOf("/Volumes/Data/file.bin", places)).toBe("/Volumes");
        expect(consentRootOf("/Users/u/src/main.ts", places)).toBeNull();
        expect(consentRootOf("/Users/u", places)).toBeNull();
    });

    it("judges nothing off macOS: no other OS asks, and no consent is recorded there to ask against", () => {
        h.mac = false;
        const places = [
            { id: "home", kind: "home", path: "/Users/u" },
            { id: "documents", kind: "known", path: "/Users/u/Documents" },
        ];
        expect(consentRootOf("/Users/u/Documents/report.txt", places)).toBeNull();
        expect(consentRootOf("/Volumes/Data/file.bin", places)).toBeNull();
    });

    it("collection trims each batch to the allowance a huge folder cannot burst past the cap", () => {
        const collected: FsEntry[] = [];
        appendBatch(collected, [file("a.ts"), file("b.ts"), file("c.ts")], 2);
        expect(collected.map((e) => e.name)).toEqual(["a.ts", "b.ts"]);
        appendBatch(collected, [file("d.ts")], 2);
        expect(collected.map((e) => e.name)).toEqual(["a.ts", "b.ts"]);
        appendBatch(collected, [file("e.ts"), file("f.ts")], 4);
        expect(collected.map((e) => e.name)).toEqual(["a.ts", "b.ts", "e.ts", "f.ts"]);
    });

    it("a root written with a trailing separator joins the same way", async () => {
        const entry = fileEntries("C:/work/project/", [file("a.ts")])[0];
        await entry.execute({ forceNew: false });
        expect(h.openPathLink).toHaveBeenCalledWith("C:/work/project/a.ts", {});
    });
});
