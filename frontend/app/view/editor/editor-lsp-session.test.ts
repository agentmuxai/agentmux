// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    clients: [] as any[],
    reconnect: new Set<() => void>(),
    startMode: "ready" as "ready" | "initializing",
    disposeWait: null as Promise<void> | null,
}));

vi.mock("@/store/global", () => ({ settingsAtom: () => ({}) }));
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (fn: () => void) => {
        h.reconnect.add(fn);
        return () => {
            h.reconnect.delete(fn);
        };
    },
}));
vi.mock("./lsp/lsp-client", () => {
    class FakeLsp {
        id: number;
        language: string;
        filePath: string;
        state: { kind: string; capabilities?: unknown };
        starts = 0;
        opened: { path: string; content: string; language: string }[] = [];
        disposed = 0;
        private cb: ((state: unknown) => void) | undefined;

        constructor(language: string, filePath: string) {
            this.id = h.clients.length + 1;
            this.language = language;
            this.filePath = filePath;
            this.state = { kind: "starting" };
            h.clients.push(this);
        }

        onStateChange(cb: (state: unknown) => void) {
            this.cb = cb;
            return () => {
                this.cb = undefined;
            };
        }

        async start() {
            this.starts += 1;
            this.state = h.startMode === "ready" ? { kind: "ready", capabilities: {} } : { kind: "initializing" };
            this.cb?.(this.state);
            return true;
        }

        getState() {
            return this.state;
        }

        getWorkspaceRoot() {
            return "/work";
        }

        getOpenedFileUri() {
            const last = this.opened[this.opened.length - 1];
            return last ? `file://${last.path}` : null;
        }

        async didOpen(path: string, content: string, language: string) {
            this.opened.push({ path, content, language });
        }

        async didChange() {}

        async didClose() {}

        async dispose() {
            this.disposed += 1;
            this.state = { kind: "disposed" };
            const wait = h.disposeWait;
            if (wait) await wait;
        }
    }
    return { LspClient: FakeLsp };
});
vi.mock("./lsp/lsp-extensions", () => ({ lspDiagnosticsExtension: () => [[], () => {}] }));

import { LspSession } from "./editor-lsp-session";

const flush = async () => {
    for (let i = 0; i < 20; i++) await Promise.resolve();
};

describe("LspSession reconnect", () => {
    let currentPath: string;
    let currentLanguage: string;
    let currentText: string;
    let session: LspSession;

    beforeEach(() => {
        h.clients.length = 0;
        h.reconnect.clear();
        h.startMode = "ready";
        h.disposeWait = null;
        currentPath = "/work/a.ts";
        currentLanguage = "typescript";
        currentText = "initial text";
        const cm = {
            view: {
                state: {
                    doc: {
                        toString: () => currentText,
                    },
                },
                dispatch: vi.fn(),
            },
        };
        const model = {
            filePathAtom: () => currentPath,
            languageAtom: () => currentLanguage,
            contentAtom: () => "stale model text",
        };
        session = new LspSession(model as never, cm as never, { reconfigure: () => {} } as never);
    });

    const reconnect = async () => {
        for (const fn of [...h.reconnect]) fn();
        await flush();
    };

    it("restarts a ready session with a new client and didOpen of the current text", async () => {
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        expect(h.clients).toHaveLength(1);
        expect(h.reconnect.size).toBe(1);

        currentText = "typed since the server opened it";
        await reconnect();
        expect(h.clients).toHaveLength(2);
        expect(h.clients[0].disposed).toBe(1);
        expect(h.clients[1].starts).toBe(1);
        expect(h.clients[1].opened).toEqual([
            { path: "/work/a.ts", content: "typed since the server opened it", language: "typescript" },
        ]);
    });

    it("restarts an initializing session too", async () => {
        h.startMode = "initializing";
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        expect(h.clients[0].getState().kind).toBe("initializing");

        await reconnect();
        expect(h.clients).toHaveLength(2);
        expect(h.clients[1].starts).toBe(1);
        expect(h.clients[1].opened[0].content).toBe("initial text");
    });

    it("restarts a crashed session on reconnect and opens the live text", async () => {
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        h.clients[0].state = { kind: "crashed", error: "the pipe is closed" };
        currentText = "typed while the connection was down";

        await reconnect();
        expect(h.clients).toHaveLength(2);
        expect(h.clients[0].disposed).toBe(1);
        expect(h.clients[1].starts).toBe(1);
        expect(h.clients[1].opened).toEqual([
            { path: "/work/a.ts", content: "typed while the connection was down", language: "typescript" },
        ]);
    });

    it("starts nothing after the session is disposed", async () => {
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        await session.teardown();
        expect(h.reconnect.size).toBe(0);
        currentText = "changed after dispose";
        await reconnect();
        expect(h.clients).toHaveLength(1);
        expect(h.clients[0].starts).toBe(1);
    });

    it("does not overwrite another file opened while the reconnect teardown waits", async () => {
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        let releaseDispose!: () => void;
        h.disposeWait = new Promise<void>((resolve) => (releaseDispose = resolve));
        await reconnect();
        expect(h.clients[0].disposed).toBe(1);

        currentPath = "/work/b.ts";
        currentLanguage = "typescript";
        currentText = "text of B";
        await session.startIfSupported("/work/b.ts", "typescript", "text of B");
        expect(h.clients).toHaveLength(2);
        expect(h.clients[1].opened).toEqual([
            { path: "/work/b.ts", content: "text of B", language: "typescript" },
        ]);

        h.disposeWait = null;
        releaseDispose();
        await flush();
        expect(h.clients).toHaveLength(2);
        expect(h.clients[1].starts).toBe(1);
        expect(h.clients[1].opened).toEqual([
            { path: "/work/b.ts", content: "text of B", language: "typescript" },
        ]);
    });

    it("starts no new client when the pane tears down while the reconnect teardown waits", async () => {
        await session.startIfSupported("/work/a.ts", "typescript", "initial text");
        let releaseDispose!: () => void;
        h.disposeWait = new Promise<void>((resolve) => (releaseDispose = resolve));
        await reconnect();
        expect(h.clients[0].disposed).toBe(1);

        await session.teardown();
        h.disposeWait = null;
        releaseDispose();
        await flush();
        expect(h.clients).toHaveLength(1);
        expect(h.clients[0].starts).toBe(1);
        expect(h.reconnect.size).toBe(0);
    });
});
