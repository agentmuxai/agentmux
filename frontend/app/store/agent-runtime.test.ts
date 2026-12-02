// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { createEffect, createRoot } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { createAgentRuntimeStore, runtimeCounts } from "./agent-runtime";

const row = (agent_id: string, state: AgentRuntime["state"], extra: Partial<AgentRuntime> = {}): AgentRuntime => ({
    agent_id,
    state,
    desired: state === "stopped" || state === "error" ? "stopped" : "running",
    name: agent_id,
    provider: "claude",
    icon: "",
    runtime: "host",
    ...extra,
});

function fakeDeps(initial: AgentRuntime[]) {
    let rows = initial;
    const handlers = new Map<string, (r: AgentRuntime) => void>();
    let agentsChanged: () => void = () => {};
    let tick: () => void = () => {};
    let ticking = false;
    const unsubscribed: string[] = [];
    const deps = {
        list: vi.fn(async () => rows),
        subscribe: vi.fn((id: string, h: (r: AgentRuntime) => void) => {
            handlers.set(id, h);
            return () => {
                handlers.delete(id);
                unsubscribed.push(id);
            };
        }),
        onAgentsChanged: vi.fn((h: () => void) => {
            agentsChanged = h;
            return () => {};
        }),
        every: vi.fn((_ms: number, t: () => void) => {
            tick = t;
            ticking = true;
            return () => {
                ticking = false;
            };
        }),
    };
    return {
        deps,
        handlers,
        unsubscribed,
        setRows: (next: AgentRuntime[]) => (rows = next),
        changeAgents: () => agentsChanged(),
        tick: () => tick(),
        isTicking: () => ticking,
    };
}

describe("the agent runtime store", () => {
    it("lists every agent and follows each one's changes", async () => {
        const f = fakeDeps([row("a", "stopped"), row("b", "idle")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            expect(store.rows().map((r) => r.agent_id)).toEqual(["a", "b"]);
            expect([...f.handlers.keys()]).toEqual(["a", "b"]);
            f.handlers.get("a")!(row("a", "working", { block_id: "blk" }));
            expect(store.rows().find((r) => r.agent_id === "a")).toMatchObject({ state: "working", block_id: "blk" });
            dispose();
        });
    });

    it("reads the list again when the agents change, following a new agent and dropping a deleted one", async () => {
        const f = fakeDeps([row("a", "stopped"), row("b", "stopped")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            f.setRows([row("b", "stopped"), row("c", "stopped")]);
            f.changeAgents();
            await store.load();
            expect(store.rows().map((r) => r.agent_id)).toEqual(["b", "c"]);
            expect(f.unsubscribed).toEqual(["a"]);
            expect(f.deps.subscribe).toHaveBeenCalledTimes(3);
            dispose();
        });
    });

    it("reads the list again on its interval, for an agent created or deleted with no agents:changed", async () => {
        const f = fakeDeps([row("a", "stopped")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            f.setRows([row("a", "stopped"), row("n", "stopped")]);
            f.tick();
            await store.load();
            expect(store.rows().map((r) => r.agent_id)).toEqual(["a", "n"]);
            store.dispose();
            expect(f.isTicking()).toBe(false);
            dispose();
        });
    });

    it("keeps what an event said while a read was out, which is newer than the list", async () => {
        const f = fakeDeps([row("a", "idle")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            // The next read answers with a snapshot taken before the agent stopped.
            let release: (rows: AgentRuntime[]) => void = () => {};
            f.deps.list.mockImplementationOnce(() => new Promise<AgentRuntime[]>((resolve) => (release = resolve)));
            const reading = store.load();
            f.handlers.get("a")!(row("a", "stopped"));
            release([row("a", "idle")]);
            await reading;
            expect(store.rows().find((r) => r.agent_id === "a")!.state).toBe("stopped");
            dispose();
        });
    });

    it("keeps what it has when the list fails, and stops following when disposed", async () => {
        const f = fakeDeps([row("a", "stopped")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            f.deps.list.mockRejectedValueOnce(new Error("older srv"));
            await store.load();
            expect(store.rows().map((r) => r.agent_id)).toEqual(["a"]);
            store.dispose();
            expect(f.unsubscribed).toEqual(["a"]);
            dispose();
        });
    });

    it("reads once more, not in parallel, for a change that arrives while it reads", async () => {
        const f = fakeDeps([row("a", "stopped")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            const first = store.load();
            const second = store.load();
            await Promise.all([first, second]);
            expect(f.deps.list).toHaveBeenCalledTimes(2);
            dispose();
        });
    });
});

describe("runtimeCounts", () => {
    it("counts the agents with a process (a limit or a sign-in holds one, it does not end it), and the ones waiting on the user among them", () => {
        const rows = [
            row("a", "stopped"),
            row("b", "error"),
            row("c", "limited"),
            row("d", "signed_out"),
            row("e", "starting"),
            row("f", "idle"),
            row("g", "working"),
            row("h", "waiting_on_user"),
            row("i", "waiting_on_user"),
        ];
        expect(runtimeCounts(rows)).toEqual({ running: 7, waiting: 2 });
        expect(runtimeCounts([])).toEqual({ running: 0, waiting: 0 });
    });
});

describe("what an event wakes", () => {
    const AGENTS = 25;
    const ids = Array.from({ length: AGENTS }, (_, i) => `a${i}`);
    const start = async (dispose: () => void) => {
        const f = fakeDeps(ids.map((id, i) => row(id, "idle", { block_id: `blk${i}` })));
        const store = createAgentRuntimeStore(f.deps);
        await store.load();
        return { f, store, dispose };
    };

    it("wakes the readers of the agent that changed, and no other agent's", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            const runs = new Map<string, number>();
            ids.forEach((id) =>
                createEffect(() => {
                    store.rowOf(id);
                    runs.set(id, (runs.get(id) ?? 0) + 1);
                })
            );
            await Promise.resolve();
            f.handlers.get("a3")!(row("a3", "working", { block_id: "blk3" }));
            await Promise.resolve();
            expect(runs.get("a3")).toBe(2);
            for (const id of ids.filter((x) => x !== "a3")) expect(runs.get(id), id).toBe(1);
            dispose();
        });
    });

    it("wakes nothing for an event that says what the row already says", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            let one = 0;
            let all = 0;
            createEffect(() => (store.rowOf("a1"), one++));
            createEffect(() => (store.rows(), all++));
            await Promise.resolve();
            f.handlers.get("a1")!(row("a1", "idle", { block_id: "blk1" }));
            await Promise.resolve();
            expect([one, all]).toEqual([1, 1]);
            dispose();
        });
    });

    it("wakes a pane when its agent is marked as moved, and not again for an event that says the same mark", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            const seen: (string | undefined)[] = [];
            createEffect(() => seen.push(store.rowOfBlock("blk4")?.handover?.to));
            await Promise.resolve();
            const moved = () => row("a4", "stopped", { block_id: "blk4", handover: { state: "moved", to: "charlie", at_ms: 5 } });
            f.handlers.get("a4")!(moved());
            await Promise.resolve();
            f.handlers.get("a4")!(moved());
            await Promise.resolve();
            expect(seen).toEqual([undefined, "charlie"]);
            f.handlers.get("a4")!(row("a4", "stopped", { block_id: "blk4" }));
            await Promise.resolve();
            expect(seen).toEqual([undefined, "charlie", undefined]);
            dispose();
        });
    });

    it("wakes the readers of the list once per event, and a pane's reader only for its own agent", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            let all = 0;
            let pane = 0;
            createEffect(() => (store.rows(), all++));
            createEffect(() => (store.rowOfBlock("blk7"), pane++));
            await Promise.resolve();
            f.handlers.get("a2")!(row("a2", "working", { block_id: "blk2" }));
            await Promise.resolve();
            expect([all, pane]).toEqual([2, 1]);
            f.handlers.get("a7")!(row("a7", "working", { block_id: "blk7" }));
            await Promise.resolve();
            expect([all, pane]).toEqual([3, 2]);
            dispose();
        });
    });

    it("moves a pane's reader to the agent now in that pane", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            const seen: (string | undefined)[] = [];
            createEffect(() => seen.push(store.rowOfBlock("blk-new")?.agent_id));
            await Promise.resolve();
            f.handlers.get("a4")!(row("a4", "idle", { block_id: "blk-new" }));
            await Promise.resolve();
            expect(seen).toEqual([undefined, "a4"]);
            dispose();
        });
    });

    it("says nothing for an agent the list does not have, then has it when the list does", async () => {
        const f = fakeDeps([row("a", "idle")]);
        await createRoot(async (dispose) => {
            const store = createAgentRuntimeStore(f.deps);
            await store.load();
            const seen: (string | undefined)[] = [];
            createEffect(() => seen.push(store.rowOf("later")?.state));
            await Promise.resolve();
            f.setRows([row("a", "idle"), row("later", "working")]);
            await store.load();
            await Promise.resolve();
            expect(seen).toEqual([undefined, "working"]);
            f.setRows([row("a", "idle")]);
            await store.load();
            await Promise.resolve();
            expect(seen).toEqual([undefined, "working", undefined]);
            dispose();
        });
    });

    // The frame budget (Loap-3), as what keeps it: 25 agents stream, with a reader on each (a row of My Agents, a Swarm
    // card), the status bar's and a pane's. An event for one agent wakes that agent's readers and the list's, once each, and
    // no other agent's: the count of reader runs does not grow with the number of agents. A wall-clock budget is not a test
    // on a shared runner, so the time is only logged, with one generous bound that catches a copy of the whole Map per event.
    it("wakes, for each event of 25 agents streaming, that agent's readers and the list's once, and no other agent's", async () => {
        await createRoot(async (dispose) => {
            const { f, store } = await start(dispose);
            const rowRuns = new Map<string, number>();
            const paneRuns = new Map<string, number>();
            let listRuns = 0;
            ids.forEach((id, i) => {
                createEffect(() => (store.rowOf(id), rowRuns.set(id, (rowRuns.get(id) ?? 0) + 1)));
                createEffect(() => (store.rowOfBlock(`blk${i}`), paneRuns.set(id, (paneRuns.get(id) ?? 0) + 1)));
            });
            createEffect(() => (runtimeCounts(store.rows()), listRuns++));
            await Promise.resolve();
            const states: AgentRuntime["state"][] = ["working", "idle", "waiting_on_user", "working"];
            const ROUNDS = 40;
            const started = performance.now();
            for (let round = 0; round < ROUNDS; round++) {
                ids.forEach((id, i) => {
                    f.handlers.get(id)!(row(id, states[(round + i) % states.length], { block_id: `blk${i}`, detail: `step ${round}` }));
                });
            }
            const elapsed = performance.now() - started;
            console.info(`[agent-runtime] ${ROUNDS * AGENTS} events for ${AGENTS} agents: ${elapsed.toFixed(1)} ms`);
            // Each agent's readers ran once at the start and once for each of its own ROUNDS events: no other agent's event woke them.
            for (const id of ids) {
                expect(rowRuns.get(id), `${id}'s row reader`).toBe(1 + ROUNDS);
                expect(paneRuns.get(id), `${id}'s pane reader`).toBe(1 + ROUNDS);
            }
            // The list's reader ran once for each event, never more: an event is not copied for each reader.
            expect(listRuns).toBe(1 + ROUNDS * AGENTS);
            // Far above what 1000 events cost; a copy of the whole Map for every reader of every event is not under it.
            expect(elapsed).toBeLessThan(5000);
            dispose();
        });
    });
});
