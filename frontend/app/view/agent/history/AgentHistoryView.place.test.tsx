// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A History tab that is built anew, as a move to another pane of the window does, comes back where it stood
 * (history-place.ts). The row it stood on is the list's part: virtualization/scroll-memo.ts.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { Emitter } from "@/util/emitter";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode } from "../../../agent-model/types";
import { messageJumpControlsFor, registerMessageJumpControls, type MessageJumpControls } from "../message-jump-bridge";
import { AgentHistoryView } from "./AgentHistoryView";
import { resetHistoryPlacesForTests } from "./history-place";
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
const file = vi.hoisted(() => ({ subject: null as null | { next: (ev: unknown) => void } }));
vi.mock("@/app/store/mps", () => ({ getFileSubject: () => (file.subject = Object.assign(new Emitter<unknown>(), { release: () => {} })) }));
/** Whether the list follows the end, as it would say itself. */
const [following, setFollowing] = createSignal(false);
const [hiddenTab, setHiddenTab] = createSignal(false);
vi.mock("@/app/store/block-component-registry", () => ({ isBlockDormant: () => () => hiddenTab() }));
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
let shownList: { onLoadOlder?: () => Promise<void>; placeReady?: () => boolean; hasOlderHistory?: () => boolean } = {};
vi.mock("../components/AgentDocumentView", () => ({
    AgentDocumentView: (p: {
        documentNodes: () => DocumentNode[];
        onLoadOlder?: () => Promise<void>;
        scrollToBottomRef?: (fn: () => void) => void;
        followingRef?: (f: () => boolean) => void;
    }) => (
        <div class="agent-document" ref={() => (p.followingRef?.(following), p.scrollToBottomRef?.(() => setFollowing(true)))}>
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
const nextButton = () => document.querySelector(".agent-history-strip .agent-jump-next-message");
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
    setHiddenTab(false);
    setFollowing(false);
    resetHistoryPlacesForTests();
    sessionStorage.clear();
    vi.useRealTimers();
});

/** The tab, built anew each time as a move to another pane does. `at`: what it is asked to open at. */
const build = (opts: { at?: unknown; back?: () => void; beside?: () => boolean } = {}) => {
    const [startAt, setStartAt] = createSignal<unknown>(opts.at ?? null);
    return render(() => (
        <AgentHistoryView
            blockId="hist"
            sourceBlockId="live"
            agentId="a1"
            outputFormat={() => "claude-stream-json"}
            startAt={startAt}
            onStartAtApplied={() => setStartAt(null)}
            onBackToConversation={opts.back}
            conversationBeside={opts.beside}
        />
    ));
};
const fromUp = () => makeHistoryAt({ prompt: "before", at_line: 2 });

describe("a History tab moved to another pane", () => {
    it("shows the archived conversation it stood in, on the same message, and Next goes on from there", async () => {
        const first = build({ at: fromUp(), back: () => {}, beside: () => false });
        await settle();
        controls().previous();
        controls().previous();
        await settle();
        expect([words(), marked()]).toEqual([["long ago"], "long ago"]);
        first.unmount();

        build({ back: () => {}, beside: () => false });
        await settle();
        expect([words(), marked()]).toEqual([["long ago"], "long ago"]);
        expect(nextButton()).not.toBeNull();
        controls().next();
        await settle();
        expect(marked()).toBe("one");
    });

    it("goes over to the conversation with Next again once it is back beside it", async () => {
        const taken: string[] = [];
        const forget = registerMessageJumpControls("live", {
            takeOver: (m: DocumentNode) => (m as { message?: string }).message === "three" && taken.push("three") > 0,
            takeOverStart: () => false,
        } as unknown as MessageJumpControls);
        const back = vi.fn();
        build({ at: fromUp(), back, beside: () => true });
        await settle();
        cleanup(); // away
        build({ back, beside: () => false });
        await settle();
        cleanup(); // and back
        build({ back, beside: () => true });
        await settle();
        expect(marked()).toBe("two");
        controls().next();
        await settle();
        expect([taken, back.mock.calls.length]).toEqual([["three"], 1]);
        forget();
    });

    it("shows the same lines of the current conversation when it stood on an earlier place in it", async () => {
        const first = build();
        await settle();
        header.onJump(2);
        await settle();
        expect(words()).toEqual(["one", "two"]);
        first.unmount();

        build();
        await settle();
        expect(words()).toEqual(["one", "two"]);
    });

    it("keeps the older pages it had read of the conversation it follows", async () => {
        disk.lines = Array.from({ length: HISTORY_PAGE + 40 }, (_, i) => user(`m${i}`));
        const first = build();
        await settle();
        expect(words()[0]).toBe("m40");
        void shownList.onLoadOlder?.();
        await settle();
        expect(words()[0]).toBe("m0");
        first.unmount();

        disk.lines = [...disk.lines, user("written meanwhile")];
        build();
        await settle();
        expect([words()[0], words().at(-1)]).toEqual(["m0", "written meanwhile"]);
    });

    it("tells the list when the row it stood on can be put back: not before it is loaded", async () => {
        const first = build();
        await settle();
        header.onJump(2);
        await settle();
        first.unmount();

        disk.hold = true;
        build();
        await settle();
        expect(shownList.placeReady?.()).toBe(false);
        await release();
        expect(shownList.placeReady?.()).toBe(true);
    });

    // The list measures itself when older pages become available. Before it is on its row it still has the size of the
    // empty view, took that for a page too short to fill the pane, and loaded one page more with every move.
    it("offers the list older pages only once it is back on its row", async () => {
        disk.lines = Array.from({ length: HISTORY_PAGE + 5 }, (_, i) => user(`m${i}`));
        const first = build();
        await settle();
        expect(shownList.hasOlderHistory?.()).toBe(true);
        first.unmount();

        build();
        while (!shownList.placeReady?.()) await vi.advanceTimersByTimeAsync(1);
        expect(shownList.hasOlderHistory?.()).toBe(false);
        await settle();
        expect(shownList.hasOlderHistory?.()).toBe(true);
    });

    it("keeps its place through a second move that comes before the first one has loaded", async () => {
        const first = build();
        await settle();
        header.onJump(2);
        await settle();
        first.unmount();
        disk.hold = true;
        const second = build();
        await settle();
        second.unmount();
        await release();

        build();
        await settle();
        expect(words()).toEqual(["one", "two"]);
    });

    // A reader that could not load has no lines: kept as its place, that asked for none, and the next one stood empty.
    it("keeps the place it was going back to when that could not be loaded, and the next move finds it", async () => {
        for (const go of [() => header.onJump(2), () => header.onOpenArchive(ARCHIVE)]) {
            const first = build();
            await settle();
            go();
            await settle();
            const there = words();
            expect(there.length).toBeGreaterThan(0);
            first.unmount();

            disk.fail = true;
            const second = build();
            await settle();
            expect([words(), shownList.placeReady?.()]).toEqual([[], false]); // its row is not used up on an empty list
            second.unmount();
            disk.fail = false;
            const third = build();
            await settle();
            expect(words()).toEqual(there);
            third.unmount();
            resetHistoryPlacesForTests();
            sessionStorage.clear();
        }
    });

    it("keeps no place when what was chosen could not be loaded: the next one opens at the newest page", async () => {
        const first = build();
        await settle();
        disk.fail = true;
        header.onJump(2);
        await settle();
        first.unmount();
        disk.fail = false;
        build();
        await settle();
        expect(words()).toEqual(["one", "two", "three"]);
    });

    it("goes where it is asked to when it is opened at a position, and forgets the old place", async () => {
        const first = build();
        await settle();
        header.onJump(1);
        await settle();
        first.unmount();

        const second = build({ at: fromUp(), back: () => {} });
        await settle();
        expect(marked()).toBe("two");
        header.onLatest();
        await settle();
        second.unmount();
        build();
        await settle();
        expect(words()).toEqual(["one", "two", "three"]);
    });

    it("comes back in its place after a reload of the window", async () => {
        build();
        await settle();
        header.onJump(2);
        await settle();
        window.dispatchEvent(new Event("pagehide"));
        cleanup();
        resetHistoryPlacesForTests(); // what only lives in the page is gone
        build();
        await settle();
        expect(words()).toEqual(["one", "two"]);
    });

    // Behind another tab nothing is drawn: the row and the message were looked for among no rows, and used up.
    it("comes back in its place after reloads behind another tab of its pane, once it is shown", async () => {
        build({ at: fromUp(), back: () => {}, beside: () => false });
        await settle();
        expect([words(), marked()]).toEqual([["one", "two", "three"], "two"]);
        for (let i = 0; i < 2; i++) {
            window.dispatchEvent(new Event("pagehide"));
            cleanup();
            resetHistoryPlacesForTests();
            setHiddenTab(true);
            build({ back: () => {}, beside: () => false });
            await settle();
            expect([shownList.placeReady?.(), shown.length]).toEqual([false, 0]);
        }
        setHiddenTab(false);
        await settle();
        expect([shownList.placeReady?.(), words(), marked()]).toEqual([true, ["one", "two", "three"], "two"]);
        expect(nextButton()).not.toBeNull();
    });
});

describe("a message written in the conversation while History stands in a pane of its own", () => {
    const write = async (message: string) => {
        disk.lines = [...disk.lines, user(message)];
        file.subject!.next({ fileop: "append", data64: btoa(user(message) + "\n") });
        await settle();
        await vi.advanceTimersByTimeAsync(1_500);
        await settle();
    };

    it("is where Next goes from the message that was the latest", async () => {
        build({ at: fromUp(), back: () => {}, beside: () => false });
        await settle();
        controls().next();
        await settle();
        expect([marked(), nextButton()?.getAttribute("aria-label")]).toEqual(["three", "To the end"]);

        await write("four");
        expect(nextButton()?.getAttribute("aria-label")).not.toBe("To the end");
        controls().next();
        await settle();
        expect(marked()).toBe("four");
    });

    it("is reached also when nothing told the reader about it", async () => {
        build({ at: fromUp(), back: () => {}, beside: () => false });
        await settle();
        controls().next();
        await settle();
        disk.lines = [...disk.lines, user("four")];
        controls().next();
        await settle();
        expect(marked()).toBe("four");
    });

    it("Next goes over to the conversation also when only the agent has written since History follows again", async () => {
        const conversation = { takeOver: () => false, takeOverStart: () => false, rest: vi.fn(), next: vi.fn() };
        const forget = registerMessageJumpControls("live", conversation as unknown as MessageJumpControls);
        const back = vi.fn();
        setFollowing(true); // as every list starts
        build({ at: fromUp(), back, beside: () => true });
        setFollowing(false); // on the message Up asked for
        await settle();
        header.onShowNewer();
        await settle();
        setFollowing(true); // at the end, with all of it loaded: followed again
        await settle();
        expect(marked()).toBe("three");
        const record = JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "more" }] } });
        disk.lines = [...disk.lines, record];
        file.subject!.next({ fileop: "append", data64: btoa(record + "\n") });
        await settle();
        expect(words()).toEqual(["one", "two", "three"]);
        controls().next();
        await settle();
        expect([conversation.next.mock.calls.length, back.mock.calls.length]).toEqual([1, 1]);
        forget();
    });

    it("shows by itself once the person is at the end, and what was loaded above stays", async () => {
        disk.lines = Array.from({ length: HISTORY_PAGE + 5 }, (_, i) => user(`m${i}`));
        build({ at: makeHistoryAt({ prompt: "before", at_line: 3 }), back: () => {}, beside: () => false });
        await settle();
        expect(words()[0]).toBe("m0");
        while (words().at(-1) !== `m${HISTORY_PAGE + 4}`) {
            const had = words().length;
            header.onShowNewer();
            await settle();
            expect(words().length).toBeGreaterThan(had);
        }
        setFollowing(true);
        await settle();
        await write("four");
        expect([words()[0], words().at(-1)]).toEqual(["m0", "four"]);
    });
});
