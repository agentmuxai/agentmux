// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AttentionItem } from "@/app/notification/attention-list";
import type { EndedAsk } from "@/app/notification/ended-asks";
import type { WaitingApp } from "@/app/notification/waiting-for-you";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { JektHeldAgent } from "@/types/rpc/JektHeldAgent";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { cleanup, fireEvent, render, screen, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const open = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: open }));
// A bare view is opened through the resolver (deeplinks/open-view.ts).
vi.mock("@/app/deeplinks/open-view", () => ({ openViewForPerson: (view: string) => open(view) }));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => [] }) }));
// The live Kanban count would start the board's feed; a test that wants tasks passes `tasks`, and sets what the open
// panel is sent in `need`: the tasks (null from a srv that only counts) and the account episodes.
const need = vi.hoisted(() => ({ tasks: null as unknown[] | null, episodes: [] as unknown[] }));
vi.mock("@/app/view/kanban/kanban-held", () => ({ useKanbanNeeds: () => () => 0, useKanbanNeedRows: () => () => need.tasks, HeldTaskChip: () => null }));
vi.mock("@/app/store/account-availability", async (orig) => ({ ...(await orig<object>()), useAccountEpisodes: () => () => need.episodes }));
const openTask = vi.hoisted(() => vi.fn(async () => undefined));
vi.mock("@/app/util/open-kanban-task", () => ({ openKanbanTask: openTask }));
const goTo = vi.hoisted(() => vi.fn());
vi.mock("@/app/notification/attention-go", () => ({ goToAttention: goTo, attentionClick: () => () => true, isParkedItem: (i: { blockId: string }) => i.blockId === "parked" }));
vi.mock("@/app/notification/attention-list", () => ({ attentionItems: () => [], sharedAttentionRows: () => [], attentionTint: (hex?: string) => hex }));
vi.mock("@/app/notification/waiting-for-you", () => ({ waitingApps: () => [] }));
vi.mock("@/app/view/vault/vault-store", () => ({ vaultUses: () => [], vaultRequests: () => [] }));
const openVaultAt = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/vault/open-vault", () => ({ openVaultAt }));
const openSettingsAt = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/settings/open-settings", () => ({ openSettingsAt }));
const motion = vi.hoisted(() => ({ allowed: true, pulse: vi.fn() }));
vi.mock("@/app/motion/primitives", async (orig) => ({ ...(await orig<object>()), motionAllowed: () => motion.allowed, pulse: motion.pulse }));

import { SummaryStatus } from "./SummaryStatus";

afterEach(() => {
    cleanup();
    open.mockClear();
    goTo.mockClear();
    openVaultAt.mockClear();
    openSettingsAt.mockClear();
    openTask.mockClear();
    need.tasks = null;
    need.episodes = [];
    motion.pulse.mockClear();
    motion.allowed = true;
});

const item = (blockId: string, over: Partial<AttentionItem> = {}): AttentionItem => ({
    blockId,
    name: `Agent-${blockId}`,
    what: "asks you a question",
    since: Date.now() - 125_000,
    kinds: [],
    local: true,
    ...over,
});

const agent = (id: string, state: AgentRuntime["state"], over: Partial<AgentRuntime> = {}): AgentRuntime => ({
    agent_id: id,
    state,
    desired: "running",
    name: id,
    provider: "claude",
    icon: "",
    runtime: "host",
    block_id: id,
    ...over,
});

const use = (id: string, over: Partial<UseRequest> = {}): UseRequest =>
    ({ id, agent: "builder", block_id: "", entry_label: "Token", requested_ms: Date.now() - 60_000, goes_ahead: false, deadline_ms: 0, ...over }) as UseRequest;
const request = (id: string): VaultRequest => ({ id, agent: "builder", block_id: "", label: "", requested_ms: Date.now() - 60_000 }) as VaultRequest;

/** The live inputs, empty unless a test says so. */
const base = { rows: () => [] as AgentRuntime[], items: () => [] as AttentionItem[], apps: () => [] as WaitingApp[], uses: () => [] as UseRequest[], requests: () => [] as VaultRequest[], tasks: () => 0, ended: () => [] as EndedAsk[], held: () => [] as JektHeldAgent[] };
const part = (c: HTMLElement, id: string) => c.querySelector(`[data-part="${id}"]`) as HTMLElement | null;

const gone = (key: string, over: Partial<EndedAsk> = {}): EndedAsk => ({
    key,
    blockId: "p-" + key,
    name: "Korp",
    color: "#e8a33d",
    what: "asks to approve a Bash call",
    since: Date.now() - 80_000,
    endedAt: Date.now() - 8_000,
    how: "answered",
    ...over,
});

describe("SummaryStatus", () => {
    it("draws the agents item for stopped agents, and nothing else at zero", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "stopped"), agent("b", "error")]} />);
        expect(part(container, "agents")?.textContent).toBe("2");
        expect(part(container, "agents")?.getAttribute("data-tip")).toBe("2 agents");
        expect(part(container, "asks")).toBeNull();
        expect(container.querySelector(".status-summary__badge")).toBeNull();
    });

    // The summary is rebuilt on every refresh. A button drawn anew each time left a tip anchored to an element that was gone.
    it("keeps the same button for a part while its count changes", () => {
        const [rows, setRows] = createSignal([agent("a", "working"), agent("b", "working")]);
        const { container } = render(() => <SummaryStatus {...base} rows={rows} />);
        const before = part(container, "agents")!;
        expect(before.textContent).toBe("2");
        setRows([agent("a", "working"), agent("b", "working"), agent("c", "working")]);
        expect(part(container, "agents")).toBe(before);
        expect(before.textContent).toBe("3");
        expect(before.getAttribute("data-tip")).toBe("3 agents");
        // Same count, rebuilt inputs: still the one button.
        setRows([agent("a", "working"), agent("b", "working"), agent("c", "working")]);
        expect(part(container, "agents")).toBe(before);
    });

    it("counts an agent held by a sign-in or a limit as running, and shows each in a part of its own", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "signed_out"), agent("b", "limited"), agent("c", "limited")]} />);
        expect(part(container, "agents")?.textContent).toBe("3");
        expect(part(container, "signedout")?.textContent).toBe("1");
        expect(part(container, "signedout")?.getAttribute("data-tip")).toBe("1 agent is signed out");
        expect(part(container, "quota")?.textContent).toBe("2");
        expect(part(container, "quota")?.getAttribute("data-tip")).toBe("2 agents are out of quota");
        expect(container.querySelector(".status-summary__badge")).toBeNull();
        expect(container.querySelector("[data-core]")).toBeNull();
    });

    it("opens only the part that was clicked, with that part's row and its button", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "signed_out"), agent("b", "limited")]} tasks={() => 1} />);
        fireEvent.click(part(container, "quota")!);
        const quota = screen.getByRole("dialog", { name: "Out of quota" });
        expect(within(quota).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Out of quota"]);
        expect(within(quota).queryByText("needs you to sign in again")).toBeNull();
        expect(within(quota).getByText("is out of quota")).toBeTruthy();
        fireEvent.click(within(quota).getByRole("button", { name: "Go to b" }));
        expect(goTo).toHaveBeenCalledWith(expect.objectContaining({ blockId: "b", agentId: "b" }));
        fireEvent.click(part(container, "signedout")!);
        const signedOut = screen.getByRole("dialog", { name: "Signed out" });
        expect(within(signedOut).getByText("needs you to sign in again")).toBeTruthy();
    });

    it("shows the stopped agents that have messages waiting, lists each with its count, and opens the Swarm from its button", () => {
        const held = (): JektHeldAgent[] => [
            { agent_id: "a", agent_name: "Korp", reason: "not_running", count: 3, since_ms: Date.now() - 125_000 },
            { agent_id: "b", agent_name: "Clare", reason: "idle", count: 1, since_ms: Date.now() - 5_000 },
        ];
        const { container } = render(() => <SummaryStatus {...base} held={held} />);
        expect(part(container, "held")?.textContent).toBe("1");
        expect(part(container, "held")?.getAttribute("data-tip")).toBe("1 stopped agent has messages waiting");
        fireEvent.click(part(container, "held")!);
        const list = screen.getByRole("dialog", { name: "Messages waiting" });
        expect(within(list).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Messages waiting"]);
        expect(within(list).getByText("Korp")).toBeTruthy();
        expect(within(list).getByText("has 3 messages waiting: it is not running")).toBeTruthy();
        expect(within(list).queryByText("Clare")).toBeNull();
        fireEvent.click(within(list).getByRole("button", { name: "Open Korp in Fleet" }));
        expect(open).toHaveBeenCalledWith("swarm");
    });

    it("opens the list, not the Swarm, when only an agent out of quota waits", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("b", "limited")]} />);
        fireEvent.click(part(container, "quota")!);
        expect(screen.getByRole("dialog", { name: "Out of quota" })).toBeTruthy();
        expect(open).not.toHaveBeenCalled();
    });

    it("shows a part for each count, none for a zero, and says each in words in its tooltip", () => {
        const { container } = render(() => (
            <SummaryStatus
                {...base}
                rows={() => [agent("a", "working"), agent("b", "working")]}
                items={() => [item("q1"), item("q2"), item("w1", { kinds: ["browser"] })]}
                uses={() => [use("u1")]}
                requests={() => [request("r1")]}
                tasks={() => 4}
            />
        ));
        const shown = [...container.querySelectorAll(".status-summary__part")].map((e) => `${e.getAttribute("data-part")}:${e.textContent}`);
        expect(shown).toEqual(["agents:2", "asks:2", "browser:1", "vault:2", "tasks:4"]);
        expect(part(container, "vault")?.getAttribute("data-tip")).toBe("2 Vault requests wait on you");
        expect(part(container, "browser")?.getAttribute("data-tip")).toBe("1 browser pane needs you");
        expect(part(container, "tasks")?.getAttribute("data-tip")).toBe("4 Kanban tasks need you");
        expect(part(container, "agents")?.getAttribute("aria-label")).toBe("2 agents");
        expect(part(container, "asks")?.getAttribute("aria-label")).toBe("2 agents ask you something");
        expect(container.querySelector(".status-summary__badge")).toBeNull();
    });

    it("follows the rows, and goes with the last agent", () => {
        const [rows, setRows] = createSignal([agent("a", "idle")]);
        const { container } = render(() => <SummaryStatus {...base} rows={rows} />);
        expect(part(container, "agents")?.textContent).toBe("1");
        expect(part(container, "asks")).toBeNull();
        expect(container.querySelector(".status-summary__badge")).toBeNull();
        setRows([]);
        expect(part(container, "agents")?.textContent).toBe("0");
        expect(part(container, "agents")?.getAttribute("data-tip")).toBe("There are no agents.");
    });

    it("opens the agents panel on a click while nothing waits, and the Swarm from that panel", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "working")]} />);
        fireEvent.click(part(container, "agents")!);
        const list = screen.getByRole("dialog", { name: "Agents" });
        expect(open).not.toHaveBeenCalled();
        fireEvent.click(within(list).getByRole("button", { name: "Open Fleet" }));
        expect(open).toHaveBeenCalledWith("swarm");
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("lists a stopped agent, and a waiting one first", () => {
        const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("quiet", "stopped"), agent("hot", "signed_out")]} />);
        fireEvent.click(part(container, "agents")!);
        const ids = [...screen.getByRole("dialog", { name: "Agents" }).querySelectorAll("[data-agent]")].map((el) => el.getAttribute("data-agent"));
        expect(ids).toEqual(["hot", "quiet"]);
        expect(screen.getByRole("dialog").querySelector("[data-agent='hot']")?.hasAttribute("data-waiting")).toBe(true);
        expect(screen.getByRole("dialog").querySelector("[data-agent='quiet']")?.hasAttribute("data-waiting")).toBe(false);
    });

    it("labels Go for a pane, Open for a parked or no-pane agent, and opens the agent with no pane", () => {
        const noPane = agent("nopane", "idle");
        delete noPane.block_id;
        const { container } = render(() => (
            <SummaryStatus {...base} rows={() => [agent("shown", "working"), agent("parked", "idle", { block_id: "parked" }), noPane]} />
        ));
        fireEvent.click(part(container, "agents")!);
        const list = screen.getByRole("dialog", { name: "Agents" });
        expect(within(list).getByRole("button", { name: "Go to shown" })).toBeTruthy();
        expect(within(list).getByRole("button", { name: "Open parked" })).toBeTruthy();
        fireEvent.click(within(list).getByRole("button", { name: "Open nopane" }));
        expect(goTo).toHaveBeenCalledWith(expect.objectContaining({ blockId: "", agentId: "nopane" }));
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("stays while only a Vault request or a task waits, with no agent running", () => {
        const { container } = render(() => <SummaryStatus {...base} uses={() => [use("u1")]} tasks={() => 2} />);
        expect(container.querySelector(".status-summary")).not.toBeNull();
        expect(part(container, "agents")?.textContent).toBe("0");
        expect(part(container, "vault")?.textContent).toBe("1");
        expect(part(container, "tasks")?.textContent).toBe("2");
    });

    it("draws no shared badge, so a wait and the agents item are separate buttons", () => {
        const a = render(() => <SummaryStatus {...base} items={() => [item("q1")]} tasks={() => 2} />);
        expect(a.container.querySelector(".status-summary__badge")).toBeNull();
        expect(a.container.querySelector("[data-core]")).toBeNull();
        expect(part(a.container, "asks")?.textContent).toBe("1");
        expect(part(a.container, "tasks")?.textContent).toBe("2");
        expect(part(a.container, "agents")?.textContent).toBe("0");
    });

    it("keeps counting when the Vault's store has no list yet: a reply that leaves one out does not stop it", () => {
        const none = (() => undefined) as never;
        const { container } = render(() => <SummaryStatus {...base} uses={none} requests={none} items={() => [item("q1")]} />);
        expect(part(container, "asks")?.textContent).toBe("1");
        expect(part(container, "vault")).toBeNull();
    });

    it("keeps only the Vault item to the operator, so an ask does not hide its own count", () => {
        const a = render(() => <SummaryStatus {...base} items={() => [item("q1")]} uses={() => [use("u1")]} />);
        expect(part(a.container, "vault")?.hasAttribute("data-operator-only")).toBe(true);
        expect(part(a.container, "asks")?.hasAttribute("data-operator-only")).toBe(false);
    });

    it("keeps the Vault part to the operator: a widget cannot read or click it", () => {
        const { container } = render(() => <SummaryStatus {...base} uses={() => [use("u1")]} items={() => [item("q1")]} />);
        expect(part(container, "vault")?.hasAttribute("data-operator-only")).toBe(true);
        expect(part(container, "asks")?.hasAttribute("data-operator-only")).toBe(false);
    });

    describe("the list of who waits", () => {
        it("has a section for each part that has rows, each row with who, what, how long and a button", () => {
            const { container } = render(() => (
                <SummaryStatus
                    {...base}
                    items={() => [item("b1", { name: "Korp", what: "asks to approve a Bash call" }), item("b2", { local: false })]}
                    uses={() => [use("u1", { agent: "Clare", entry_label: "Deploy key" })]}
                    tasks={() => 3}
                />
            ));
            fireEvent.click(part(container, "asks")!);
            const asks = screen.getByRole("dialog", { name: "Asks" });
            expect(within(asks).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Asks"]);
            expect(within(asks).getByText("Korp")).toBeTruthy();
            expect(within(asks).getByText("asks to approve a Bash call")).toBeTruthy();
            expect(within(asks).getByText("asks you a question (in another window)")).toBeTruthy();
            expect(within(asks).queryByText("Clare")).toBeNull();
            expect(within(asks).queryByRole("button", { name: "Open Fleet" })).toBeNull();
            expect(within(asks).getAllByText(/1? ?min/).length).toBeGreaterThan(0);
            fireEvent.click(part(container, "asks")!);
            fireEvent.click(part(container, "vault")!);
            const vault = screen.getByRole("dialog", { name: "Vault" });
            expect(within(vault).getByText("Clare")).toBeTruthy();
            expect(within(vault).getByText("asks to use Deploy key")).toBeTruthy();
            fireEvent.click(part(container, "vault")!);
            fireEvent.click(part(container, "tasks")!);
            expect(within(screen.getByRole("dialog", { name: "Tasks" })).getByText("3 tasks need you")).toBeTruthy();
        });

        it("keeps the Vault's rows to the operator too: their agents, entries and Answer buttons are not for a widget to read or click", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("b1")]} uses={() => [use("u1")]} />);
            fireEvent.click(part(container, "vault")!);
            const list = screen.getByRole("dialog", { name: "Vault" });
            const sections = [...list.querySelectorAll("section")];
            expect(sections.map((x) => [x.getAttribute("aria-label"), x.hasAttribute("data-operator-only")])).toEqual([["Vault", true]]);
            expect(within(sections[0] as HTMLElement).getByText("asks to use Token")).toBeTruthy();
            expect(within(list).queryByText("asks you a question")).toBeNull();
        });

        it("opens only the Vault when that item is clicked", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("b1")]} uses={() => [use("u1")]} tasks={() => 1} />);
            fireEvent.click(part(container, "vault")!);
            expect(within(screen.getByRole("dialog", { name: "Vault" })).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Vault"]);
        });

        it("takes the person to the pane from its row and closes the list", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("b1", { name: "Korp" }), item("b2")]} />);
            fireEvent.click(part(container, "asks")!);
            fireEvent.click(screen.getByRole("button", { name: "Go to Korp" }));
            expect(goTo).toHaveBeenCalledWith(expect.objectContaining({ blockId: "b1" }));
            expect(screen.queryByRole("dialog")).toBeNull();
        });

        it("offers Open for an agent that runs with no pane", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("parked", { name: "Clare" })]} />);
            fireEvent.click(part(container, "asks")!);
            fireEvent.click(screen.getByRole("button", { name: "Open Clare" }));
            expect(goTo).toHaveBeenCalledWith(expect.objectContaining({ blockId: "parked" }));
        });

        it("opens the Vault at a request that has no pane, and the Kanban from its row", () => {
            const { container } = render(() => <SummaryStatus {...base} uses={() => [use("u1")]} tasks={() => 2} />);
            fireEvent.click(part(container, "vault")!);
            fireEvent.click(screen.getByRole("button", { name: "Answer builder" }));
            expect(openVaultAt).toHaveBeenCalledWith("u1");
            fireEvent.click(part(container, "tasks")!);
            fireEvent.click(screen.getByRole("button", { name: "Open the Kanban" }));
            expect(open).toHaveBeenCalledWith("kanban");
        });

        const needTask = (num: number, updatedAt: number, over: Record<string, unknown> = {}, card: Record<string, unknown> = {}) => ({
            id: `w${num}`,
            title: `Made-up task ${num}`,
            state: "blocked",
            attempts: 0,
            claimed_by_uid: "",
            holder: null,
            updated_at: updatedAt,
            card: { num, board: "main", task_ref: `#${num}`, question: "Which one?", ...card },
            ...over,
        });
        const openTasks = () => {
            const view = render(() => <SummaryStatus {...base} tasks={() => 2} />);
            fireEvent.click(part(view.container, "tasks")!);
            return screen.getByRole("dialog", { name: "Tasks" });
        };
        const rowsOf = (dialog: HTMLElement) => [...dialog.querySelectorAll("li[data-row] button")] as HTMLElement[];

        it("lists the tasks that need the person, longest wait first, and a click anywhere on a row opens its card", () => {
            need.tasks = [needTask(7, Date.now() - 60_000), needTask(3, Date.now() - 600_000, { state: "failed", attempts: 2 })];
            const dialog = openTasks();
            const rows = rowsOf(dialog);
            expect(rows.map((r) => r.querySelector(".attention-list-name")?.textContent)).toEqual(["#3 Made-up task 3", "#7 Made-up task 7"]);
            expect(rows[0].getAttribute("title")).toContain("#3 Made-up task 3");
            expect(rows[1].textContent).toContain("Which one?");
            expect(within(dialog).queryByText("2 tasks need you")).toBeNull();
            // The panel is "Tasks"; its list is headed by what the rows are.
            expect(dialog.querySelector(".attention-list-section-title")?.textContent).toBe("Need you");
            fireEvent.click(rows[1].querySelector(".attention-list-why")!);
            expect(openTask).toHaveBeenCalledWith({ number: 7 });
            expect(screen.queryByRole("dialog")).toBeNull();
        });

        it("names the board of a task that is not on the default one", () => {
            need.tasks = [needTask(1, Date.now(), {}, { board: "work", task_ref: "work#1" })];
            const rows = rowsOf(openTasks());
            expect(rows[0].textContent).toContain("work#1 Made-up task 1");
            fireEvent.click(rows[0]);
            expect(openTask).toHaveBeenCalledWith({ number: 1, board: "work" });
        });

        it("keeps a way to the whole Kanban under the list", () => {
            need.tasks = [needTask(7, Date.now())];
            const dialog = openTasks();
            fireEvent.click(within(dialog).getByRole("button", { name: "Open the Kanban" }));
            expect(open).toHaveBeenCalledWith("kanban");
        });

        it("shows an account episode as one row of its own, which goes to Fleet", () => {
            need.tasks = [];
            need.episodes = [{ account_id: "a1", account_label: "Work", state: "signed_out", resets_at_ms: null, since_ms: Date.now() - 1_000, agent_ids: [], block_ids: [], tasks: [{ task_ref: "#4" }, { task_ref: "#9" }] }];
            const rows = rowsOf(openTasks());
            expect(rows.map((r) => r.textContent)).toEqual([expect.stringContaining("Account Workneeds you to sign in again · holding #4, #9")]);
            fireEvent.click(rows[0]);
            expect(open).toHaveBeenCalledWith("swarm");
        });

        it("keeps the one row that opens the Kanban while srv sends no tasks (older, failed or not answered)", () => {
            need.tasks = null;
            const dialog = openTasks();
            expect(within(dialog).getByText("2 tasks need you")).toBeTruthy();
            expect(rowsOf(dialog)).toEqual([]);
        });

        it("says a Vault use that goes ahead on silence, with its countdown", () => {
            const { container } = render(() => <SummaryStatus {...base} uses={() => [use("u1", { goes_ahead: true, deadline_ms: Date.now() + 12_000 })]} />);
            fireEvent.click(part(container, "vault")!);
            expect(screen.getByText(/goes ahead in 0:1[12] unless you deny/)).toBeTruthy();
        });

        it("gives a request with no pane a row, with the place it is answered", () => {
            const apps: WaitingApp[] = [{ key: "w1", kind: "widget", what: "asks to install a widget", since: Date.now() - 5_000 }];
            const { container } = render(() => <SummaryStatus {...base} apps={() => apps} />);
            expect(part(container, "asks")?.textContent).toBe("1");
            fireEvent.click(part(container, "asks")!);
            fireEvent.click(screen.getByRole("button", { name: "Answer AgentMux" }));
            expect(openSettingsAt).toHaveBeenCalledWith("widgets");
        });

        it("opens the Swarm from the agents panel, including when the count is zero", () => {
            const { container } = render(() => <SummaryStatus {...base} />);
            fireEvent.click(part(container, "agents")!);
            expect(screen.getByText("There are no agents.")).toBeTruthy();
            fireEvent.click(screen.getByRole("button", { name: "Open Fleet" }));
            expect(open).toHaveBeenCalledWith("swarm");
            expect(screen.queryByRole("dialog")).toBeNull();
        });

        it("toggles on a second click of the same part", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("b1")]} />);
            fireEvent.click(part(container, "asks")!);
            expect(screen.getByRole("dialog")).toBeTruthy();
            fireEvent.click(part(container, "asks")!);
            expect(screen.queryByRole("dialog")).toBeNull();
        });

        it("closes the list when a narrow bar hides the item", () => {
            // The popover's own positioning watches its anchor too: every observer is told.
            const notify: (() => void)[] = [];
            vi.stubGlobal(
                "ResizeObserver",
                class {
                    constructor(cb: () => void) {
                        notify.push(cb);
                    }
                    observe() {}
                    disconnect() {}
                }
            );
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("b1")]} />);
            fireEvent.click(part(container, "asks")!);
            expect(screen.getByRole("dialog")).toBeTruthy();
            // jsdom has no layout: an element with no boxes is one `display: none` took out of the bar.
            notify.forEach((cb) => cb());
            expect(screen.queryByRole("dialog")).toBeNull();
            vi.unstubAllGlobals();
        });

        it("closes for good when the last thing is answered, and the next one does not open it unasked", () => {
            const [items, setItems] = createSignal([item("b1")]);
            const { container } = render(() => <SummaryStatus {...base} items={items} />);
            fireEvent.click(part(container, "asks")!);
            expect(screen.getByRole("dialog")).toBeTruthy();
            setItems([]);
            expect(screen.queryByRole("dialog")).toBeNull();
            setItems([item("b2")]);
            expect(screen.queryByRole("dialog")).toBeNull();
            expect(part(container, "asks")?.getAttribute("aria-haspopup")).toBe("dialog");
        });
    });

    describe("a pane that waits on a Vault request", () => {
        it("is the Vault's row, not also an ask", () => {
            const { container } = render(() => (
                <SummaryStatus {...base} rows={() => [agent("a", "waiting_on_user")]} items={() => [item("a", { kinds: ["vault"] })]} uses={() => [use("u1", { block_id: "a" })]} />
            ));
            expect(part(container, "asks")).toBeNull();
            expect(part(container, "vault")?.textContent).toBe("1");
        });

        it("is still an ask when it waits on a question as well", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("a", { kinds: ["vault", "consent"] })]} />);
            expect(part(container, "asks")?.textContent).toBe("1");
        });
    });

    describe("the pulse on a new Vault request", () => {
        it("flashes the Vault part once when one arrives, not for those there already", () => {
            const [uses, setUses] = createSignal([use("u1")]);
            render(() => <SummaryStatus {...base} uses={uses} />);
            expect(motion.pulse).not.toHaveBeenCalled();
            setUses([use("u1"), use("u2")]);
            expect(motion.pulse).toHaveBeenCalledTimes(1);
            expect((motion.pulse.mock.calls[0][0] as HTMLElement).getAttribute("data-part")).toBe("vault");
            setUses([use("u2")]);
            expect(motion.pulse).toHaveBeenCalledTimes(1);
        });

        it("does not flash when the Animations setting is off", () => {
            motion.allowed = false;
            const [uses, setUses] = createSignal([use("u1")]);
            render(() => <SummaryStatus {...base} uses={uses} />);
            setUses([use("u1"), use("u2")]);
            expect(motion.pulse).not.toHaveBeenCalled();
        });
    });

    describe("the asks that already ended", () => {
        it("stays in the bar for them while nothing waits, as one quiet part with its count", () => {
            const { container } = render(() => <SummaryStatus {...base} ended={() => [gone("a"), gone("b")]} />);
            expect(container.querySelector(".status-summary")).not.toBeNull();
            const recent = part(container, "ended")!;
            expect(recent.textContent).toBe("2");
            expect(recent.getAttribute("data-tip")).toBe("2 asks ended in the last 2 minutes");
            expect(container.querySelector(".status-summary__badge"), "nothing waits, so no badge").toBeNull();
        });

        it("stays in the bar while an ask waits, and is not that ask", () => {
            const { container } = render(() => <SummaryStatus {...base} items={() => [item("q1")]} ended={() => [gone("a")]} />);
            expect(part(container, "ended")?.textContent).toBe("1");
            expect(part(container, "asks")?.textContent).toBe("1");
        });

        it("opens a list of them with nothing waiting: who, what, how it ended and how long it had waited, and no button", () => {
            const { container } = render(() => (
                <SummaryStatus {...base} ended={() => [gone("a"), gone("b", { name: "Clare", what: "asks you to confirm", how: "closed", since: Date.now() - 20_000, endedAt: Date.now() - 12_000 })]} />
            ));
            fireEvent.click(part(container, "ended")!);
            const list = screen.getByRole("dialog", { name: "Recently ended" });
            expect(within(list).queryByText("Nothing waits on you.")).toBeNull();
            expect(within(list).getAllByRole("heading").map((h) => h.textContent)).toEqual(["Recently ended"]);
            expect(within(list).getByText("answered after 1:12")).toBeTruthy();
            expect(within(list).getByText("closed unanswered after 0:08")).toBeTruthy();
            expect(within(list).getByText("Clare")).toBeTruthy();
            expect(within(list).queryByRole("button", { name: "Open Fleet" })).toBeNull();
            expect(within(list).queryAllByRole("button")).toHaveLength(0);
        });

        it("opens on its own while an ask waits, and the agents item opens the roster", () => {
            const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "working")]} items={() => [item("q1")]} ended={() => [gone("a")]} />);
            fireEvent.click(part(container, "ended")!);
            expect(screen.getByRole("dialog", { name: "Recently ended" })).toBeTruthy();
            fireEvent.click(part(container, "ended")!);
            fireEvent.click(part(container, "agents")!);
            const list = screen.getByRole("dialog", { name: "Agents" });
            expect(within(list).getByText("a")).toBeTruthy();
            expect(within(list).queryByText("Recently ended")).toBeNull();
        });

        it("goes when the last one leaves its two minutes, and closes the list with it", () => {
            const [ended, setEnded] = createSignal([gone("a")]);
            const { container } = render(() => <SummaryStatus {...base} ended={ended} />);
            fireEvent.click(part(container, "ended")!);
            expect(screen.getByRole("dialog")).toBeTruthy();
            setEnded([]);
            expect(screen.queryByRole("dialog")).toBeNull();
            expect(part(container, "ended")).toBeNull();
            expect(part(container, "agents")?.textContent).toBe("0");
        });

        it("opens the roster for an agent that merely runs", () => {
            const { container } = render(() => <SummaryStatus {...base} rows={() => [agent("a", "working")]} />);
            fireEvent.click(part(container, "agents")!);
            expect(open).not.toHaveBeenCalled();
            expect(screen.getByRole("dialog", { name: "Agents" })).toBeTruthy();
        });
    });

    it("keeps the Vault panel's count to the operator, and leaves an ask's count visible", () => {
        const { container } = render(() => <SummaryStatus {...base} items={() => [item("q1")]} uses={() => [use("u1")]} />);
        fireEvent.click(part(container, "vault")!);
        const vaultCount = screen.getByRole("dialog", { name: "Vault" }).querySelector(".attention-list-count") as HTMLElement;
        expect(vaultCount.textContent).toBe("1");
        expect(vaultCount.hasAttribute("data-operator-only")).toBe(true);
        fireEvent.click(part(container, "vault")!);
        fireEvent.click(part(container, "asks")!);
        const askCount = screen.getByRole("dialog", { name: "Asks" }).querySelector(".attention-list-count") as HTMLElement;
        expect(askCount.textContent).toBe("1");
        expect(askCount.hasAttribute("data-operator-only")).toBe(false);
    });
});
