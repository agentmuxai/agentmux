// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Run: the person's own press, to one named agent that is free, and only once. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    rows: [] as { agent_id: string; name: string; state: string; block_id?: string }[],
    defs: vi.fn(),
    input: vi.fn(),
    now: 0,
}));
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rows: () => h.rows }) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAgentDefinitionsCommand: h.defs, AgentInputCommand: h.input } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { factoryCanRun, factoryRunBrief, FactoryRunPanel } from "./factory-run";
import { MAKE_GUARD_MS, type FactoryTemplateOption } from "./factory-templates";

const TEMPLATE = { id: "docs", name: "Docs", preview: false, staffing: [{ seat: "writer" }, { seat: "editor" }] } as unknown as FactoryTemplateOption;

const agent = (id: string, state = "idle", block: string | undefined = `blk-${id}`) => ({ agent_id: id, name: id, state, block_id: block });

beforeEach(() => {
    h.now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => h.now);
    h.defs.mockResolvedValue([{ id: "lead", seat: { role: "leader" } }, { id: "worker", seat: { role: "worker" } }]);
    h.input.mockResolvedValue(undefined);
});

afterEach(() => {
    cleanup();
    h.defs.mockReset();
    h.input.mockReset();
    vi.restoreAllMocks();
});

function panel(onSent = vi.fn()) {
    const view = render(() => <FactoryRunPanel slug="guides" boardName="Guides" template={TEMPLATE} onSent={onSent} onClose={() => undefined} />);
    const run = () =>
        Array.from(view.container.querySelectorAll("button"))
            .find((el) => el.textContent?.trim() === "▶ Run")
            ?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    return { view, run, onSent };
}

describe("Run", () => {
    it("asks in fixed words carrying only the template id and the board", () => {
        const brief = factoryRunBrief("docs", "guides");
        expect(brief).toContain("board guides, made from the template docs");
        expect(brief).toContain("Agents create");
        expect(brief).not.toContain("staff: create");
    });

    it("is offered only where there is a seat to staff", () => {
        expect(factoryCanRun(TEMPLATE)).toBe(true);
        expect(factoryCanRun({ ...TEMPLATE, preview: true })).toBe(false);
        expect(factoryCanRun({ ...TEMPLATE, staffing: [] })).toBe(false);
        expect(factoryCanRun(undefined)).toBe(false);
    });

    it("marks the panel that holds Run as the person's own, so an agent's UI tool cannot press it", () => {
        h.rows = [agent("lead")];
        const { view } = panel();
        const button = Array.from(view.container.querySelectorAll("button")).find((el) => el.textContent?.trim() === "▶ Run");
        expect(button?.closest("[data-operator-only]")?.classList.contains("factory-run")).toBe(true);
    });

    it("preselects the free lead, says what is asked, and sends once however fast Run is pressed", async () => {
        h.rows = [agent("worker"), agent("lead")];
        const { view, run, onSent } = panel();
        await vi.waitFor(() => expect(view.container.textContent).toContain("lead is asked to make an agent for each empty seat (writer, editor)"));
        expect(view.container.textContent).toContain("quota");
        expect(h.input).not.toHaveBeenCalled();
        h.now += MAKE_GUARD_MS;
        run();
        run();
        await vi.waitFor(() => expect(onSent).toHaveBeenCalledWith("lead"));
        expect(h.input).toHaveBeenCalledTimes(1);
        expect(h.input.mock.calls[0][1]).toEqual({ blockid: "blk-lead", message: factoryRunBrief("docs", "guides") });
    });

    it("preselects the foreman over a leader, being the agent the person works with", async () => {
        h.defs.mockResolvedValue([{ id: "lead", seat: { role: "leader" } }, { id: "boss", seat: { role: "foreman" } }]);
        h.rows = [agent("lead"), agent("boss")];
        const { view } = panel();
        await vi.waitFor(() => expect(view.container.textContent).toContain("boss is asked to make an agent for each empty seat"));
    });

    it("never takes the first agent by itself, nor one that is busy or has no pane", async () => {
        h.rows = [agent("worker"), agent("lead", "working"), agent("parked", "idle", "")];
        const { view, run } = panel();
        await vi.waitFor(() => expect(h.defs).toHaveBeenCalled());
        expect(view.container.textContent).not.toContain("parked");
        h.now += MAKE_GUARD_MS;
        run();
        await vi.waitFor(() => expect(view.container.textContent).toContain("Choose an agent first."));
        expect(h.input).not.toHaveBeenCalled();
    });

    it("says when no agent is free, and sends nothing", async () => {
        h.rows = [agent("lead", "working")];
        const { view, run } = panel();
        expect(view.container.textContent).toContain("No open agent is free right now");
        h.now += MAKE_GUARD_MS;
        run();
        expect(h.input).not.toHaveBeenCalled();
    });
});
