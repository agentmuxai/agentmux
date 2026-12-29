// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Up while earlier messages are still being read: the press waits for the read it met, shows that it does, and
 * lands by itself. The jump hook on the live pane's own source of earlier messages, with a page that ends when
 * the test says so.
 */

import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { usePersonMessageJump } from "./hooks/usePersonMessageJump";
import { liveEarlierMessages } from "./live-earlier";

const { open, archives } = vi.hoisted(() => ({
    open: vi.fn(async (_opts: unknown) => {}),
    archives: vi.fn(async (): Promise<{ archive_zoneid: string; archived_at_ms: number }[]> => []),
}));
vi.mock("./open-history-tab", () => ({ openOrFocusHistoryTab: (o: unknown) => open(o) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentSessionListArchivesCommand: () => archives() } }));

const msg = (line: number) => ({ id: `user_g_L${line}_0`, type: "user_message", message: `m${line}`, timestamp: 1 }) as any;
const id = (line: number) => msg(line).id as string;
const settle = async () => {
    for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

let dispose: (() => void) | undefined;
afterEach(() => {
    dispose?.();
    dispose = undefined;
    document.body.replaceChildren();
});
beforeEach(() => {
    open.mockClear();
    archives.mockReset();
    archives.mockResolvedValue([]);
});

/** A live pane whose older pages are read one at a time, as useHistoryPagination does: a second ask during a read returns at once. */
function pane(start: any[], startOffset: number, startOpening = false) {
    const [nodes, setNodes] = createSignal<any[]>(start);
    const [offset, setOffset] = createSignal(startOffset);
    const [loadingOlder, setLoadingOlder] = createSignal(false);
    const [opening, setOpening] = createSignal(startOpening);
    const [openFailed, setOpenFailed] = createSignal(false);
    const [following, setFollowing] = createSignal(true);
    let finish: ((page: any[] | null) => void) | undefined;
    const reads = { n: 0 };
    const loadOlder = async (): Promise<void> => {
        if (offset() === 0 || loadingOlder()) return;
        reads.n++;
        setLoadingOlder(true);
        const page = await new Promise<any[] | null>((r) => (finish = r));
        if (page) {
            setNodes((now) => [...page, ...now]);
            setOffset((o) => Math.max(0, o - 100));
        }
        setLoadingOlder(false);
    };
    const root = document.createElement("div");
    root.innerHTML = `<div class="agent-document"></div><textarea></textarea><button class="agent-jump-last-message"></button>`;
    document.body.append(root);
    const jumpToTop = vi.fn();
    const jumpToBottom = vi.fn();
    const controls = createRoot((d) => {
        dispose = d;
        const earlier = liveEarlierMessages({
            blockId: "b",
            agentId: "def-1",
            history: { historyOffset: offset, loadOlder, loadingOlder, opening, openFailed },
            rolledOff: () => false,
            canPageOlder: () => true,
            nodes,
        } as Parameters<typeof liveEarlierMessages>[0]);
        return usePersonMessageJump("b", nodes, following, (at) => jumpToTop(at), jumpToBottom, earlier, () => root);
    });
    return {
        controls,
        jumpToTop,
        jumpToBottom,
        reads,
        loadOlder,
        setNodes,
        setFollowing,
        root,
        /** End the read under way with these older messages, or with a failure. */
        finish: async (page: any[] | null) => {
            finish?.(page);
            await settle();
        },
        finishOpening: async (loaded: any[], from: number, failed = false) => {
            setNodes(loaded);
            setOffset(from);
            setOpenFailed(failed);
            setOpening(false);
            await settle();
        },
    };
}

describe("Up while an older page is already being read", () => {
    it("waits for the page a scroll started, shows it at once, and lands when it is there", async () => {
        const p = pane([msg(500)], 400);
        void p.loadOlder(); // the reader scrolled near the top
        p.controls.previous();
        // Not nothing: the same frame says that earlier messages are being read.
        expect(p.controls.phase()).toBe("looking");
        await settle();
        await p.finish([msg(300), msg(350)]);
        expect(p.jumpToTop).toHaveBeenLastCalledWith(id(350));
        expect(p.controls.markedId()).toBe(id(350));
        expect(p.controls.phase()).toBe("idle");
    });

    it("counts each press: two during one read go two messages back", async () => {
        const p = pane([msg(500)], 400);
        p.controls.previous();
        await settle();
        p.controls.previous();
        await p.finish([msg(300), msg(350)]);
        expect(p.controls.markedId()).toBe(id(300));
    });

    it("goes on to the next page when the first holds fewer messages than presses", async () => {
        const p = pane([msg(500)], 400);
        p.controls.previous();
        p.controls.previous();
        await settle();
        await p.finish([msg(350)]);
        expect(p.controls.markedId()).toBe(id(350));
        expect(p.controls.phase()).toBe("looking");
        await p.finish([msg(250)]);
        expect(p.controls.markedId()).toBe(id(250));
        expect(p.controls.phase()).toBe("idle");
    });

    it("says a read failed, and the next press tries again", async () => {
        const p = pane([msg(500)], 400);
        p.controls.previous();
        await settle();
        await p.finish(null);
        expect(p.controls.phase()).toBe("failed");
        expect(p.controls.atOldest()).toBe(false);
        expect(p.jumpToTop).not.toHaveBeenCalled();
        p.controls.previous();
        expect(p.controls.phase()).toBe("looking");
        await settle();
        await p.finish([msg(350)]);
        expect(p.controls.markedId()).toBe(id(350));
        expect(p.controls.phase()).toBe("idle");
    });

    it("when the scroll's own read fails, reads once itself before it says so", async () => {
        const p = pane([msg(500)], 400);
        void p.loadOlder();
        p.controls.previous();
        await settle();
        await p.finish(null);
        expect(p.reads.n).toBe(2);
        await p.finish([msg(350)]);
        expect(p.controls.markedId()).toBe(id(350));
    });
});

describe("a waiting Up is called off when the person moves on", () => {
    const waiting = async () => {
        const p = pane([msg(500), msg(600)], 400);
        p.controls.previous();
        p.setFollowing(false); // the jump left the bottom
        p.jumpToTop.mockClear();
        p.controls.previous();
        await settle();
        expect(p.controls.phase()).toBe("looking");
        return p;
    };
    const landsNowhere = async (p: Awaited<ReturnType<typeof waiting>>, marked = id(500)) => {
        expect(p.controls.phase()).toBe("idle");
        p.jumpToTop.mockClear();
        await p.finish([msg(350)]);
        expect(p.jumpToTop).not.toHaveBeenCalled();
        expect(p.controls.markedId()).toBe(marked);
    };

    it("by Down, which goes down as always", async () => {
        const p = await waiting();
        p.controls.next();
        expect(p.jumpToTop).toHaveBeenLastCalledWith(id(600));
        await landsNowhere(p, id(600));
    });

    it("by typing", async () => {
        const p = await waiting();
        p.root.querySelector("textarea")!.dispatchEvent(new InputEvent("input", { bubbles: true }));
        await landsNowhere(p);
    });

    it("by scrolling away", async () => {
        const p = await waiting();
        await new Promise((r) => setTimeout(r, 200));
        p.root.querySelector(".agent-document")!.dispatchEvent(new WheelEvent("wheel", { deltaY: 40, bubbles: true }));
        await landsNowhere(p);
    });

    it("by going back to the bottom", async () => {
        const p = await waiting();
        p.setFollowing(true);
        await landsNowhere(p, id(600));
    });

    it("by a newer message of theirs", async () => {
        const p = await waiting();
        p.setNodes((now) => [...now, msg(900)]);
        expect(p.controls.phase()).toBe("idle");
        p.jumpToTop.mockClear();
        await p.finish([msg(350)]);
        expect(p.jumpToTop).not.toHaveBeenCalled();
        expect(p.controls.markedId()).toBe(id(900));
    });

    it("but not by the end of the scroll that was running when they pressed", async () => {
        const p = pane([msg(500)], 400);
        void p.loadOlder();
        p.controls.previous();
        const doc = p.root.querySelector(".agent-document")!;
        for (let i = 0; i < 4; i++) {
            doc.dispatchEvent(new WheelEvent("wheel", { deltaY: -10, bubbles: true }));
            await new Promise((r) => setTimeout(r, 60));
        }
        expect(p.controls.phase()).toBe("looking");
        await p.finish([msg(350)]);
        expect(p.controls.markedId()).toBe(id(350));
    });

    it("and nothing opens in another tab afterwards", async () => {
        let answer: (rows: { archive_zoneid: string; archived_at_ms: number }[]) => void = () => {};
        archives.mockImplementation(() => new Promise((r) => (answer = r)));
        const p = pane([msg(500)], 0);
        p.controls.previous();
        await settle();
        p.controls.leave();
        answer([{ archive_zoneid: "old", archived_at_ms: 1 }]);
        await settle();
        expect(open).not.toHaveBeenCalled();
    });
});

describe("Up before the pane's first read has ended", () => {
    it("waits for it instead of opening the archived conversations", async () => {
        archives.mockResolvedValue([{ archive_zoneid: "old", archived_at_ms: 1 }]);
        const p = pane([], 0, true);
        expect(p.controls.canJump()).toBe(true);
        p.controls.previous();
        expect(p.controls.phase()).toBe("looking");
        await settle();
        expect(open).not.toHaveBeenCalled();
        await p.finishOpening([msg(500), msg(600)], 400);
        expect(open).not.toHaveBeenCalled();
        expect(p.jumpToTop).toHaveBeenLastCalledWith(id(600));
        expect(p.controls.phase()).toBe("idle");
    });

    it("opens History at the newest message when that read failed: nobody knows what is earlier", async () => {
        const p = pane([], 0, true);
        p.controls.previous();
        await p.finishOpening([], 0, true);
        expect(archives).not.toHaveBeenCalled();
        expect((open.mock.calls[0][0] as { at: object }).at).toMatchObject({ prompt: "before" });
    });
});

describe("at the real end", () => {
    it("says there is no earlier message, on the press that learns it and on each one after", async () => {
        const p = pane([msg(500)], 0);
        p.controls.previous();
        expect(p.controls.phase()).toBe("looking");
        await settle();
        expect(p.controls.phase()).toBe("end");
        expect(p.controls.atOldest()).toBe(true);
        p.controls.leave();
        expect(p.controls.phase()).toBe("idle");
        p.controls.previous();
        expect(p.controls.phase()).toBe("end");
        expect(archives).toHaveBeenCalledTimes(1);
    });
});

describe("reading ahead", () => {
    const later = () => new Promise((r) => setTimeout(r, 250));

    it("reads the next older page once Up is near the oldest loaded message, and only then", async () => {
        const p = pane([1, 2, 3, 4, 5, 6].map((n) => msg(500 + n)), 400);
        await later();
        expect(p.reads.n).toBe(0); // nobody is walking this pane
        p.controls.previous();
        await later();
        expect(p.reads.n).toBe(0);
        p.controls.previous();
        p.controls.previous();
        await later();
        expect(p.reads.n).toBe(1);
        // It is nobody's wait: nothing is shown, and a page that fails says nothing.
        expect(p.controls.phase()).toBe("idle");
        await p.finish(null);
        expect(p.controls.phase()).toBe("idle");
    });
});
