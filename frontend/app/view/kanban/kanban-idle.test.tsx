// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Kanban costs when nothing is happening: an open pane on a large board ticks its ages and polls srv, and
 * neither may redraw what did not change. The real section, board and cards run over a stand-in srv that answers as
 * srv does: a delta always carries the newest row again, because its stamp is that row's time. Updates are counted,
 * never timed.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    answer: (_req: { since?: number }) => null as any,
    reads: 0,
    counts: 0,
    /** Age tooltips made, and pictures fetched. */
    tips: 0,
    pictures: 0,
    widths: [] as ((width: number) => void)[],
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        KanbanListCommand: async (_c: unknown, req: { since?: number; epics_only?: boolean }) => {
            // The epics are read beside the board; only the board's reads are counted here.
            if (req.epics_only) return {};
            h.reads++;
            return h.answer(req);
        },
        // As srv answers: the same counts again, at a new `now`.
        KanbanStageCountsCommand: async () => {
            h.counts++;
            return { board: "main", now: Date.now(), stages: [{ stage: "progress", count: 100, held: 0, oldest_updated_at: 1 }] };
        },
        IdentityAccountAvailabilityCommand: async () => ({ episodes: [] }),
        ListAgentDefinitionsCommand: async () => [],
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/element/local-media", async (orig) => ({
    ...(await orig<typeof import("@/app/element/local-media")>()),
    fetchMediaBlob: async () => {
        h.pictures++;
        return new Blob(["x"], { type: "image/png" });
    },
}));
vi.mock("./kanban-age", async (orig) => {
    const actual = await orig<typeof import("./kanban-age")>();
    return {
        ...actual,
        cardAgeTip: (updatedAt: number, now: number) => {
            h.tips++;
            return actual.cardAgeTip(updatedAt, now);
        },
    };
});

import { __resetStreamSchedulerForTests } from "@/app/view/agent/stream-scheduler";
import { TYPING_PAUSE_MS } from "@/app/view/agent/typing-pace";

import { resetBoardFollowing } from "./kanban-follow";
import { KanbanSection } from "./kanban-section";
import { sameCounts } from "./kanban-section-state";

const START = new Date("2026-06-15T12:00:00Z").getTime();
const DAY = 86_400_000;
const AGENTS = Array.from({ length: 12 }, (_, i) => `agent-${i}`);

function agent(name: string, state = "working") {
    return { name, display: name, uid: `uid-${name}`, block_id: `blk-${name}`, state, color: "#3366cc", quiet_since_ms: null };
}

/** One row as srv sends it: the states a busy board holds, with the extras a card can carry. */
function row(n: number) {
    const state = ["open", "open", "claimed", "review", "done", "blocked"][n % 6];
    const who = AGENTS[n % AGENTS.length];
    const held = state === "claimed" || state === "review" || state === "blocked";
    // Ages in the middle of a day, so no card's text changes within the test; the last one is the newest.
    const at = START - 3 * DAY - DAY / 2 + n;
    return {
        id: `w${n}`,
        v: `v${n}`,
        title: `task ${n}`,
        payload: "",
        kind: "",
        target_agent: state === "open" && n % 12 !== 0 ? who : "",
        target_agent_uid: state === "open" && n % 12 !== 0 ? `uid-${who}` : "",
        priority: 0,
        state,
        claimed_by: held ? who : "",
        claimed_by_uid: held ? `uid-${who}` : "",
        attempts: 0,
        max_attempts: 3,
        created_by: "operator",
        created_at: at,
        updated_at: at,
        result: "",
        holder: held ? agent(who) : null,
        holder_unavailable: null,
        claimed_by_name: held ? who : null,
        target_agent_name: null,
        card: {
            num: n,
            repo: "agentmuxai/agentmux",
            branch: "",
            pr_url: state === "review" ? `https://github.com/agentmuxai/agentmux/pull/${n}` : "",
            review_required: false,
            checklist: [],
            question: "",
            note: "",
            requested_by: "",
            requested_by_kind: "",
            request_text: "",
            filed_by: "",
            updated_at: at,
            media:
                n % 7 === 0
                    ? { count: 1, ui_change: true, first: [{ id: n, kind: "image", path: `/m/${n}.png`, thumb: "", mime: "image/png" }] }
                    : undefined,
        },
    };
}

/** A stand-in srv: the whole board first, then deltas with the newest row again. */
function srv(count: number) {
    const rows = Array.from({ length: count }, (_, i) => row(i + 1));
    let agents = AGENTS.map((a) => agent(a));
    const state = {
        rows,
        setAgents: (next: ReturnType<typeof agent>[]) => (agents = next),
        agents: () => agents,
    };
    h.answer = (req) => {
        const stamp = Math.max(...state.rows.map((r) => r.updated_at));
        const delta = !!req.since;
        const sent = delta ? state.rows.filter((r) => r.updated_at >= (req.since as number)) : state.rows;
        // Through JSON, as over the wire: every answer is made of new objects.
        return JSON.parse(
            JSON.stringify({
                tasks: sent,
                agents,
                agent_colors: { "uid-gone": "#aa3300" },
                names: {},
                stamp,
                now: Date.now(),
                boards: [{ id: "b1", slug: "main", name: "Main", default: true, archived: false, tier: "local", history: [] }],
                board: "all",
                default_board: "main",
                partial: delta,
                page: null,
                finished_more: delta ? null : false,
                task_total: delta ? state.rows.length : null,
                task_limit: delta ? 500 * 2 : null,
            })
        );
    };
    return state;
}

const flush = () => vi.advanceTimersByTimeAsync(1_000);

/** Every change to the page under `el` from now on, as "what on which element". */
function watch(el: Element) {
    const seen: string[] = [];
    const note = (records: MutationRecord[]) => {
        for (const r of records) {
            const target = r.target instanceof Element ? r.target : r.target.parentElement;
            seen.push(`${r.type} ${r.attributeName ?? ""} ${target?.tagName}.${target?.getAttribute("class")}`);
        }
    };
    const observer = new MutationObserver(note);
    observer.observe(el, { subtree: true, childList: true, attributes: true, characterData: true });
    return () => {
        note(observer.takeRecords());
        return seen;
    };
}

async function mount(count = 600, change: (server: ReturnType<typeof srv>) => void = () => {}) {
    const server = srv(count);
    change(server);
    const view = render(() => <KanbanSection visible />);
    for (let i = 0; i < 5; i++) await flush();
    const cards = () => [...view.container.querySelectorAll<HTMLElement>(".kanban-card[data-task]")];
    return { server, view, cards };
}

/** The ids of the cards something was written into, from the changes `watch` saw. */
function watchCards(el: Element) {
    const ids = new Set<string>();
    const note = (records: MutationRecord[]) => {
        for (const r of records) {
            const target = r.target instanceof Element ? r.target : r.target.parentElement;
            const card = target?.closest(".kanban-card[data-task]");
            if (card) ids.add(card.getAttribute("data-task") as string);
        }
    };
    const observer = new MutationObserver(note);
    observer.observe(el, { subtree: true, childList: true, attributes: true, characterData: true });
    return () => {
        note(observer.takeRecords());
        return [...ids];
    };
}

/** The person types for `ms`, a key every 100 ms. */
async function typeFor(ms: number) {
    for (let at = 0; at < ms; at += 100) {
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
        await vi.advanceTimersByTimeAsync(100);
    }
}

beforeEach(() => {
    vi.useFakeTimers({
        now: START,
        toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date", "performance", "requestAnimationFrame", "cancelAnimationFrame"],
    });
    URL.createObjectURL = vi.fn(() => "blob:thumb");
    URL.revokeObjectURL = vi.fn();
    vi.stubGlobal(
        "ResizeObserver",
        class {
            constructor(callback: (entries: { target: Element; contentRect: { width: number } }[]) => void) {
                h.widths.push((width) => callback([{ target: document.body, contentRect: { width } }]));
            }
            observe() {}
            unobserve() {}
            disconnect() {}
        }
    );
    h.reads = h.tips = h.pictures = h.counts = 0;
    h.widths = [];
    __resetStreamSchedulerForTests();
});

afterEach(() => {
    cleanup();
    resetBoardFollowing();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});

const nothing = { count: 0, first: [] as string[] };
const summary = (seen: string[]) => ({ count: seen.length, first: [...new Set(seen)].slice(0, 40) });

describe("an open Kanban on a board of 600 cards", () => {
    it("updates nothing when the clock ticks and no age text changes", async () => {
        const { view, cards } = await mount();
        expect(cards().length).toBeGreaterThan(100);
        const changes = watch(view.container);
        const [reads, tips] = [h.reads, h.tips];
        await vi.advanceTimersByTimeAsync(6_000); // the 10 s tick, before the first poll
        expect(h.reads).toBe(reads);
        expect(h.tips).toBe(tips);
        expect(summary(changes())).toEqual(nothing);
    });

    it("updates nothing when a poll finds the board as it was", async () => {
        const { view } = await mount();
        const changes = watch(view.container);
        const [reads, tips, pictures] = [h.reads, h.tips, h.pictures];
        await vi.advanceTimersByTimeAsync(11_000);
        expect(h.reads).toBeGreaterThan(reads);
        expect([h.tips, h.pictures]).toEqual([tips, pictures]);
        expect(summary(changes())).toEqual(nothing);
    });

    it("takes new counts for anything but the time they were made at", () => {
        const counts = { board: "main", now: 1, stages: [], gates: [], graph: undefined };
        expect(sameCounts(counts, { ...counts, now: 2 })).toBe(true);
        expect(sameCounts(counts, { ...counts, gates: [{ gate: "review" } as never] })).toBe(false);
        expect(sameCounts(counts, { ...counts, graph: { nodes: [] } as never })).toBe(false);
    });

    it("updates only the changed card when one task changed, and keeps its picture", async () => {
        const { server, view } = await mount();
        const changed = watchCards(view.container);
        const pictures = h.pictures;
        const task = server.rows[559]; // #560: in progress, among the newest, with a picture
        expect(view.container.querySelector(`[data-task="w560"] img`)).not.toBeNull();
        Object.assign(task, { title: "renamed", v: "v560b", updated_at: Date.now() });
        await vi.advanceTimersByTimeAsync(11_000);
        expect(view.container.querySelector(`[data-task="w560"]`)?.textContent).toContain("renamed");
        expect(changed()).toEqual(["w560"]);
        expect(h.pictures).toBe(pictures);
    });

    it("updates only one agent's cards when that agent's state changes", async () => {
        const { server, view } = await mount();
        const changed = watchCards(view.container);
        server.setAgents(server.agents().map((a) => (a.name === "agent-2" ? { ...a, state: "idle" } : a)));
        await vi.advanceTimersByTimeAsync(11_000);
        const theirs = server.rows.filter((r) => r.claimed_by === "agent-2" || r.target_agent === "agent-2").map((r) => r.id);
        const seen = changed();
        expect(seen.length).toBeGreaterThan(0);
        expect(seen.filter((id) => !theirs.includes(id))).toEqual([]);
    });

    it("draws no card for a folded section, and only the cards near the view of a long one", async () => {
        const { view, cards } = await mount();
        expect(cards().length).toBeLessThan(300);
        for (const list of view.container.querySelectorAll(".kanban-window")) {
            expect(list.querySelectorAll(".kanban-card").length).toBeLessThan(25);
        }
        // Narrow: Merged starts folded, to its head.
        for (const resize of h.widths) resize(500);
        await flush();
        const merged = () => view.container.querySelector<HTMLElement>(`section[data-stage-id="merged"]`) as HTMLElement;
        expect(merged().querySelectorAll(".kanban-card")).toHaveLength(0);
        merged().querySelector<HTMLElement>(".kanban-column__head")?.click();
        await flush();
        expect(merged().querySelectorAll(".kanban-card").length).toBeGreaterThan(0);
    });

    it("shows the card a link opens, though it is far down a windowed list", async () => {
        const server = srv(600);
        // The oldest task in progress: last in its list, and not drawn until something asks for it.
        const far = server.rows.find((r) => r.state === "claimed") as ReturnType<typeof row>;
        const view = render(() => <KanbanSection visible openRequest={far.id} onOpenHandled={() => {}} />);
        for (let i = 0; i < 5; i++) await flush();
        const card = view.container.querySelector(`.kanban-card[data-task="${far.id}"]`);
        expect(card).not.toBeNull();
    });

    it("counts again when a task goes, though the stamp stays", async () => {
        const { server, view } = await mount();
        const counts = h.counts;
        const refresh = view.getByRole("button", { name: /refresh/i });
        refresh.click();
        await flush();
        expect(h.counts).toBe(counts);
        server.rows.splice(0, 1);
        refresh.click();
        await flush();
        expect(h.counts).toBe(counts + 1);
    });

    it("holds the poll while the person types, and reads at their pause", async () => {
        await mount();
        await vi.advanceTimersByTimeAsync(9_800); // 14.8 s: the poll is due at 15 s
        const reads = h.reads;
        await typeFor(1_200);
        expect(h.reads).toBe(reads);
        await vi.advanceTimersByTimeAsync(TYPING_PAUSE_MS);
        expect(h.reads).toBe(reads + 1);
        // The held read took the 15 s turn: the 30 s one is not skipped for having run late.
        await vi.advanceTimersByTimeAsync(13_800);
        expect(h.reads).toBe(reads + 2);
    });

    it("builds no list again when a large board falls back under the line", async () => {
        const { server, view } = await mount(121);
        // In progress: a list of about 20, windowed only because the board is large. Its newest card heads it.
        const id = server.rows.filter((r) => r.state === "claimed").at(-1)?.id;
        const before = view.container.querySelector(`[data-task="${id}"]`);
        expect(before).not.toBeNull();
        server.rows.splice(0, 1); // 120 tasks
        view.getByRole("button", { name: /refresh/i }).click();
        await flush();
        expect(view.container.querySelector(`[data-task="${id}"]`)).toBe(before);
    });

    it("holds the tick while the person types", async () => {
        // #560 just moved, so it heads In progress and its age counts in seconds.
        const { view } = await mount(600, (server) => {
            Object.assign(server.rows[559], { updated_at: START - 5_000 });
        });
        const age = () => view.container.querySelector(`[data-task="w560"] .kanban-card__age`)?.textContent;
        await vi.advanceTimersByTimeAsync(4_800); // 9.8 s: the tick is due at 10 s
        const before = age();
        expect(before).toMatch(/^\d+s$/);
        await typeFor(1_200);
        expect(age()).toBe(before);
        await vi.advanceTimersByTimeAsync(TYPING_PAUSE_MS);
        expect(age()).not.toBe(before);
    });
});
