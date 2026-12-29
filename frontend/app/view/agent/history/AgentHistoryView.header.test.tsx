// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the History reader's header says in each state, and the poll that catches lines no event
 * brings (another writer to the agent's shared zone). The follow and modes tests cover the reader's
 * behaviour; this pins its words and its poll, so splitting the view can't change either.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { Emitter } from "@/util/emitter";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode } from "../../../agent-model/types";
import type { HistoryNavigatorProps } from "./HistoryNavigator";

const STREAM = "g:agent:a1:current";
const ARCHIVE = "agent:a1:archive:1000";
const ev = (event: object): string => JSON.stringify(event);
const text = (content: string) => ev({ type: "text", content });
const user = (message: string) => ev({ type: "user", message: { role: "user", content: message }, amx: { v: 1, verified: true, origin: { kind: "user" } } });

const disk = { lines: [] as string[], archived: [] as string[], gen: "g1", stream: STREAM, failCount: false };
const counts = { n: 0 };

vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentSessionListArchivesCommand: vi.fn(async () => []),
        BlockfileLineCountCommand: vi.fn(async (_c: unknown, req: { archive_zone?: string }) => {
            counts.n++;
            if (disk.failCount) throw new Error("srv is down");
            return { count: (req.archive_zone ? disk.archived : disk.lines).length, stream: disk.stream, gen: disk.gen };
        }),
        BlockfileReadRangeCommand: vi.fn(async (_c: unknown, req: { offset: number; limit: number; archive_zone?: string }) => {
            const lines = req.archive_zone ? disk.archived : disk.lines;
            return { lines: lines.slice(req.offset, req.offset + req.limit), total: lines.length, stream: disk.stream, gen: disk.gen };
        }),
    },
}));

let subject = new Emitter<unknown>();
vi.mock("@/app/store/mps", () => ({ getFileSubject: () => Object.assign(subject, { release: () => {} }) }));
const [dormant, setDormant] = createSignal(false);
vi.mock("@/app/store/block-component-registry", () => ({ isBlockDormant: () => dormant }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabDisplayed: () => () => true }));
vi.mock("@/app/store/agent-pane-layout-store", () => ({ registerPane: () => {}, unregisterPane: () => {} }));

let shown: DocumentNode[] = [];
type HistoryDoc = {
    documentNodes: () => DocumentNode[];
    jumpTargetId?: () => string | null;
    scrollCommand?: () => { nodeId: string; align?: string } | null;
};
let docView: HistoryDoc | null = null;
vi.mock("../components/AgentDocumentView", () => ({
    AgentDocumentView: (p: HistoryDoc) => (
        <div>
            {(() => {
                docView = p;
                shown = p.documentNodes().filter((n) => n.type !== "day_divider");
                // Read the mark so a click that moves it re-renders this stand-in.
                p.jumpTargetId?.();
                return shown.length;
            })()}
        </div>
    ),
}));
let nav: HistoryNavigatorProps | null = null;
vi.mock("./HistoryNavigator", async (importOriginal) => ({
    ...(await importOriginal<typeof import("./HistoryNavigator")>()),
    HistoryNavigator: (p: HistoryNavigatorProps) => {
        nav = p;
        return null;
    },
}));

import { AgentHistoryView, HISTORY_PAGE } from "./AgentHistoryView";
import { resetHistoryPlacesForTests } from "./history-place";

const flush = async (ms = 0) => {
    await vi.advanceTimersByTimeAsync(ms);
    for (let i = 0; i < 10; i++) await Promise.resolve();
};
const mount = () => render(() => <AgentHistoryView blockId="hist-1" sourceBlockId="live-1" agentId="a1" outputFormat={() => "claude-stream-json"} />);
const meta = (): string => document.querySelector(".agent-history-meta")?.textContent ?? "";
const texts = () => shown.map((n) => (n.type === "markdown" ? n.content : n.type === "user_message" ? n.message : n.type));

beforeEach(() => {
    vi.useFakeTimers();
    disk.lines = [user("q1"), text("a1")];
    disk.archived = [text("old 0"), text("old 1"), text("old 2")];
    disk.gen = "g1";
    disk.failCount = false;
    counts.n = 0;
    subject = new Emitter<unknown>();
    setDormant(false);
    shown = [];
    nav = null;
    docView = null;
});
afterEach(() => {
    cleanup();
    resetHistoryPlacesForTests();
    vi.useRealTimers();
});

describe("the header's meta line", () => {
    it("says it is loading until the first page arrives", async () => {
        mount();
        expect(meta()).toBe("loading history…");
        await flush();
        expect(meta()).not.toBe("loading history…");
    });

    it("says why a page could not be read", async () => {
        disk.failCount = true;
        mount();
        await flush();
        expect(meta()).toBe("couldn't load history: srv is down");
    });

    it("says there is no history for an empty transcript", async () => {
        disk.lines = [];
        mount();
        await flush();
        expect(meta()).toBe("no recorded history");
    });

    it("says the whole transcript is loaded when it fits one page", async () => {
        mount();
        await flush();
        expect(meta()).toBe("full history loaded");
        // And the list offers nothing earlier beside it.
        expect((docView as unknown as { hasOlderHistory?: () => boolean }).hasOlderHistory?.()).toBe(false);
    });

    it("counts the lines and points up when older ones remain", async () => {
        disk.lines = Array.from({ length: HISTORY_PAGE + 40 }, (_, i) => text(`t${i}`));
        mount();
        await flush();
        expect(meta()).toBe(`${HISTORY_PAGE + 40} lines · scroll up for earlier`);
        expect((docView as unknown as { hasOlderHistory?: () => boolean }).hasOlderHistory?.()).toBe(true);
    });

    it("names the lines a jump shows, and an archive says so", async () => {
        mount();
        await flush();
        nav!.onJump(1);
        await flush();
        expect(meta()).toBe("lines 1–1 of 2");
        nav!.onOpenArchive(ARCHIVE);
        await flush();
        expect(meta()).toBe("archived conversation · lines 1–3 of 3");
        nav!.onJump(0);
        await flush();
        expect(meta()).toBe("nothing before this point");
    });
});

describe("the poll for lines no event brings", () => {
    it("asks for the line count every five seconds while shown, and shows lines it finds on the second look", async () => {
        mount();
        await flush();
        const before = counts.n;
        // Another writer appended: no event, only the count moves.
        disk.lines.push(user("q2"));
        await flush(5_000);
        expect(counts.n).toBe(before + 1);
        expect(texts()).toEqual(["q1", "a1"]);
        await flush(5_000);
        expect(counts.n).toBe(before + 2);
        await flush(1_000);
        expect(texts()).toEqual(["q1", "a1", "q2"]);
    });

    it("does not ask while the tab is hidden", async () => {
        mount();
        await flush();
        setDormant(true);
        await flush();
        const before = counts.n;
        await flush(20_000);
        expect(counts.n).toBe(before);
    });

    it("starts over when the stream was recreated under a new generation", async () => {
        mount();
        await flush();
        disk.lines = [user("fresh")];
        disk.gen = "g7";
        await flush(5_000);
        await flush(1_500);
        expect(texts()).toEqual(["fresh"]);
    });

    it("stops asking once the view is gone", async () => {
        const r = mount();
        await flush();
        r.unmount();
        const before = counts.n;
        await flush(20_000);
        expect(counts.n).toBe(before);
    });
});

const jumpButton = (): HTMLButtonElement | null => document.querySelector(".agent-jump-last-message");
const people = () => shown.filter((n) => n.type === "user_message");

describe("the jump to your last message", () => {
    it("is absent when the transcript has no message of the person's", async () => {
        disk.lines = [];
        mount();
        await flush();
        expect(jumpButton()).toBeNull();
        expect(docView!.jumpTargetId?.()).toBeNull();
    });

    it("stays and says there is no earlier message when the only one is already marked", async () => {
        mount();
        await flush();
        const btn = jumpButton();
        expect(btn).not.toBeNull();
        expect(btn!.getAttribute("aria-disabled")).toBe("true");
        expect(btn!.getAttribute("aria-label")).toBe("No earlier message");
        expect(btn!.getAttribute("data-hover-tip")).toBe("No earlier message");
        expect(docView!.jumpTargetId?.()).toBe(people()[0].id);
    });

    it("steps to the earlier message on the first click, and a second click in the same turn steps again", async () => {
        disk.lines = [user("one"), user("two"), user("three")];
        mount();
        await flush();
        const ids = people().map((n) => n.id);
        expect(ids).toHaveLength(3);
        expect(docView!.jumpTargetId?.()).toBe(ids[2]);
        const btn = jumpButton()!;
        expect(btn.hasAttribute("aria-disabled")).toBe(false);
        btn.click();
        btn.click();
        await flush();
        expect(docView!.jumpTargetId?.()).toBe(ids[0]);
        expect(docView!.scrollCommand?.()).toMatchObject({ nodeId: ids[0], align: "top" });
        expect(jumpButton()!.getAttribute("aria-disabled")).toBe("true");
        expect(jumpButton()!.getAttribute("aria-label")).toBe("No earlier message");
    });

    it("follows a newer message that arrives while the jump is in flight", async () => {
        disk.lines = [user("first"), user("second")];
        mount();
        await flush();
        const first = people()[0].id;
        jumpButton()!.click();
        expect(docView!.jumpTargetId?.()).toBe(first);
        disk.lines.push(user("third"));
        await flush(5_000);
        await flush(5_000);
        await flush(1_000);
        const third = people().find((n) => n.message === "third");
        expect(third).toBeDefined();
        expect(docView!.jumpTargetId?.()).toBe(third!.id);
        expect(docView!.scrollCommand?.()).toMatchObject({ nodeId: third!.id, align: "latest" });
        expect(jumpButton()!.hasAttribute("aria-disabled")).toBe(false);
    });
});
