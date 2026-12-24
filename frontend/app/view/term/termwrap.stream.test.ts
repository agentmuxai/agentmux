// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a terminal does with its stored output after it is on screen: a chunk that starts past what it was given (the
// connection was down) fetches the gap first. Driven on a TermWrap without xterm: a stand-in records what is written.

import { beforeEach, describe, expect, it, vi } from "vitest";

const fetchMuxFile = vi.hoisted(() => vi.fn());
const save = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/app/store/services", () => ({ BlockService: { SaveTerminalState: save } }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ControllerResyncCommand: vi.fn(async () => {}) } }));
vi.mock("@/app/store/global", () => ({ fetchMuxFile, MOS: {}, atoms: { staticTabId: () => "t" }, getSettingsKeyAtom: () => () => null, openLink: () => {}, setTermRendererAtom: () => {} }));

import { TermWrap } from "./termwrap";
import * as wedge from "./parser-wedge";

const bytes = (s: string) => new TextEncoder().encode(s);
const b64 = (s: string) => btoa(s);
const settle = () => new Promise((r) => setTimeout(r, 0));

let screen = "";
function term(): any {
    screen = "";
    const t: any = Object.create(TermWrap.prototype);
    Object.assign(t, { blockId: "b", loaded: true, heldData: [], ptyOffset: 0, streamEnd: 0, dataBytesProcessed: 0, predict: null, wedge: wedge.newWedgeState(Date.now()) });
    t.terminal = {
        rows: 24,
        cols: 80,
        write: (d: Uint8Array | string, cb?: () => void) => {
            screen += typeof d === "string" ? d : new TextDecoder().decode(d);
            cb?.();
        },
        clear: () => (screen = ""),
        reset: () => (screen = ""),
        resize: () => {},
    };
    return t;
}
const append = (t: any, text: string, offset?: number) => t.handleNewFileSubjectData({ fileop: "append", data64: b64(text), offset });
const stored = (text: string, from: number) => ({ data: bytes(text.slice(from)), fileInfo: { size: text.length }, dataOffset: from });

beforeEach(() => {
    fetchMuxFile.mockReset();
});

describe("output pushed after a gap", () => {
    it("fetches the missing bytes and writes them first", async () => {
        const t = term();
        append(t, "one ", 0);
        fetchMuxFile.mockImplementation(async (_z, _n, from) => stored("one two three ", from));
        append(t, "three ", 8);
        await settle();
        expect(fetchMuxFile).toHaveBeenCalledTimes(1);
        expect(fetchMuxFile).toHaveBeenCalledWith("b", "term", 4);
        expect(screen).toBe("one two three ");
    });

    it("leaves out the part of a chunk that is already on screen", async () => {
        const t = term();
        append(t, "one two ", 0);
        append(t, "two three ", 4);
        append(t, "one ", 0);
        expect(screen).toBe("one two three ");
        expect(fetchMuxFile).not.toHaveBeenCalled();
    });

    it("holds what arrives while the gap is being fetched, in order", async () => {
        const t = term();
        let answer: (v: unknown) => void;
        fetchMuxFile.mockImplementation(() => new Promise((r) => (answer = r)));
        append(t, "a", 1);
        append(t, "b", 2);
        expect(screen).toBe("");
        answer(stored("xa", 0));
        await settle();
        expect(screen).toBe("xab");
    });

    it("catches a quiet terminal up after a reconnect", async () => {
        const t = term();
        append(t, "before ", 0);
        fetchMuxFile.mockImplementation(async (_z, _n, from) => stored("before after", from));
        await t.catchUp();
        expect(screen).toBe("before after");
    });

    it("fetches again when events are dropped while it is already fetching", async () => {
        const t = term();
        append(t, "a", 0);
        const answers: ((v: unknown) => void)[] = [];
        fetchMuxFile.mockImplementation(() => new Promise((r) => answers.push(r)));
        const first = t.catchUp();
        // "b" is dropped and "c" arrives, after the first fetch read the file; then the resync asks to catch up.
        append(t, "c", 2);
        await t.catchUp();
        answers[0](stored("a", 1));
        await settle();
        expect(answers).toHaveLength(2);
        answers[1](stored("abc", 1));
        await first;
        expect(screen).toBe("abc");
    });

    it("shows a chunk that was not stored, and cuts nothing after it", () => {
        const t = term();
        append(t, "one ", 0);
        append(t, "lost ");
        append(t, "lost too ");
        append(t, "two", 4);
        expect(screen).toBe("one lost lost too two");
        expect(t.streamEnd).toBe(7);
        expect(t.ptyOffset).toBe(7);
    });

    it("fetches a gap found while a fetch was under way, with no word of dropped events", async () => {
        const t = term();
        append(t, "a", 0);
        const answers: ((v: unknown) => void)[] = [];
        fetchMuxFile.mockImplementation(() => new Promise((r) => answers.push(r)));
        const first = t.catchUp();
        // "b" is dropped, and "c" arrives after the fetch read the file.
        append(t, "c", 2);
        answers[0](stored("a", 1));
        await first;
        expect(answers).toHaveLength(2);
        answers[1](stored("abc", 1));
        await settle();
        expect(screen).toBe("abc");
    });

    it("writes a chunk past a gap the stored output does not have", async () => {
        const t = term();
        fetchMuxFile.mockImplementation(async () => stored("", 0));
        append(t, "later", 10);
        await settle();
        await settle();
        expect(screen).toBe("later");
        expect(fetchMuxFile).toHaveBeenCalledTimes(2);
    });

    it("writes the chunk anyway when the gap can't be fetched", async () => {
        const t = term();
        fetchMuxFile.mockRejectedValue(new Error("offline"));
        append(t, "later", 10);
        await settle();
        expect(screen).toBe("later");
        expect(fetchMuxFile).toHaveBeenCalledTimes(1);
    });
});

describe("a terminal whose parser got stuck", () => {
    const output = "kept scrollback ";
    const stuck = (t: any) => (t.wedge = { pending: 1, lastSettleTs: 0, lastRecoveryTs: 0 });
    const readsBack = () => fetchMuxFile.mockImplementation(async (_z, name, from) => (name === "term" ? stored(output, from ?? 0) : { data: null, fileInfo: null }));
    const saveNow = (t: any) => {
        t.dataBytesProcessed = 1e9;
        t.serializeAddon = { serialize: () => screen };
        t.processAndCacheData();
    };

    beforeEach(() => save.mockClear());

    it("reads the stored output back into the reset screen", async () => {
        const t = term();
        append(t, output, 0);
        readsBack();
        stuck(t);
        t.checkParserWedge();
        await settle();
        expect(screen).toBe(output);
        expect(t.loaded).toBe(true);
        saveNow(t);
        await settle();
        expect(save).toHaveBeenCalledTimes(1);
    });

    it("sends keys again when the reload sticks, without waiting for a second recovery", async () => {
        vi.useFakeTimers();
        try {
            const t = term();
            const sent: string[] = [];
            t.sendDataHandler = (d: string) => sent.push(d);
            append(t, output, 0);
            readsBack();
            t.terminal.write = () => {};
            stuck(t);
            t.checkParserWedge();
            await vi.advanceTimersByTimeAsync(wedge.WEDGE_TIMEOUT_MS - 1);
            t.handleTermData("early");
            expect(sent).toEqual([]);
            await vi.advanceTimersByTimeAsync(1);
            t.handleTermData("\x03");
            expect(sent).toEqual(["\x03"]);
            expect(t.cacheStale).toBe(true);
        } finally {
            vi.useRealTimers();
        }
    });

    it("keeps the reset screen and the saved cache when the reload sticks too", async () => {
        const t = term();
        append(t, output, 0);
        readsBack();
        t.terminal.write = () => {};
        stuck(t);
        t.checkParserWedge();
        await settle();
        saveNow(t);
        t.wedge = { pending: 1, lastSettleTs: 0, lastRecoveryTs: 0 };
        t.checkParserWedge();
        await settle();
        expect(t.loaded).toBe(true);
        expect(fetchMuxFile.mock.calls.filter((c) => c[1] === "term")).toHaveLength(1);
        saveNow(t);
        await settle();
        expect(save).not.toHaveBeenCalled();
    });
});
