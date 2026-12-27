// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The History reader reached by Up from the conversation: it lands on the person's message before the
 * line asked for, goes on into the archived conversation, and Down leads back.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { Emitter } from "@/util/emitter";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode } from "../../../agent-model/types";
import { messageJumpControlsFor } from "../message-jump-bridge";
import { AgentHistoryView } from "./AgentHistoryView";
import { HISTORY_PAGE } from "./history-reader-state";
import { makeHistoryAt } from "./history-start-at";
import type { HistoryNavigatorProps } from "./HistoryNavigator";
import { RpcApi } from "@/app/store/rpc-api";

const ARCHIVE = "agent:a1:archive:1000";
const user = (message: string) => JSON.stringify({ type: "user", message: { role: "user", content: message }, amx: { v: 1, verified: true, origin: { kind: "user" } } });

const { disk, archiveRows } = vi.hoisted(() => ({
    // `hold`: a read waits for `release`; `fail`: it is refused.
    disk: { lines: [] as string[], archived: [] as string[], hold: false, fail: false, waiting: [] as (() => void)[] },
    archiveRows: { rows: [] as { archive_zoneid: string; archived_at_ms: number }[] },
}));

vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentSessionListArchivesCommand: vi.fn(async () => archiveRows.rows),
        HistoryLocateCommand: vi.fn(async () => ({ line: 2 })),
        BlockfileLineCountCommand: vi.fn(async (_c: unknown, req: { archive_zone?: string }) => ({
            count: (req.archive_zone ? disk.archived : disk.lines).length,
            stream: "g:agent:a1:current",
            gen: "g1",
        })),
        BlockfileReadRangeCommand: vi.fn(async (_c: unknown, req: { offset: number; limit: number; archive_zone?: string }) => {
            if (disk.hold) await new Promise<void>((r) => disk.waiting.push(r));
            if (disk.fail) throw new Error("srv is busy");
            const lines = req.archive_zone ? disk.archived : disk.lines;
            return { lines: lines.slice(req.offset, req.offset + req.limit), total: lines.length, stream: "g:agent:a1:current", gen: "g1" };
        }),
    },
}));
vi.mock("@/app/store/mps", () => ({ getFileSubject: () => Object.assign(new Emitter<unknown>(), { release: () => {} }) }));
vi.mock("@/app/store/block-component-registry", () => ({ isBlockDormant: () => () => false }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabDisplayed: () => () => true }));
vi.mock("@/app/store/agent-pane-layout-store", () => ({ registerPane: () => {}, unregisterPane: () => {} }));
vi.mock("./HistoryNavigator", async (importOriginal) => {
    const real = await importOriginal<typeof import("./HistoryNavigator")>();
    return {
        ...real,
        HistoryNavigator: (p: HistoryNavigatorProps) => {
            header = p;
            return drawHeader ? real.HistoryNavigator(p) : null;
        },
    };
});

let header: HistoryNavigatorProps;
let drawHeader = false;
let shown: DocumentNode[] = [];
let shownList: { onLoadOlder?: () => Promise<void> } = {};
vi.mock("../components/AgentDocumentView", () => ({
    AgentDocumentView: (p: { documentNodes: () => DocumentNode[]; onLoadOlder?: () => Promise<void> }) => (
        <div class="agent-document">
            {(() => {
                shownList = p;
                shown = p.documentNodes().filter((n) => n.type !== "day_divider");
                return shown.length;
            })()}
        </div>
    ),
}));

const words = () => shown.filter((n) => n.type === "user_message").map((n) => (n as { message: string }).message);
const controls = () => messageJumpControlsFor("hist")!;
const marked = () => (shown.find((n) => n.id === controls().markedId()) as { message?: string } | undefined)?.message;
const settle = async () => {
    for (let i = 0; i < 20; i++) await vi.advanceTimersByTimeAsync(20);
};

const release = async () => {
    disk.hold = false;
    disk.waiting.splice(0).forEach((go) => go());
    await settle();
};

beforeEach(() => {
    Object.assign(disk, { hold: false, fail: false, waiting: [] });
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval", "clearTimeout", "clearInterval", "requestAnimationFrame", "cancelAnimationFrame", "Date"] });
    disk.lines = [user("one"), user("two"), user("three")];
    disk.archived = [user("long ago")];
    archiveRows.rows = [{ archive_zoneid: ARCHIVE, archived_at_ms: 1000 }];
});
afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

describe("opened by Up from the conversation", () => {
    const open = (back: () => void) => {
        const [startAt, setStartAt] = createSignal<unknown>(makeHistoryAt({ prompt: "before", at_line: 2 }));
        return render(() => (
            <AgentHistoryView
                blockId="hist"
                agentId="a1"
                outputFormat={() => "claude-stream-json"}
                startAt={startAt}
                onStartAtApplied={() => setStartAt(null)}
                onBackToConversation={back}
            />
        ));
    };

    it("lands on the message before the line, goes on into the archive, and Down leads back", async () => {
        const back = vi.fn();
        open(back);
        await settle();
        // What follows the point is loaded too, so the landing can be at the top of the view.
        expect(words()).toEqual(["one", "two", "three"]);
        expect(marked()).toBe("two");

        controls().previous();
        expect(marked()).toBe("one");
        // The current conversation starts here: the archived one is next.
        expect(controls().atOldest()).toBe(false);
        controls().previous();
        await settle();
        expect(words()).toEqual(["long ago"]);
        expect(marked()).toBe("long ago");
        expect(controls().atOldest()).toBe(true);

        controls().next();
        expect(back).toHaveBeenCalledTimes(1);
    });

    it("no longer leads back once the tab is reopened at a position from somewhere else", async () => {
        const back = vi.fn();
        const [startAt, setStartAt] = createSignal<unknown>(makeHistoryAt({ prompt: "before", at_line: 2 }));
        render(() => (
            <AgentHistoryView
                blockId="hist"
                agentId="a1"
                outputFormat={() => "claude-stream-json"}
                startAt={startAt}
                onStartAtApplied={() => setStartAt(null)}
                onBackToConversation={back}
            />
        ));
        await settle();
        // The Audit's "In history", on the tab Up opened.
        setStartAt(makeHistoryAt({ at_ms: 1 }));
        await settle();
        expect(words().length).toBeGreaterThan(0);
        for (let i = 0; i < 6; i++) {
            controls().next();
            await settle();
        }
        expect(back).not.toHaveBeenCalled();
    });

    it("stays at the latest when that is chosen before the landing is drawn", async () => {
        open(vi.fn());
        // Up's page is in, and its landing waits for the rows to be drawn.
        await vi.advanceTimersByTimeAsync(0);
        expect(words()).toEqual(["one", "two", "three"]);
        expect(marked()).toBe("three");
        header.onLatest();
        await settle();
        expect(words()).toEqual(["one", "two", "three"]);
        expect(marked()).toBe("three");
    });

    it("has a button back to the conversation", async () => {
        const back = vi.fn();
        const view = open(back);
        await settle();
        view.getByText("Back to conversation").click();
        expect(back).toHaveBeenCalledTimes(1);
    });
});

describe("a date picked in the header while its line is being found", () => {
    /** Lookups answered by hand, in the order they were asked. */
    let lookups: { answer: (line: number) => void; fail: () => void }[] = [];
    beforeEach(() => {
        lookups = [];
        drawHeader = true;
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockClear();
        vi.mocked(RpcApi.HistoryLocateCommand).mockImplementation(
            () => new Promise((resolve, reject) => lookups.push({ answer: (line) => resolve({ line } as never), fail: () => reject(new Error("no such day")) }))
        );
    });
    afterEach(() => {
        drawHeader = false;
        vi.mocked(RpcApi.HistoryLocateCommand).mockImplementation(async () => ({ line: 2 }) as never);
    });
    const pickDateThenInHistory = async () => {
        const [startAt, setStartAt] = createSignal<unknown>(null);
        const view = render(() => <AgentHistoryView blockId="hist" agentId="a1" outputFormat={() => "claude-stream-json"} startAt={startAt} />);
        await settle();
        fireEvent.change(view.getByLabelText("Jump to a date"), { target: { value: "2026-10-17" } });
        setStartAt(makeHistoryAt({ at_byte: 5 }));
        await settle();
        expect(lookups.length).toBe(2);
        return view;
    };

    it("gives way to an In history asked for after it, when the date is found first", async () => {
        await pickDateThenInHistory();
        lookups[0].answer(1);
        await settle();
        lookups[1].answer(2);
        await settle();
        expect(words()).toEqual(["one", "two"]);
    });

    it("gives way to an In history asked for after it, when the date is found last", async () => {
        await pickDateThenInHistory();
        lookups[1].answer(2);
        await settle();
        lookups[0].answer(1);
        await settle();
        expect(words()).toEqual(["one", "two"]);
    });

    it("says nothing about a date that was not found once something newer was asked for", async () => {
        const view = await pickDateThenInHistory();
        lookups[1].answer(2);
        await settle();
        lookups[0].fail();
        await settle();
        expect(view.container.textContent).not.toContain("no such day");
    });

    it("is not overridden by a position asked for before it", async () => {
        const [startAt] = createSignal<unknown>(makeHistoryAt({ at_byte: 5 }));
        const view = render(() => <AgentHistoryView blockId="hist" agentId="a1" outputFormat={() => "claude-stream-json"} startAt={startAt} />);
        await settle();
        fireEvent.change(view.getByLabelText("Jump to a date"), { target: { value: "2026-10-17" } });
        await settle();
        lookups[0].answer(2);
        await settle();
        lookups[1].answer(1);
        await settle();
        expect(words()).toEqual(["one"]);
        expect(RpcApi.BlockfileReadRangeCommand).not.toHaveBeenCalledWith(expect.anything(), expect.objectContaining({ limit: 2 }), expect.anything());
    });
});

describe("Up in History while a page is being read", () => {
    const status = () => document.querySelector(".agent-history-body > .agent-transcript-actions > .agent-earlier-status")?.textContent ?? "";
    const filler = (n: number) => Array.from({ length: n }, (_, i) => JSON.stringify({ type: "text", content: `t${i}` }));
    const mount = (startAt?: () => unknown) =>
        render(() => <AgentHistoryView blockId="hist" agentId="a1" outputFormat={() => "claude-stream-json"} startAt={startAt} />);
    beforeEach(() => {
        archiveRows.rows = [];
        disk.lines = [user("one"), user("two"), ...filler(HISTORY_PAGE - 1), user("three")];
    });

    it("waits for the page a scroll started, says so, and lands on the message before", async () => {
        mount();
        await settle();
        expect(marked()).toBe("three");
        disk.hold = true;
        void shownList.onLoadOlder!(); // the reader scrolled near the top
        controls().previous();
        expect(status()).toBe("Loading earlier messages…");
        controls().previous();
        await settle();
        await release();
        expect(marked()).toBe("one");
        expect(status()).toBe("");
    });

    it("stays where it landed when the page came from a wheel turned up at the very top", async () => {
        mount();
        await settle();
        const list = document.querySelector<HTMLElement>(".agent-document")!;
        const moved: number[] = [];
        Object.defineProperty(list, "scrollTop", { configurable: true, get: () => 0, set: (top: number) => moved.push(top) });
        disk.hold = true;
        list.dispatchEvent(new WheelEvent("wheel", { deltaY: -100, bubbles: true }));
        await settle();
        expect(disk.waiting).toHaveLength(1);
        controls().previous();
        await release();
        expect(marked()).toBe("two");
        // Only the list moves the view: a place worked out before the read would undo the landing.
        expect(moved).toEqual([]);
    });

    it("says that a read failed, and the next press tries again", async () => {
        mount();
        await settle();
        disk.fail = true;
        controls().previous();
        await settle();
        expect(status()).toBe("Couldn't load earlier messages. Press again to retry.");
        expect(marked()).toBe("three");
        disk.fail = false;
        controls().previous();
        await settle();
        expect(marked()).toBe("two");
        expect(status()).toBe("");
    });

    it("opened by Up: a press before the first message is reached goes one further back", async () => {
        disk.lines = [user("one"), user("two"), user("three")];
        disk.hold = true;
        const [startAt] = createSignal<unknown>(makeHistoryAt({ prompt: "before", at_line: 2 }));
        mount(startAt);
        await settle();
        controls().previous();
        expect(status()).toBe("Loading earlier messages…");
        await release();
        expect(marked()).toBe("one");
    });

    it("opened by Up on a page that could not be read: the next press lands where it was asked to", async () => {
        disk.lines = [user("one"), user("two"), user("three")];
        disk.fail = true;
        const [startAt] = createSignal<unknown>(makeHistoryAt({ prompt: "before", at_line: 2 }));
        mount(startAt);
        await settle();
        controls().previous();
        await settle();
        expect(status()).toBe("Couldn't load earlier messages. Press again to retry.");
        disk.fail = false;
        controls().previous();
        await settle();
        expect(marked()).toBe("two");
    });

    describe("opened by Up on a page that could not be read, and moved away from while the next press reads it", () => {
        const retryThen = async (move: () => void) => {
            disk.lines = [user("one"), user("two"), user("three")];
            disk.fail = true;
            const [startAt] = createSignal<unknown>(makeHistoryAt({ prompt: "before", at_line: 2 }));
            mount(startAt);
            await settle();
            disk.fail = false;
            disk.hold = true;
            controls().previous();
            await settle();
            expect(status()).toBe("Loading earlier messages…");
            move();
        };
        const pageUp = () => fireEvent.keyDown(document.querySelector(".agent-history-body")!, { key: "PageUp" });

        it.each([
            ["Down", () => controls().next()],
            ["a scroll", pageUp],
        ])("stays where %s left it", async (_what, move) => {
            await retryThen(move);
            await release();
            expect(words()).toEqual(["one", "two", "three"]);
            expect(marked()).toBe("three");
            // Nothing is left waiting: the next press goes one message back.
            expect(status()).toBe("");
            controls().previous();
            expect(marked()).toBe("two");
        });

        it("stays there when the move comes after the read, before the landing is drawn", async () => {
            await retryThen(() => {});
            disk.hold = false;
            disk.waiting.splice(0).forEach((go) => go());
            await vi.advanceTimersByTimeAsync(0);
            expect(words()).toEqual(["one", "two", "three"]);
            pageUp();
            await settle();
            expect(marked()).toBe("three");
        });
    });

    it("says there is no earlier message on a press at the start", async () => {
        disk.lines = [user("one")];
        mount();
        await settle();
        controls().previous();
        await settle();
        expect(status()).toBe("No earlier message");
        await vi.advanceTimersByTimeAsync(5_000);
        expect(status()).toBe("");
    });
});
