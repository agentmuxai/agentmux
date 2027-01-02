// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/**
 * An agent left a pane while messages the person had typed there still waited (Move here): each of them is in the message
 * box of the pane that has the agent, once, with its files, and what the person is typing there stays. The box is the
 * composer's own code on a real textarea; the RPC calls and the tray are stand-ins.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WordsReturnedEvent } from "@/types/rpc/WordsReturnedEvent";

const hub = vi.hoisted(() => ({
    handlers: new Map<string, (data: unknown) => void>(),
    draft: null as string | null,
    /** When srv stored the draft. */
    savedAt: 1,
    draftFiles: [] as { id: string; name: string }[],
    tray: [] as { id: string; name: string }[],
    answer: undefined as Promise<void> | undefined,
    tray_answer: undefined as Promise<void> | undefined,
}));

vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (type: string, handler: (data: unknown) => void, scope: string) => {
        hub.handlers.set(`${type} ${scope}`, handler);
        return () => hub.handlers.delete(`${type} ${scope}`);
    },
    muxEventSubscribe: () => () => {},
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputDraftCommand: async (_c: unknown, d: { text?: string; take_files?: boolean }) => {
            if (d.text !== undefined) hub.draft = d.text;
            const now = { text: hub.draft ?? undefined, saved_at: hub.draft ? hub.savedAt : undefined, files: d.take_files ? hub.draftFiles.splice(0) : undefined };
            await hub.answer;
            return now;
        },
    },
}));
vi.mock("./attachments/attachment-draft", () => ({
    getAttachmentDraft: () => ({
        refs: () => hub.tray,
        restoreRefs: async (files: { id: string; name: string }[]) => {
            if (files.length > 0) await hub.tray_answer;
            hub.tray.push(...files);
        },
    }),
}));

import { flushAgentDraft, resetAgentInputHistoryForTests } from "./agent-input-history";
import { noteComposerOpenedWith, useComposerRestore } from "./composer-restore";
import { handleInput, restoreDraftOnMount, setComposerValue } from "./components/composer-actions";
import type { ComposerCtx } from "./components/composer-context";
import { getComposerDraft, resetReloadPersistenceForTests, setComposerDraft } from "./reload-persistence";
import { registerReturnedWords } from "./returned-words";
import { getAttachmentDraft } from "./attachments/attachment-draft";

const HERE = "pane-here";
const THERE = "pane-there";
const cleanups: (() => void)[] = [];

/** The composer of pane `HERE`, mounted. */
function openBox(): HTMLTextAreaElement {
    const ta = document.body.appendChild(document.createElement("textarea"));
    const c = {
        textarea: () => (ta.isConnected ? ta : undefined),
        draftBlockId: HERE,
        historyAgent: "uid-a",
        attachmentDraft: getAttachmentDraft(HERE),
        props: {},
        sentHistory: [],
        hist: { pos: 0, draft: "" },
        setIsBangCmd: () => {},
        autocompletePrefix: () => null,
        setAutocompletePrefix: () => {},
        setAutocompleteMatches: () => {},
        commands: () => [],
    } as unknown as ComposerCtx;
    createRoot((dispose) => {
        useComposerRestore(HERE, () => (ta.isConnected ? ta : undefined), (text) => setComposerValue(c, text));
        ta.addEventListener("input", () => handleInput(c));
        restoreDraftOnMount(c);
        cleanups.push(() => (dispose(), ta.remove()));
    });
    return ta;
}

const model = { state: { pending: [] as unknown[] }, dispatchPane: vi.fn() };
const settled = () => new Promise((r) => setTimeout(r, 5));

/** srv says the words came back, having put them in the draft first. */
async function returned(texts: string[], more: Partial<WordsReturnedEvent> = {}, pane = HERE): Promise<void> {
    const messages = texts.map((text) => ({ text, files: [], held: false }));
    const data: WordsReturnedEvent = { from_block: THERE, to_block: HERE, agent_id: "uid-a", messages, in_draft: true, draft_saved_at: 5, ...more };
    hub.handlers.get(`agent-words-returned block:${pane}`)?.(data);
    await settled();
}

beforeEach(() => {
    cleanups.push(registerReturnedWords(HERE, model as never), registerReturnedWords(THERE, model as never));
});
afterEach(() => {
    for (const c of cleanups.splice(0).reverse()) c();
    Object.assign(hub, { draft: null, savedAt: 1, draftFiles: [], tray: [], answer: undefined, tray_answer: undefined });
    hub.handlers.clear();
    model.state.pending = [];
    noteComposerOpenedWith(HERE, { text: "", savedAt: 0 });
    model.dispatchPane.mockReset();
    resetReloadPersistenceForTests();
    // A draft write still waiting is this test's, not the next one's.
    resetAgentInputHistoryForTests();
    sessionStorage.clear();
});

describe("the message box of the pane that has the agent now", () => {
    it("gets the words behind what the person is typing, whose cursor stays where it is", async () => {
        const ta = openBox();
        await settled();
        ta.value = "half a thought";
        ta.setSelectionRange(4, 4);
        await returned(["first", "second"]);
        expect(ta.value).toBe("half a thought\n\nfirst\n\nsecond");
        expect([ta.selectionStart, ta.selectionEnd]).toEqual([4, 4]);
        expect(getComposerDraft(HERE)).toBe(ta.value);
    });

    it("gets them when it is empty, and does not take the keyboard", async () => {
        const ta = openBox();
        await settled();
        await returned(["first"]);
        expect(ta.value).toBe("first");
        expect(document.activeElement).not.toBe(ta);
    });

    it.each(["before", "after"])("shows them once when it opens at that moment and srv wrote the draft %s it was read", async (wrote) => {
        let answer = () => {};
        hub.answer = new Promise((r) => (answer = r));
        if (wrote === "before") Object.assign(hub, { draft: "typed earlier\n\nfirst", savedAt: 5 });
        else hub.draft = "typed earlier";
        const ta = openBox();
        await returned(["first"]);
        answer();
        await settled();
        expect(ta.value).toBe("typed earlier\n\nfirst");
    });

    it.each(["typed there", "read from the draft of before"])("gets them also when the same words are in it already, %s", async (how) => {
        if (how !== "typed there") hub.draft = "continue";
        const ta = openBox();
        await settled();
        if (how === "typed there") ta.value = "continue";
        await returned(["continue"]);
        expect(ta.value).toBe("continue\n\ncontinue");
    });

    it("shows each once when it opens after srv wrote two and before it says so", async () => {
        Object.assign(hub, { draft: "one\n\ntwo", savedAt: 6 });
        const ta = openBox();
        await settled();
        await returned(["one"]);
        await returned(["two"], { draft_saved_at: 6 });
        await returned(["two"], { draft_saved_at: 7 });
        expect(ta.value).toBe("one\n\ntwo\n\ntwo");
    });

    it("has their files in the tray once, whoever brought them", async () => {
        const [a, b] = ["a", "b"].map((id) => ({ id, name: `${id}.txt` }));
        openBox();
        await settled();
        hub.tray.push(a);
        hub.draftFiles.push(a, b);
        await returned([], { messages: [{ text: "look", files: [a, b], held: false }] });
        expect(hub.tray).toEqual([a, b]);
        expect(hub.draftFiles).toEqual([]);
    });

    it("gets what is returned later behind what came first, also when the first has files", async () => {
        const ta = openBox();
        await settled();
        ta.value = "half a line";
        hub.tray_answer = new Promise((r) => setTimeout(r, 20));
        await returned([], { messages: [{ text: "one", files: [{ id: "a", name: "a.txt" }], held: false }] });
        await returned(["two"]);
        await new Promise((r) => setTimeout(r, 40));
        expect(ta.value).toBe("half a line\n\none\n\ntwo");
    });

    it("gets them while their files are still being looked up", async () => {
        const ta = openBox();
        await settled();
        hub.tray_answer = new Promise(() => {});
        await returned([], { messages: [{ text: "one", files: [{ id: "a", name: "a.txt" }], held: false }] });
        expect(ta.value).toBe("one");
    });

    it("gets them while the files its own draft had are still being looked up", async () => {
        hub.draftFiles = [{ id: "a", name: "a.txt" }];
        hub.tray_answer = new Promise(() => {});
        const ta = openBox();
        await settled();
        await returned(["first"]);
        expect(ta.value).toBe("first");
    });

    it("is left to the agent's draft while it is closed", async () => {
        hub.draft = "typed earlier\n\nfirst";
        await returned(["first"]);
        expect(getComposerDraft(HERE)).toBeUndefined();
        const ta = openBox();
        await settled();
        expect(ta.value).toBe("typed earlier\n\nfirst");
    });

    it("keeps them while it is closed over half-typed text, which hides the agent's draft", async () => {
        setComposerDraft(HERE, "half a thought");
        hub.draft = "half a thought\n\nfirst";
        await returned(["first"]);
        const ta = openBox();
        await settled();
        expect(ta.value).toBe("half a thought\n\nfirst");
    });

    it("keeps them while it is closed when srv could not", async () => {
        await returned(["first"], { in_draft: false, draft_saved_at: undefined });
        expect(getComposerDraft(HERE)).toBe("first");
    });
});

/** A Shut down that keeps the agent's programs: the pane reopens on the same block, with this window's copy of the box. */
describe("the message box of a pane that comes back with its own copy", () => {
    const STORED = "half typed\n\nfirst\n\nsecond";

    it("shows what srv added to the stored draft behind the copy", async () => {
        setComposerDraft(HERE, "half typed");
        hub.draft = STORED;
        const ta = openBox();
        await settled();
        expect(ta.value).toBe(STORED);
        expect(getComposerDraft(HERE)).toBe(STORED);
    });

    it.each([
        ["with a copy of its own", "half typed", STORED, "half typedX", "half typedX\n\nfirst\n\nsecond"],
        ["with none", "", "first", "X", "X\n\nfirst"],
    ])("keeps a letter typed before the stored draft arrives, %s, and the cursor", async (_, copy, stored, typed, after) => {
        let answer = () => {};
        hub.answer = new Promise((r) => (answer = r));
        if (copy) setComposerDraft(HERE, copy);
        hub.draft = stored;
        const ta = openBox();
        await settled();
        ta.value = typed;
        ta.setSelectionRange(1, 1);
        answer();
        await settled();
        expect(ta.value).toBe(after);
        expect([ta.selectionStart, ta.selectionEnd]).toEqual([1, 1]);
        expect(getComposerDraft(HERE)).toBe(after);
    });

    it.each([
        ["first", "X\n\nfirst"],
        ["", "X"],
    ])("writes nothing over the stored draft before it has read it: %j", async (stored, after) => {
        let answer = () => {};
        hub.answer = new Promise((r) => (answer = r));
        hub.draft = stored;
        const ta = openBox();
        await settled();
        ta.value = "X";
        ta.dispatchEvent(new Event("input"));
        // What the timer of a draft write does, half a second later.
        void flushAgentDraft("uid-a");
        await settled();
        expect(hub.draft).toBe(stored);
        answer();
        await settled();
        await flushAgentDraft("uid-a");
        expect(hub.draft).toBe(after);
    });

    it.each(["half typed", "half typed and more", "something else"])("stays as it is when nothing was added to it: %s", async (copy) => {
        setComposerDraft(HERE, copy);
        hub.draft = "half typed";
        const ta = openBox();
        await settled();
        expect(ta.value).toBe(copy);
    });
});

it("the pane they waited in lists them no more, and keeps its own", async () => {
    const at = 1;
    model.state.pending = [
        { id: "m1", text: "first", delivered: at, waiting: { ahead: 0 } },
        { id: "m2", text: "first", delivered: at, waiting: { ahead: 1 } },
        { id: "m3", text: "still in the window" },
        { id: "m4", text: "first" },
    ];
    await returned(["first"], {}, THERE);
    expect(model.dispatchPane.mock.calls.map(([c]) => c)).toEqual([{ type: "PendingMessageRejected", id: "m1" }]);
    expect(getComposerDraft(THERE)).toBeUndefined();
});

it("an agent that left this AgentMux leaves them in the box of its own pane", async () => {
    model.state.pending = [{ id: "m1", text: "first", delivered: 1 }];
    const ta = openBox();
    await settled();
    await returned(["first"], { from_block: HERE });
    expect(ta.value).toBe("first");
    expect(model.dispatchPane).toHaveBeenCalledWith({ type: "PendingMessageRejected", id: "m1" });
});
