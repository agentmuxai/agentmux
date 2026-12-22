// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { recycleBlockers } from "@/app/store/recycle-blockers";
import { saveForReload } from "@/app/store/recycle-savers";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode } from "../../../agent-model/types";
import {
    SEARCH_DEBOUNCE_MS,
    SEARCH_REFRESH_MS,
    SEARCH_SLOW_MS,
    useInSessionSearch,
    type UseInSessionSearchOptions,
} from "./useInSessionSearch";

describe("useInSessionSearch", () => {
    it("an open search does not block a renderer recycle: it is written down for the reload", async () => {
        const { search, dispose } = createRoot((d) => ({
            search: useInSessionSearch({ blockId: "b-open", document: () => [] }),
            dispose: d,
        }));
        search.setVisible(true);
        expect(recycleBlockers()).toEqual([]);
        await saveForReload();
        expect(sessionStorage.getItem("agentmux:find-in-pane:b-open")).not.toBeNull();
        dispose();
        sessionStorage.clear();
    });

    it("a closed search writes nothing down", async () => {
        const { search, dispose } = createRoot((d) => ({
            search: useInSessionSearch({ blockId: "b-closed", document: () => [] }),
            dispose: d,
        }));
        search.setVisible(true);
        search.close();
        await saveForReload();
        expect(sessionStorage.getItem("agentmux:find-in-pane:b-closed")).toBeNull();
        dispose();
    });

    it("tells the caller when the search ends", () => {
        const onClose = vi.fn();
        const { search, dispose } = createRoot((d) => ({
            search: useInSessionSearch({ document: () => [], onClose }),
            dispose: d,
        }));
        search.setVisible(true);
        expect(onClose).not.toHaveBeenCalled();
        search.close();
        expect(onClose).toHaveBeenCalledOnce();
        dispose();
    });
});

const md = (id: string, content: string): DocumentNode => ({ type: "markdown", id, content }) as DocumentNode;
const immediate = { now: () => 0, yieldNow: () => Promise.resolve() };

describe("useInSessionSearch: the pass", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    function open(initial: DocumentNode[], extra: Partial<UseInSessionSearchOptions> = {}) {
        const [doc, setDoc] = createSignal(initial);
        const jumpTo = vi.fn();
        const onNoMatch = vi.fn();
        const made = createRoot((dispose) => ({
            search: useInSessionSearch({ document: doc, jumpTo, onNoMatch, clock: immediate, ...extra }),
            dispose,
        }));
        made.search.setVisible(true);
        return { ...made, setDoc, jumpTo, onNoMatch };
    }

    it("waits for a pause in typing, then searches once for the last text", async () => {
        const { search, jumpTo, dispose } = open([md("a", "alpha"), md("b", "beta")]);
        search.performSearch("a");
        search.performSearch("al");
        search.performSearch("alp");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS - 1);
        expect(search.matches()).toEqual([]);
        await vi.advanceTimersByTimeAsync(1);
        expect(search.matches()).toEqual(["a"]);
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("a", 0);
        dispose();
    });

    it("starts at the first match from the row at the top of the screen", async () => {
        const doc = [md("a", "hit"), md("b", "no"), md("c", "hit"), md("d", "hit")];
        const { search, jumpTo, dispose } = open(doc, { topNodeId: () => "b" });
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matches()).toEqual(["a", "c", "d"]);
        expect(search.currentIndex()).toBe(1);
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("c", 0);
        dispose();
    });

    it("keeps the current match by id while it still matches, and moves on from the top row when it does not", async () => {
        const doc = [md("a", "hello"), md("b", "help"), md("c", "hello again")];
        const { search, jumpTo, dispose } = open(doc, { topNodeId: () => "b" });
        search.performSearch("hel");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.highlightId()).toBe("b");
        search.performSearch("hell");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        // "b" no longer matches: the first from the top row ("b") is "c".
        expect(search.highlightId()).toBe("c");
        search.performSearch("hello a");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.highlightId()).toBe("c");
        expect(jumpTo.mock.calls).toEqual([["b", 0], ["c", 0]]);
        dispose();
    });

    it("adds rows that arrive while it is open, without moving the view or the current match", async () => {
        const doc = [md("a", "hit one"), md("b", "hit two")];
        const { search, setDoc, jumpTo, dispose } = open(doc);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        search.next();
        expect(search.highlightId()).toBe("b");
        jumpTo.mockClear();
        setDoc([md("z", "hit zero"), ...doc, md("c", "hit three")]);
        await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
        expect(search.matches()).toEqual(["z", "a", "b", "c"]);
        expect(search.highlightId()).toBe("b");
        expect(search.currentIndex()).toBe(2);
        expect(jumpTo).not.toHaveBeenCalled();
        dispose();
    });

    it("rows that first match after a search with none are counted, not marked: the first step picks one and jumps", async () => {
        const base = [md("a", "alpha")];
        const { search, setDoc, jumpTo, dispose } = open(base);
        search.performSearch("zeta");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matchCount()).toBe(0);
        setDoc([...base, md("z", "zeta arrives")]);
        await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
        expect(search.matches()).toEqual(["z"]);
        expect(search.currentIndex()).toBe(-1);
        expect(search.highlightId()).toBeNull();
        expect(jumpTo).not.toHaveBeenCalled();
        search.next();
        expect(search.highlightId()).toBe("z");
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("z", 0);
        dispose();
    });

    it("a refresh during the typing pause cannot cost the typed query its jump", async () => {
        const base = [md("a", "alpha")];
        const { search, setDoc, jumpTo, dispose } = open(base);
        search.performSearch("zeta");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        setDoc([...base, md("z", "zeta arrives")]);
        await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS - 1);
        search.performSearch("zeta a");
        await vi.advanceTimersByTimeAsync(1);
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.highlightId()).toBe("z");
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("z", 0);
        dispose();
    });

    it("refreshes a growing transcript at most every refresh interval, not once per change", async () => {
        const base = [md("a", "hit")];
        const { search, setDoc, dispose } = open(base);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        for (let i = 0; i < 20; i++) {
            setDoc([...base, md(`n${i}`, "hit")]);
            await vi.advanceTimersByTimeAsync(5);
        }
        // 100 ms of changes: no refresh has run yet.
        expect(search.matches()).toEqual(["a"]);
        await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
        expect(search.matches()).toEqual(["a", "n19"]);
        dispose();
    });

    it("an empty query clears the matches and says no match is current", async () => {
        const { search, onNoMatch, dispose } = open([md("a", "hit")]);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matchCount()).toBe(1);
        search.performSearch("   ");
        await vi.advanceTimersByTimeAsync(0);
        expect(search.matches()).toEqual([]);
        expect(search.currentIndex()).toBe(-1);
        expect(onNoMatch).toHaveBeenCalled();
        dispose();
    });

    it("a query with no match says so too", async () => {
        const { search, onNoMatch, dispose } = open([md("a", "hit")]);
        search.performSearch("zzz");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matchCount()).toBe(0);
        expect(onNoMatch).toHaveBeenCalledOnce();
        dispose();
    });

    it("Enter pressed before the pause is over runs the search now", async () => {
        const { search, jumpTo, dispose } = open([md("a", "hit")]);
        search.performSearch("hit");
        search.next();
        await vi.advanceTimersByTimeAsync(0);
        expect(search.matches()).toEqual(["a"]);
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("a", 0);
        dispose();
    });

    it("takes the word of the current row that its match is out of sight, and clears it when the search moves on", async () => {
        const { search, dispose } = open([md("a", "hit"), md("b", "hit")]);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.highlightId()).toBe("a");
        expect(search.unseen()).toBe(false);
        search.reportUnseen("b", true); // not the current row: ignored
        expect(search.unseen()).toBe(false);
        search.reportUnseen("a", true);
        expect(search.unseen()).toBe(true);
        search.next();
        await vi.advanceTimersByTimeAsync(0);
        expect(search.highlightId()).toBe("b");
        expect(search.unseen()).toBe(false);
        dispose();
    });

    it("steps forward and back around the matches", async () => {
        const { search, jumpTo, dispose } = open([md("a", "hit"), md("b", "hit"), md("c", "hit")]);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        search.prev();
        search.prev();
        search.next();
        search.next();
        search.next();
        expect(jumpTo.mock.calls.map((c) => c[0])).toEqual(["a", "c", "b", "c", "a", "b"]);
        dispose();
    });

    it("counts occurrences and steps through each one, even two in the same row", async () => {
        const { search, jumpTo, dispose } = open([md("a", "hit hit"), md("b", "hit")]);
        search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matches()).toEqual(["a", "b"]);
        expect(search.matchCount()).toBe(3);
        expect(search.currentIndex()).toBe(0);
        expect(search.currentOffset()).toBe(0);
        expect(search.highlightId()).toBe("a");
        search.next();
        expect(search.currentIndex()).toBe(1);
        expect(search.currentOffset()).toBe(1);
        expect(search.highlightId()).toBe("a");
        search.next();
        expect(search.currentIndex()).toBe(2);
        expect(search.currentOffset()).toBe(0);
        expect(search.highlightId()).toBe("b");
        search.next();
        expect(search.currentIndex()).toBe(0);
        expect(search.currentOffset()).toBe(0);
        expect(search.highlightId()).toBe("a");
        search.prev();
        expect(search.currentIndex()).toBe(2);
        expect(search.currentOffset()).toBe(0);
        expect(search.highlightId()).toBe("b");
        expect(jumpTo.mock.calls).toEqual([
            ["a", 0],
            ["a", 1],
            ["b", 0],
            ["a", 0],
            ["b", 0],
        ]);
        dispose();
    });

    it("keeps the current row and its occurrence when the query grows, clamping past the row's count", async () => {
        const { search, dispose } = open([md("a", "foo")]);
        search.performSearch("o");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matchCount()).toBe(2);
        search.next();
        expect(search.currentIndex()).toBe(1);
        search.performSearch("oo");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matchCount()).toBe(1);
        expect(search.currentIndex()).toBe(0);
        expect(search.highlightId()).toBe("a");
        dispose();
    });

    it("finds a word only a tool's output has, through the hook", async () => {
        const tool = {
            type: "tool",
            id: "t1",
            tool: "Bash",
            params: { command: "ls" },
            status: "success",
            result: { stdout: "the hidden word needle", stderr: "", exitCode: 0 },
        } as DocumentNode;
        const { search, jumpTo, dispose } = open([md("a", "nothing"), tool]);
        search.performSearch("needle");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.matches()).toEqual(["t1"]);
        expect(search.matchCount()).toBe(1);
        expect(search.highlightId()).toBe("t1");
        expect(jumpTo).toHaveBeenCalledExactlyOnceWith("t1", 0);
        dispose();
    });

    it("says Searching only when a pass takes longer than the slow limit, and drops a pass the bar outlived", async () => {
        let release: () => void = () => {};
        let t = 0;
        const clock = {
            now: () => (t += 100),
            yieldNow: () => new Promise<void>((resolve) => (release = resolve)),
        };
        const nodes = Array.from({ length: 5000 }, (_, i) => md(`n${i}`, "x"));
        const { search, jumpTo, dispose } = open(nodes, { clock });
        search.performSearch("x");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.searching()).toBe(false);
        await vi.advanceTimersByTimeAsync(SEARCH_SLOW_MS);
        expect(search.searching()).toBe(true);
        search.close();
        release();
        await vi.advanceTimersByTimeAsync(0);
        expect(search.searching()).toBe(false);
        expect(search.matches()).toEqual([]);
        expect(jumpTo).not.toHaveBeenCalled();
        dispose();
    });

    it("shows the query it searched, and the matches as a set, from the pass that found them", async () => {
        const { search, dispose } = open([md("a", "alpha"), md("b", "beta")]);
        expect(search.searched()).toBe("");
        search.performSearch("ALP");
        // Typed but not yet searched: the view keeps what it was showing.
        expect(search.searched()).toBe("");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.searched()).toBe("alp");
        expect([...search.matchSet()]).toEqual(["a"]);
        search.performSearch("zzz");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.searched()).toBe("zzz");
        expect(search.matchSet().size).toBe(0);
        dispose();
    });

    it("ends the shown query with an empty one and with the bar closing", async () => {
        const { search, dispose } = open([md("a", "alpha")]);
        search.performSearch("alp");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        search.performSearch("");
        await vi.advanceTimersByTimeAsync(0);
        expect(search.searched()).toBe("");
        search.performSearch("alp");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(search.searched()).toBe("alp");
        search.close();
        expect(search.searched()).toBe("");
        dispose();
    });

    it("dims by default, and the choice outlasts the bar closing", () => {
        const { search, dispose } = open([]);
        expect(search.dim()).toBe(true);
        search.setDim(false);
        search.close();
        expect(search.dim()).toBe(false);
        dispose();
    });
});

describe("useInSessionSearch: a bar brought back after a recycle", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        sessionStorage.clear();
    });
    afterEach(() => vi.useRealTimers());

    const doc = [md("a", "alpha hit"), md("b", "beta"), md("c", "gamma hit"), md("d", "delta hit")];

    function mount(blockId: string, extra: Partial<UseInSessionSearchOptions> = {}) {
        const jumpTo = vi.fn();
        const made = createRoot((dispose) => ({
            search: useInSessionSearch({ blockId, document: () => doc, jumpTo, clock: immediate, ...extra }),
            dispose,
        }));
        return { ...made, jumpTo };
    }

    it("comes back open with its text and its current match, without moving the view", async () => {
        const first = mount("b1");
        first.search.setVisible(true);
        first.search.performSearch("HIT");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        first.search.next();
        expect(first.search.highlightId()).toBe("c");
        await saveForReload();
        first.dispose();

        // The reloaded page: a fresh hook for the same pane.
        const again = mount("b1");
        expect(again.search.visible()).toBe(true);
        expect(again.search.text()).toBe("HIT");
        await vi.advanceTimersByTimeAsync(0);
        expect(again.search.matches()).toEqual(["a", "c", "d"]);
        expect(again.search.highlightId()).toBe("c");
        expect(again.jumpTo).not.toHaveBeenCalled();
        again.dispose();
    });

    it("a bar nobody has typed in or brought back has no text, so it takes the caret", () => {
        const fresh = mount("b0");
        fresh.search.setVisible(true);
        expect(fresh.search.text()).toBeUndefined();
        fresh.search.performSearch("x");
        expect(fresh.search.text()).toBe("x");
        fresh.search.close();
        expect(fresh.search.text()).toBeUndefined();
        fresh.dispose();
    });

    it("takes the stored bar once: a pane that loads again later starts closed", async () => {
        const first = mount("b2");
        first.search.setVisible(true);
        await saveForReload();
        first.dispose();
        const again = mount("b2");
        expect(again.search.visible()).toBe(true);
        again.dispose();
        const third = mount("b2");
        expect(third.search.visible()).toBe(false);
        third.dispose();
    });

    it("an open bar with nothing typed comes back open and empty, and keeps the dim choice", async () => {
        const first = mount("b3");
        first.search.setVisible(true);
        first.search.setDim(false);
        await saveForReload();
        first.dispose();
        const again = mount("b3");
        expect(again.search.visible()).toBe(true);
        // Empty text, not undefined: the bar is brought back, so it does not take the caret.
        expect(again.search.text()).toBe("");
        expect(again.search.dim()).toBe(false);
        again.dispose();
    });

    it("a current match that is no longer in the rows is not forced: the matches are counted and none is current", async () => {
        const first = mount("b4");
        first.search.setVisible(true);
        first.search.performSearch("hit");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        first.search.next();
        await saveForReload();
        first.dispose();
        sessionStorage.setItem("agentmux:find-in-pane:b4", JSON.stringify({ text: "hit", matchId: "gone", dim: true }));
        const again = mount("b4");
        await vi.advanceTimersByTimeAsync(0);
        expect(again.search.matches()).toEqual(["a", "c", "d"]);
        expect(again.search.currentIndex()).toBe(-1);
        again.dispose();
    });

    it("typing after the bar came back drops the remembered match", async () => {
        sessionStorage.setItem("agentmux:find-in-pane:b5", JSON.stringify({ text: "hit", matchId: "d", dim: true }));
        const again = mount("b5");
        again.search.performSearch("beta");
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
        expect(again.search.matches()).toEqual(["b"]);
        expect(again.search.highlightId()).toBe("b");
        again.dispose();
    });
    describe("while the pane is still bringing its history in", () => {
        const tail = [md("a", "alpha hit"), md("b", "beta"), md("c", "gamma hit")];
        const whole = [...tail, md("d", "delta hit")];
        function mountLoading(blockId: string) {
            const [document, setDocument] = createSignal<DocumentNode[]>(tail);
            const [restoring, setRestoring] = createSignal(true);
            sessionStorage.setItem(`agentmux:find-in-pane:${blockId}`, JSON.stringify({ text: "hit", matchId: "d", dim: true }));
            const made = createRoot((dispose) => ({
                search: useInSessionSearch({ blockId, document, restoring, clock: immediate }),
                dispose,
            }));
            return { ...made, setDocument, setRestoring };
        }

        it("keeps the saved match until the older rows that hold it have loaded", async () => {
            const m = mountLoading("b6");
            await vi.advanceTimersByTimeAsync(0);
            expect(m.search.matches()).toEqual(["a", "c"]);
            expect(m.search.currentIndex()).toBe(-1);
            m.setDocument(whole);
            await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
            expect(m.search.matches()).toEqual(["a", "c", "d"]);
            expect(m.search.highlightId()).toBe("d");
            m.dispose();
        });

        it("gives up on it when the history is in and the row is not there, and a later row does not pull it back", async () => {
            const m = mountLoading("b7");
            await vi.advanceTimersByTimeAsync(0);
            m.setRestoring(false);
            await vi.advanceTimersByTimeAsync(0);
            expect(m.search.currentIndex()).toBe(-1);
            m.setDocument(whole);
            await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
            expect(m.search.matches()).toEqual(["a", "c", "d"]);
            expect(m.search.currentIndex()).toBe(-1);
            m.dispose();
        });

        it("takes it from the last rows when they arrive together with the end of the load", async () => {
            const m = mountLoading("b8");
            await vi.advanceTimersByTimeAsync(0);
            m.setDocument(whole);
            m.setRestoring(false);
            await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
            expect(m.search.highlightId()).toBe("d");
            m.dispose();
        });

        it("stepping to another match drops it", async () => {
            const m = mountLoading("b9");
            await vi.advanceTimersByTimeAsync(0);
            m.search.next();
            expect(m.search.highlightId()).toBe("a");
            m.setDocument(whole);
            await vi.advanceTimersByTimeAsync(SEARCH_REFRESH_MS);
            expect(m.search.highlightId()).toBe("a");
            m.dispose();
        });
    });
});
