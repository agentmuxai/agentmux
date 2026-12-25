// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The History reader reached by Up from the conversation: it lands on the person's message before the
 * line asked for, goes on into the archived conversation, and Down leads back.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { Emitter } from "@/util/emitter";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocumentNode } from "../../../agent-model/types";
import { messageJumpControlsFor } from "../message-jump-bridge";
import { AgentHistoryView } from "./AgentHistoryView";
import { makeHistoryAt } from "./history-start-at";

const ARCHIVE = "agent:a1:archive:1000";
const user = (message: string) => JSON.stringify({ type: "user", message: { role: "user", content: message }, amx: { v: 1, verified: true, origin: { kind: "user" } } });

const { disk, archiveRows } = vi.hoisted(() => ({
    disk: { lines: [] as string[], archived: [] as string[] },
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
            const lines = req.archive_zone ? disk.archived : disk.lines;
            return { lines: lines.slice(req.offset, req.offset + req.limit), total: lines.length, stream: "g:agent:a1:current", gen: "g1" };
        }),
    },
}));
vi.mock("@/app/store/mps", () => ({ getFileSubject: () => Object.assign(new Emitter<unknown>(), { release: () => {} }) }));
vi.mock("@/app/store/block-component-registry", () => ({ isBlockDormant: () => () => false }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabDisplayed: () => () => true }));
vi.mock("@/app/store/agent-pane-layout-store", () => ({ registerPane: () => {}, unregisterPane: () => {} }));
vi.mock("./HistoryNavigator", async (importOriginal) => ({
    ...(await importOriginal<typeof import("./HistoryNavigator")>()),
    HistoryNavigator: () => null,
}));

let shown: DocumentNode[] = [];
vi.mock("../components/AgentDocumentView", () => ({
    AgentDocumentView: (p: { documentNodes: () => DocumentNode[] }) => (
        <div>
            {(() => {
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

beforeEach(() => {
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

    it("has a button back to the conversation", async () => {
        const back = vi.fn();
        const view = open(back);
        await settle();
        view.getByText("Back to conversation").click();
        expect(back).toHaveBeenCalledTimes(1);
    });
});
