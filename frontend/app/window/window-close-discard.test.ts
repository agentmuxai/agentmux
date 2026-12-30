// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Text the person chose to discard as they closed the window is not stored again as the page goes. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WindowAgent } from "@/app/store/services";
import { registerUnsavedEditor, UnsavedQuestion } from "@/app/view/editor/editor-unsaved";
import { resetUnsavedTextForTests, unsavedTextOf, UnsavedTextKeeper } from "@/app/view/editor/editor-unsaved-text";

const h = vi.hoisted(() => ({
    agents: [] as WindowAgent[],
    closeFails: false,
    closed: 0,
    modals: [] as { props: any }[],
}));

/** What the real close does to the page: it says it is going. */
const pageGoes = () => window.dispatchEvent(new Event("pagehide"));

vi.mock("@/app/store/services", () => ({
    ObjectService: {},
    WindowService: { WindowAgents: async () => h.agents, DiscardWorkspaceOnClose: async () => {} },
}));
vi.mock("@/app/store/user-workspace", () => ({ workspaceName: () => "Default Workspace" }));
vi.mock("@/store/config-signals", () => ({ settingsAtom: () => ({ "agents:always_available": false }) }));
vi.mock("@/store/global", () => ({
    atoms: { client: () => null, muxWindow: () => ({ oid: "win-1" }) },
    openWindowEntriesAtom: () => [{ label: "main", windowId: "win-1" }],
    openFloatingPaneEntriesAtom: () => [],
    getApi: () => ({
        getAboutModalDetails: () => ({}),
        closeWindow: async () => {
            if (h.closeFails) throw new Error("the window would not close");
            h.closed += 1;
            pageGoes();
        },
        closeWindowByLabel: async () => {
            if (h.closeFails) throw new Error("the window would not close");
            h.closed += 1;
            pageGoes();
        },
    }),
    pushNotification: () => {},
}));
vi.mock("@/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/modalmodel", () => ({
    openModal: (_component: unknown, props: any) => void h.modals.push({ props }),
    modalsModel: { isModalOpen: () => false },
}));
vi.mock("./window-close-confirm", () => ({ WindowCloseConfirm: "WindowCloseConfirm" }));
vi.mock("@/app/store/mos", () => ({ makeORef: (type: string, id: string) => `${type}:${id}`, reloadMuxObject: async () => ({}) }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ revealForQuestion: async () => {} }));

import { requestCloseFloatingWindow, requestCloseWindow, requestRemoveWindow } from "./window-close";

const kept = () => unsavedTextOf("ed-1").map((text) => text.text);
let stop = () => {};

/** An Editor pane holding unsaved text, already stored for a reload, and its question. */
function editor(): UnsavedQuestion {
    const unsaved = [{ path: "/repo/notes.md", text: "a secret", hash: "" }];
    new UnsavedTextKeeper("ed-1", () => unsaved).flush();
    const question = new UnsavedQuestion();
    stop = registerUnsavedEditor("ed-1", { names: () => ["notes.md"], question });
    return question;
}

async function answered(question: UnsavedQuestion, discard: boolean, closing: Promise<void>): Promise<void> {
    await vi.waitFor(() => expect(question.names()).toEqual(["notes.md"]));
    question.answer(discard);
    await closing;
}

beforeEach(() => {
    sessionStorage.clear();
    h.agents = [];
    h.closeFails = false;
    h.closed = 0;
    h.modals = [];
});
afterEach(() => {
    stop();
    resetUnsavedTextForTests();
});

describe("closing a window after Discard", () => {
    it("keeps nothing of the discarded text as the page goes", async () => {
        const question = editor();
        await answered(question, true, requestCloseWindow());
        expect(h.closed).toBe(1);
        expect(kept()).toEqual([]);
        expect(Object.values({ ...sessionStorage }).join()).not.toContain("a secret");
    });

    it("does the same when the window is removed from its own status bar", async () => {
        const question = editor();
        await answered(question, true, requestRemoveWindow({ windowId: "win-1", label: "main" }, undefined, undefined, () => {}));
        expect(h.closed).toBe(1);
        expect(kept()).toEqual([]);
    });

    it("does the same for a floating pane closed by the system, and keeps the text if it stays", async () => {
        h.closeFails = true;
        const question = editor();
        await answered(question, true, requestCloseFloatingWindow("floating-1").catch(() => {}));
        expect(kept()).toEqual(["a secret"]);

        h.closeFails = false;
        await answered(question, true, requestCloseFloatingWindow("floating-1"));
        expect(h.closed).toBe(1);
        expect(kept()).toEqual([]);
    });

    it("drops nothing when the person keeps the text", async () => {
        const question = editor();
        await answered(question, false, requestCloseWindow());
        pageGoes();
        expect(kept()).toEqual(["a secret"]);
    });

    it("drops nothing while a later question is open, or once it is cancelled", async () => {
        h.agents = [{ block_id: "b", name: "Korp", working: true }];
        const question = editor();
        await answered(question, true, requestCloseWindow());
        expect(h.modals).toHaveLength(1);
        pageGoes();
        expect(kept()).toEqual(["a secret"]);
        h.modals[0].props.onConfirm(false);
        await vi.waitFor(() => expect(h.closed).toBe(1));
        expect(kept()).toEqual([]);
    });

    it("keeps the text again when the window then does not close", async () => {
        h.closeFails = true;
        const question = editor();
        const closing = requestCloseWindow().catch(() => {});
        await answered(question, true, closing);
        expect(kept()).toEqual(["a secret"]);
    });
});
