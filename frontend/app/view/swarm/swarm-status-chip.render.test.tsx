// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Swarm status chip shows three states: working (red, mid-turn), question
 * (theme primary, mid-turn and waiting on the user, with the question timer's
 * countdown) and idle (green, everything else). User requests, 2026-09-27 and
 * 2026-10-02.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// The question panel publishes its timer to block meta; nothing to talk to here.
vi.mock("@/app/store/services", () => ({ ObjectService: { UpdateObjectMeta: () => Promise.resolve() } }));

// The agent's long-running tool calls, newest first, as the Swarm reads them from the pane's document.
const longRunning = vi.hoisted(() => ({
    rows: [] as Array<{ id: string; title: string; command?: string; startedAt: number }>,
    calls: 0,
}));
vi.mock("./swarm-longrunning", async (importOriginal) => ({
    ...(await importOriginal<typeof import("./swarm-longrunning")>()),
    longRunningToolRows: () => {
        longRunning.calls++;
        return longRunning.rows;
    },
}));

import { AgentStatusChip, chipStatus, type AgentDisplayStatus } from "./swarm-view";
import { SPINNER_FRAMES, SPINNER_STILL } from "@/app/element/AsciiSpinner";
import {
    noteQuestionActivity,
    resetQuestionTimersForTests,
    startQuestionTimer,
} from "@/app/store/question-timer";
import { AgentQuestionPanel } from "@/app/view/agent/components/AgentQuestionPanel";
import type { ToolNode } from "@/app/agent-model/types";

afterEach(() => {
    cleanup();
    resetQuestionTimersForTests();
    longRunning.rows = [];
    longRunning.calls = 0;
});

describe("chipStatus", () => {
    it("mid-turn states are working", () => {
        for (const s of ["working", "tools", "stopping"] as AgentDisplayStatus[]) {
            expect(chipStatus(s)).toBe("working");
        }
    });

    it("everything else is idle", () => {
        for (const s of ["idle", "error", "disconnected", "unknown", "interrupted"] as AgentDisplayStatus[]) {
            expect(chipStatus(s)).toBe("idle");
        }
    });

    // `error` above is a turn that failed in this window; `crashed` is srv's word for the agent.
    it("an agent srv says ended with an error is error", () => {
        expect(chipStatus("crashed")).toBe("error");
    });

    it("mid-turn and waiting on the user is question", () => {
        for (const s of ["working", "tools", "stopping"] as AgentDisplayStatus[]) {
            expect(chipStatus(s, true)).toBe("question");
        }
    });

    it("a waiting flag on an agent with no turn in flight stays idle", () => {
        expect(chipStatus("idle", true)).toBe("idle");
    });

    it("an agent that ended its turn with a Browser request open is question, until a turn is in flight", () => {
        expect(chipStatus("idle", true, true)).toBe("question");
        expect(chipStatus("idle", false, true)).toBe("question");
        expect(chipStatus("working", false, true)).toBe("working");
        expect(chipStatus("idle", false, false)).toBe("idle");
    });
});

describe("an agent with no process", () => {
    it("is stopped, not idle, with the still dot", () => {
        expect(chipStatus("stopped")).toBe("stopped");
        const { container } = render(() => <AgentStatusChip status="stopped" />);
        const el = container.querySelector(".swarm-status-chip")!;
        expect(el.querySelector(".swarm-status-label")!.textContent).toBe("stopped");
        expect(el.classList.contains("swarm-status-chip--stopped")).toBe(true);
        expect(el.querySelector(".swarm-status-dot")).not.toBeNull();
        expect(el.querySelector(".swarm-status-spinner")).toBeNull();
    });
});

describe("AgentStatusChip: question", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    const chip = (container: HTMLElement) => container.querySelector(".swarm-status-chip")!;
    const label = (container: HTMLElement) => chip(container).querySelector(".swarm-status-label")!.textContent;
    const countdown = (container: HTMLElement) => chip(container).querySelector(".swarm-status-countdown");

    it("is labelled question, with the question class and the ASCII spinner", () => {
        const { container } = render(() => <AgentStatusChip status="working" awaitingUser />);
        expect(label(container)).toBe("question");
        expect(chip(container).classList.contains("swarm-status-chip--question")).toBe(true);
        expect(chip(container).querySelector(".swarm-status-spinner")).not.toBeNull();
        expect(chip(container).querySelector(".swarm-status-dot")).toBeNull();
    });

    it("keeps the spinner and the word in one piece, apart from the countdown", () => {
        startQuestionTimer("b1", { durationMs: 30_000, onExpire: vi.fn() });
        const { container } = render(() => <AgentStatusChip status="working" awaitingUser blockId="b1" />);
        const word = chip(container).querySelector(".swarm-status-word")!;
        expect([...word.children].map((c) => c.classList[0])).toEqual(["swarm-status-spinner", "swarm-status-label"]);
        expect(countdown(container)!.parentElement).toBe(chip(container));
    });

    it("shows the question timer's seconds and band, ticking", () => {
        startQuestionTimer("b1", { durationMs: 30_000, onExpire: vi.fn() });
        const { container } = render(() => <AgentStatusChip status="working" awaitingUser blockId="b1" />);
        expect(countdown(container)!.textContent).toBe("30s");
        expect(countdown(container)!.classList.contains("swarm-status-countdown--default")).toBe(true);

        vi.advanceTimersByTime(20_000);
        expect(countdown(container)!.textContent).toBe("10s");
        expect(countdown(container)!.classList.contains("swarm-status-countdown--warning")).toBe(true);
        vi.advanceTimersByTime(5_000);
        expect(countdown(container)!.classList.contains("swarm-status-countdown--critical")).toBe(true);
    });

    it("reads paused while the user is active", () => {
        startQuestionTimer("b1", { durationMs: 30_000, onExpire: vi.fn() });
        const { container } = render(() => <AgentStatusChip status="working" awaitingUser blockId="b1" />);
        noteQuestionActivity("b1");
        expect(countdown(container)!.textContent).toBe("· paused");
    });


    it("shows plain question without timer state", () => {
        const { container } = render(() => <AgentStatusChip status="working" awaitingUser blockId="nobody" />);
        expect(label(container)).toBe("question");
        expect(countdown(container)).toBeNull();
    });

    it("shows no countdown unless it's in the question state", () => {
        startQuestionTimer("b1", { durationMs: 30_000, onExpire: vi.fn() });
        const { container } = render(() => <AgentStatusChip status="idle" awaitingUser blockId="b1" />);
        expect(label(container)).toBe("idle");
    });

    // One timer surfaced in two places: the panel and the chip never disagree.
    it("shows the same seconds as the question panel", () => {
        const question: ToolNode = {
            type: "tool",
            id: "q1",
            tool: "Other",
            params: {},
            status: "awaiting_answer",
            collapsed: false,
            summary: "",
            question: {
                type: "ask_user_question",
                tool_use_id: "q1",
                questions: [{ question: "Pick", header: "H", multiSelect: false, options: [{ label: "A" }] }],
            },
        };
        const [pending] = createSignal<ToolNode[]>([question]);
        const { container } = render(() => (
            <>
                <AgentQuestionPanel blockId="b1" pending={pending} onAnswer={vi.fn()} onCancel={vi.fn()} />
                <AgentStatusChip status="working" awaitingUser blockId="b1" />
            </>
        ));
        const panelSeconds = () => /in (\d+)s/.exec(container.querySelector(".agent-question-panel-countdown")!.textContent!)![1];
        const chipSeconds = () => countdown(container)!.textContent!.replace("s", "");
        expect(panelSeconds()).toBe("30");
        expect(chipSeconds()).toBe("30");
        vi.advanceTimersByTime(7_000);
        expect(panelSeconds()).toBe("23");
        expect(chipSeconds()).toBe("23");
    });
});

describe("AgentStatusChip", () => {
    it("labels and classes the chip with one of the two states; 'tools' never appears", () => {
        const { container } = render(() => <AgentStatusChip status="tools" />);
        const chip = container.querySelector(".swarm-status-chip")!;
        expect(chip.querySelector(".swarm-status-label")!.textContent).toBe("working");
        expect(chip.classList.contains("swarm-status-chip--working")).toBe(true);
        expect(chip.querySelector(".swarm-status-spinner")).not.toBeNull();
        expect(chip.querySelector(".swarm-status-dot")).toBeNull();
    });

    it("says an agent whose process ended with an error in the app's own word, with a still dot", () => {
        const { container } = render(() => <AgentStatusChip status="crashed" />);
        const chip = container.querySelector(".swarm-status-chip")!;
        expect(chip.textContent).toBe("error");
        expect(chip.classList.contains("swarm-status-chip--error")).toBe(true);
        expect(chip.querySelector(".swarm-status-dot")).not.toBeNull();
    });

    it("says an agent somebody stopped is stopped, not idle, and still says what it does while a turn runs", () => {
        const [status, setStatus] = createSignal<AgentDisplayStatus>("idle");
        const { container } = render(() => <AgentStatusChip status={status()} stopped />);
        const chip = () => container.querySelector(".swarm-status-chip")!;
        expect(chip().textContent).toBe("stopped");
        expect(chip().classList.contains("swarm-status-chip--stopped")).toBe(true);
        setStatus("working");
        expect(chip().querySelector(".swarm-status-label")!.textContent).toBe("working");
        expect(chip().classList.contains("swarm-status-chip--working")).toBe(true);
    });

    it("follows the status as it changes (props read reactively, not destructured once)", () => {
        const [status, setStatus] = createSignal<AgentDisplayStatus>("working");
        const { container } = render(() => <AgentStatusChip status={status()} />);
        const chip = () => container.querySelector(".swarm-status-chip")!;
        const text = () => chip().querySelector(".swarm-status-label")!.textContent;
        expect(text()).toBe("working");
        setStatus("idle");
        expect(text()).toBe("idle");
        expect(chip().classList.contains("swarm-status-chip--idle")).toBe(true);
        setStatus("tools");
        expect(text()).toBe("working");
    });

    // User, 2026-10-11: the animated states show the composer's ASCII spinner
    // instead of a pulsing dot; the resting state keeps a still dot.
    it("idle keeps a still dot and no spinner; the animated states swap it for the spinner", () => {
        const [status, setStatus] = createSignal<AgentDisplayStatus>("idle");
        const { container } = render(() => <AgentStatusChip status={status()} />);
        const chip = () => container.querySelector(".swarm-status-chip")!;
        expect(chip().querySelector(".swarm-status-dot")).not.toBeNull();
        expect(chip().querySelector(".swarm-status-spinner")).toBeNull();
        setStatus("working");
        expect(chip().querySelector(".swarm-status-dot")).toBeNull();
        expect([...SPINNER_FRAMES, SPINNER_STILL]).toContain(chip().querySelector(".swarm-status-spinner")?.textContent ?? "");
        setStatus("idle");
        expect(chip().querySelector(".swarm-status-dot")).not.toBeNull();
        expect(chip().querySelector(".swarm-status-spinner")).toBeNull();
    });
});

// The selection border follows the focused pane's ACTIVE tab: switching a
// multi-tab pane to another agent keeps the same focused node, so reading the
// node alone left the border stuck on the previous agent (user, 2026-09-27).
describe("focusedActiveBlockId", () => {
    it("follows a tab switch inside the same focused pane", async () => {
        const { createRoot, createMemo } = await import("solid-js");
        const { focusedActiveBlockId } = await import("./swarm-view");
        const [tree, setTree] = createSignal(0);
        const node = { data: { blockId: "agentA", activeBlockId: "agentA", blockStack: ["agentA", "agentB"] } };
        const model = {
            localTreeStateAtom: () => tree(),
            // Same node object before and after the switch, like LayoutModel's memo.
            focusedNode: () => node,
        } as any;
        createRoot((dispose) => {
            const focused = createMemo(() => focusedActiveBlockId(model));
            expect(focused()).toBe("agentA");
            node.data.activeBlockId = "agentB";
            node.data.blockId = "agentB";
            setTree(1); // setActiveBlockInStack republishes the tree state
            expect(focused()).toBe("agentB");
            dispose();
        });
    });
});

// SPEC_LONG_RUNNING_ACTIVITY_ANIMATIONS_2026_11_02.md §6: the slash says "working"; a working agent whose
// current tool call has run for 30 s or more shows that kind of work instead, so the fleet view tells
// building from waiting on CI.
describe("AgentStatusChip: the kind of long-running work", () => {
    const row = (id: string, command: string, startedAt = Date.now() - 60_000) => ({ id, title: command, command, startedAt });
    const kind = (container: HTMLElement) => container.querySelector(".swarm-status-chip .activity-animation")?.getAttribute("data-bucket");

    it("a working agent with a long call shows its bucket in place of the slash", () => {
        longRunning.rows = [row("t1", "cargo build --release")];
        const { container } = render(() => <AgentStatusChip status="working" blockId="b1" />);
        expect(kind(container)).toBe("build");
        expect(container.querySelector(".swarm-status-spinner")).toBeNull();
        expect(container.querySelector(".swarm-status-label")!.textContent).toBe("working");
    });

    it("takes the longest-running call (rows come newest first)", () => {
        longRunning.rows = [row("t2", "git push", Date.now() - 31_000), row("t1", "vitest run", Date.now() - 300_000)];
        const { container } = render(() => <AgentStatusChip status="tools" blockId="b1" />);
        expect(kind(container)).toBe("test");
    });

    it("keeps the slash when no call has run long", () => {
        const { container } = render(() => <AgentStatusChip status="working" blockId="b1" />);
        expect(kind(container)).toBeUndefined();
        expect(container.querySelector(".swarm-status-spinner")).not.toBeNull();
    });

    it("an agent that isn't working keeps its dot, and a question its slash", () => {
        longRunning.rows = [row("t1", "cargo build")];
        const idle = render(() => <AgentStatusChip status="idle" blockId="b1" />);
        expect(kind(idle.container)).toBeUndefined();
        expect(idle.container.querySelector(".swarm-status-dot")).not.toBeNull();
        cleanup();
        const asking = render(() => <AgentStatusChip status="working" awaitingUser blockId="b1" />);
        expect(kind(asking.container)).toBeUndefined();
        expect(asking.container.querySelector(".swarm-status-spinner")).not.toBeNull();
    });

    // The row already read its long-running calls for the header and the buckets; the chip reusing
    // them is the census's fix (one classification of the pane's transcript a second, not two).
    it("uses the row's own rows when it is given them, instead of reading the transcript again", () => {
        longRunning.rows = [row("t1", "cargo build --release")];
        const rows = () => longRunning.rows;
        const { container } = render(() => <AgentStatusChip status="working" blockId="b1" rows={rows} />);
        expect(kind(container)).toBe("build");
        expect(longRunning.calls).toBe(0);
    });
});
