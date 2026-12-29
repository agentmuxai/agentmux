// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Every mark a Fleet row can carry is drawn on the row's one wrapping line
 * (docs/specs/SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27.md). Each kind of row is drawn with all of them on. A mark
 * drawn anywhere else in the row, or on a line of its own, fails here: add it as a child of the row's head
 * (swarm-row-head.tsx) and to the list below.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const BLOCK = "tags-b1";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { DockNodeStatusCommand: () => Promise.resolve() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// The agent is on a Kanban task, so its card carries the task line.
vi.mock("@/app/view/kanban/kanban-held", () => ({
    HeldTaskChip: (props: { id?: string }) => (
        <button id={props.id} class="kanban-held-chip">
            #12 Build the installer
        </button>
    ),
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: () => {} }));
vi.mock("@/app/store/agent-runtime-live", () => ({
    openAgentInActiveTab: async () => undefined,
    startAgent: async () => undefined,
    sharedAgentRuntime: () => ({ rowOf: () => ({ quiet_since_ms: Date.now() - 22 * 60_000 }), rows: () => [] }),
}));
vi.mock("@/app/store/turn-awareness", async (original) => ({ ...(await original<object>()), unseenTurnsFor: () => ({}) }));
vi.mock("@/app/view/agent/turn-trigger-text", async (original) => ({ ...(await original<object>()), awaySummary: () => "Two turns finished" }));
vi.mock("@/app/store/messages-unread", () => ({ messagesUnreadFor: () => ({ unread: 3, needsYou: false }) }));
vi.mock("@/app/store/turn-gate-state", async (original) => ({ ...(await original<object>()), turnGateMode: () => "shadow", isTurnGateMarked: () => true }));
vi.mock("./swarm-row-registration", async (original) => ({
    ...(await original<object>()),
    useRegistrationFlag: () => () => ({ block_id: BLOCK, agent_id: "uid-1", remote: [{ channel: "dev", pid: 1, updated_at: Date.now() }] }),
}));
vi.mock("./swarm-build-slot", async (original) => ({
    ...(await original<object>()),
    useBuildSlotHolder: () => () => ({ block_id: BLOCK, since_ms: Date.now() - 4 * 60_000, reason: "cargo test", command: "cargo test" }),
}));
vi.mock("./swarm-model-facts", async (original) => ({ ...(await original<object>()), modelFactsForRow: () => ({ label: "Opus 5.5", source: "effective" }) }));
// The master switch is off until the person turns it on; the words show only while it is on.
vi.mock("@/app/store/supervisor", async (original) => ({ ...(await original<object>()), supervisorEnabled: () => true }));
vi.mock("@/app/view/agent/privacy-level", async (original) => ({ ...(await original<object>()), agentPrivacy: () => "limited" }));

import { __resetAllSlots, dispatch, registerPane } from "@/app/store/agent-document-store";
import { MOS } from "@/app/store/global";
import type { DocumentNode } from "@/app/agent-model/types";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { MuxObjUpdate } from "@/types/rpc/MuxObjUpdate";
import { NO_BACKGROUND_TASKS } from "./swarm-background";
import type { AgentTreeNode, SwarmViewModel } from "./swarm-model";
import type { RemoteRow } from "./swarm-remote";
import { StoppedAgents } from "./swarm-stopped-agents";
import { RowHead } from "./swarm-row-head";
import { AgentRow, RemoteAgentRow } from "./swarm-view";

afterEach(() => {
    cleanup();
    __resetAllSlots();
});

const model = {
    isAgentCollapsed: () => true,
    toggleAgentCollapsed: () => {},
    isSelected: () => false,
    toggleSelected: () => {},
} as unknown as SwarmViewModel;

const held = { "agent:held_input": { agentId: "uid-1", messages: ["a", "b"] } };

function seedLocalRow(): void {
    MOS.updateMuxObject({
        updatetype: "update",
        otype: "block",
        oid: BLOCK,
        obj: {
            otype: "block",
            oid: BLOCK,
            version: 1,
            meta: {
                agentId: "uid-1",
                agentProvider: "claude",
                "agent:parked": true,
                "agent:seat": { role: "leader", qualifier: "product", lead: null, area: null },
                "agent:mcp_health": { state: "gave_up" },
                "agent:spend_today": { day: Math.floor(Date.now() / 86_400_000), spent: 4.2, cap: 50 },
                "supervisor:mode": "drive",
                "supervisor:state": { status: "continued", mode: "drive", continuations: 3, history: [] },
                "session:last_activity_ms": Date.now() - 60_000,
                ...held,
            },
        } as unknown as Block,
    } as MuxObjUpdate);
    registerPane(BLOCK);
    const sleeping = {
        type: "tool",
        id: "t1",
        tool: "Bash",
        toolName: "Bash",
        status: "running",
        timestamp: Date.now() - 12 * 60_000,
        params: { command: "sleep 3000" },
        collapsed: false,
        summary: "",
    } as DocumentNode;
    dispatch(BLOCK, { type: "StreamFlush", newNodes: [sleeping], updatedNodes: [] }, "system");
}

const node: AgentTreeNode = {
    blockId: BLOCK,
    agentName: "Oak",
    agentProvider: "claude",
    activitySummary: null,
    line: { text: "No activity yet", source: "status" },
    contextTokens: 64_000,
    agentStatus: "running",
    agentToolRows: [],
    workflowRows: [],
    shellRows: [],
    cronRows: [],
    todoRows: [],
    todosTruncated: 0,
    todosPartial: false,
    currentTool: "Bash: sleep 3000",
    backgroundTasks: NO_BACKGROUND_TASKS,
} as unknown as AgentTreeNode;

/** Every mark a local agent's row has after its name, one selector each. */
const LOCAL_MARKS = [
    ".swarm-seat-badge",
    ".swarm-model-tag",
    ".swarm-supervisor-words",
    '.ui-tag[title^="Running with no pane"]',
    '[data-testid="swarm-gate-chip"]',
    '[data-testid="privacy-chip"]',
    ".block-frame-unseen-turns",
    ".messages-unread-chip",
    ".swarm-reg-badge",
    ".swarm-held",
    ".swarm-mcp-health",
    ".swarm-build-slot",
    '[data-testid="spend-chip"]',
    ".swarm-long-tool",
    ".swarm-quiet",
    ".swarm-ctx-size",
    ".swarm-agent-collapsed-count",
];

/** What a row's card holds beside its head: the lines under it. A new child here is a new line of its own. */
const UNDER_LINES = ["swarm-agent-row", "swarm-activity-summary", "kanban-held-chip", "swarm-current-tool", "swarm-remote-pair", "swarm-remote-agent-line", "swarm-row-hint"];

function expectOnTheLine(root: Element, marks: string[]): void {
    const line = root.querySelector(".swarm-row-line")!;
    for (const mark of marks) expect(line.querySelector(mark), `${mark} is not on the row's line`).not.toBeNull();
    for (const tag of root.querySelectorAll(".ui-tag, .ui-pill")) {
        expect(tag.closest(".swarm-row-line"), `"${tag.textContent}" is drawn outside the row's line`).not.toBeNull();
    }
}

const childClasses = (el: Element) => [...el.children].map((c) => c.classList[0]);

/** What a screen reader is given for `attr`: the words of the elements it points at. */
const said = (el: Element, attr: "aria-labelledby" | "aria-describedby") =>
    el.getAttribute(attr)!.split(" ").map((id) => document.getElementById(id)?.textContent ?? "").join(" ");

/** The row is named with its name and state; its description has the rest and says neither again. */
function expectSaidOnce(el: Element, rest: string[]): void {
    const description = said(el, "aria-describedby").toLowerCase();
    const words = said(el, "aria-labelledby").toLowerCase().split(/\s+/).filter(Boolean);
    expect(words.length).toBeGreaterThan(1);
    for (const word of words) expect(description, `"${word}" is read twice`).not.toContain(word);
    for (const part of rest) expect(description).toContain(part.toLowerCase());
}

describe("Fleet row marks", () => {
    it("are all on the line of a local agent's row", () => {
        seedLocalRow();
        const { container } = render(() => <AgentRow node={() => node} focusedBlockId={() => null} model={model} />);
        const card = container.querySelector(".swarm-agent-card")!;
        expectOnTheLine(card, LOCAL_MARKS);
        expect(childClasses(card).filter((c) => !UNDER_LINES.includes(c))).toEqual([]);
        expect(card.querySelector(".swarm-ctx-size")!.textContent).toBe("64k context");
        expect(card.querySelector('[data-testid="privacy-chip"]')!.textContent).toBe("Privacy: limited");
        expect(card.querySelector(".messages-unread-chip .fa-message")).not.toBeNull();
    });

    const remoteRow = (stale: boolean) =>
        ({
            section: { key: "lan:oak", host: "oak", title: "Oak", badge: "LAN", tier: "lan", platform: "macOS", stale, seenAtMs: Date.now() - 60_000, agents: [] },
            agent: { name: "Juniper", block_id: "r1", status: "stopped", seat: { role: "worker" } },
        }) as unknown as RemoteRow;

    it("are all on the line of another computer's row", () => {
        for (const stale of [false, true]) {
            const { container } = render(() => <RemoteAgentRow model={model} row={remoteRow(stale)} />);
            const group = container.querySelector(".swarm-remote-agent-group")!;
            expectOnTheLine(group, [".swarm-seat-badge", ".swarm-remote-title", ...(stale ? [".swarm-remote-seen"] : [])]);
            expect(childClasses(group).filter((c) => !UNDER_LINES.includes(c))).toEqual([]);
            cleanup();
        }
    });

    it("leave out where it runs under its computer's heading, which says it", () => {
        const { container } = render(() => <RemoteAgentRow model={model} row={remoteRow(false)} underHeading />);
        const line = container.querySelector(".swarm-row-line")!;
        expect(line.querySelector(".swarm-remote-title")).toBeNull();
        expect([...line.querySelectorAll(":scope > .swarm-row-marks > .ui-tag")].map((t) => t.textContent)).toEqual([]);
    });

    it("are all on the line of a stopped agent's row", () => {
        const stopped = { agent_id: "uid-1", name: "Maple", provider: "claude", state: "stopped", block_id: BLOCK } as unknown as AgentRuntime;
        seedLocalRow();
        const { container } = render(() => (
            <StoppedAgents agents={() => [stopped]} hasLive={() => false} onOpen={async () => undefined} onStart={async () => undefined} />
        ));
        const row = container.querySelector(".swarm-stopped__row")!;
        expectOnTheLine(row, [".swarm-held"]);
        expect(childClasses(row)).toEqual(["swarm-agent-row"]);
    });

    it("are read out once: a row's description leaves out the name and the state that name it", () => {
        seedLocalRow();
        const live = render(() => <AgentRow node={() => node} focusedBlockId={() => null} model={model} />);
        expectSaidOnce(live.container.querySelector(".swarm-agent-card")!, ["Leader · product", "Opus 5.5", "Privacy: limited", "64k context", "No activity yet", "#12 Build the installer"]);
        cleanup();
        const stopped = { agent_id: "uid-1", name: "Maple", provider: "claude", state: "stopped", block_id: BLOCK } as unknown as AgentRuntime;
        const rows = render(() => (
            <StoppedAgents agents={() => [stopped]} hasLive={() => false} onOpen={async () => undefined} onStart={async () => undefined} />
        ));
        expectSaidOnce(rows.container.querySelector(".swarm-stopped__row")!, ["2 held"]);
    });

    it("say where another computer's agent runs on the row itself when no heading does", () => {
        const { container } = render(() => <RemoteAgentRow model={model} row={remoteRow(false)} />);
        const marks = container.querySelector(".swarm-row-marks")!;
        expect(marks.querySelector(".swarm-remote-title")!.textContent).toBe("Oak");
        expect([...marks.querySelectorAll(":scope > .ui-tag")].map((t) => t.textContent)).toEqual(["LAN", "macOS"]);
    });
});

describe("Fleet row head", () => {
    it("builds its status and its buttons once", () => {
        let made = 0;
        const Probe = () => {
            made++;
            return <span>probe</span>;
        };
        render(() => (
            <RowHead status={<Probe />} actions={<Probe />}>
                <span>mark</span>
            </RowHead>
        ));
        expect(made).toBe(2);
    });

    it("keeps no box for a status that turns out to be nothing", () => {
        const { container } = render(() => (
            <RowHead status={<Show when={false}>never</Show>}>
                <span>mark</span>
            </RowHead>
        ));
        expect(container.querySelector(".swarm-row-status")).toBeNull();
    });
});
