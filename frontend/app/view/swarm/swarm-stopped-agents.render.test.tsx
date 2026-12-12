// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StoppedAgents } from "./swarm-stopped-agents";

afterEach(cleanup);

// What `listagents` answers; the rows read their seats from it, not from a pane's meta.
const listed = vi.hoisted(() => ({ defs: [] as any[], push: null as null | ((defs: any[]) => void) }));
vi.mock("@/app/view/agent/use-agent-list", () => ({
    watchAgentList: (onList: (defs: any[]) => void) => {
        listed.push = onList;
        onList(listed.defs);
        return () => {
            listed.push = null;
        };
    },
}));

const agent = (id: string, state: AgentRuntime["state"] = "stopped"): AgentRuntime => ({
    agent_id: id,
    state,
    desired: "stopped",
    name: `Agent ${id}`,
    provider: "claude",
    icon: "",
    runtime: "host",
});

describe("StoppedAgents", () => {
    it("shows a stopped agent's seat badge, from the agent list, and follows a change of seat", () => {
        listed.defs = [{ id: "a", name: "Agent a", is_seeded: false, seat: { role: "leader" } }];
        const { container } = render(() => <StoppedAgents agents={() => [agent("a"), agent("b")]} hasLive={() => false} onOpen={() => {}} onStart={() => {}} />);
        const rows = container.querySelectorAll(".swarm-stopped__row");
        expect(rows[0].querySelector(".swarm-seat-badge")?.textContent).toMatch(/leader/i);
        expect(rows[1].querySelector(".swarm-seat-badge"), "an agent with no seat shows none").toBeNull();
        listed.push!([{ id: "b", name: "Agent b", is_seeded: false, seat: { role: "worker" } }]);
        const after = container.querySelectorAll(".swarm-stopped__row");
        expect(after[0].querySelector(".swarm-seat-badge")).toBeNull();
        expect(after[1].querySelector(".swarm-seat-badge")?.textContent).toMatch(/worker/i);
        listed.defs = [];
    });

    it("shows nothing when no agent is stopped", () => {
        const { container } = render(() => <StoppedAgents agents={() => []} hasLive={() => true} onOpen={() => {}} onStart={() => {}} />);
        expect(container.querySelector(".swarm-stopped")).toBeNull();
    });

    it("is open when the stopped agents are all there is, and says each one's state", () => {
        const { container } = render(() => (
            <StoppedAgents agents={() => [agent("a"), agent("b", "error")]} hasLive={() => false} onOpen={() => {}} onStart={() => {}} />
        ));
        expect(container.querySelectorAll(".swarm-stopped__row").length).toBe(2);
        expect(container.querySelector(".swarm-stopped__count")!.textContent).toBe("2");
        expect(container.querySelector(".agent-runtime-chip--error")!.textContent).toBe("error");
    });

    it("starts folded under live agents, unfolds from its heading, and folds again", () => {
        const { container } = render(() => (
            <StoppedAgents agents={() => [agent("a")]} hasLive={() => true} onOpen={() => {}} onStart={() => {}} />
        ));
        expect(container.querySelectorAll(".swarm-stopped__row").length).toBe(0);
        const heading = container.querySelector(".swarm-stopped__heading")!;
        expect(heading.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(heading);
        expect(container.querySelectorAll(".swarm-stopped__row").length).toBe(1);
        fireEvent.click(heading);
        expect(container.querySelectorAll(".swarm-stopped__row").length).toBe(0);
    });

    it("opens the agent whose Open was pressed", () => {
        const onOpen = vi.fn();
        const { getByRole } = render(() => (
            <StoppedAgents agents={() => [agent("a"), agent("b")]} hasLive={() => false} onOpen={onOpen} onStart={() => {}} />
        ));
        fireEvent.click(getByRole("button", { name: "Open Agent b" }));
        expect(onOpen).toHaveBeenCalledTimes(1);
        expect(onOpen.mock.calls[0][0].agent_id).toBe("b");
    });

    it("opens the agent when its row is clicked or Enter is pressed on it, but a press on Start is only Start", async () => {
        const onOpen = vi.fn();
        const onStart = vi.fn();
        const { container, getByRole } = render(() => (
            <StoppedAgents agents={() => [agent("a")]} hasLive={() => false} onOpen={onOpen} onStart={onStart} />
        ));
        const row = container.querySelector<HTMLElement>(".swarm-stopped__row")!;
        expect(container.querySelector<HTMLElement>(".swarm-stopped__name")!.dataset.hoverTip).toContain("click to open");
        fireEvent.click(container.querySelector(".swarm-stopped__name")!);
        expect(onOpen).toHaveBeenCalledTimes(1);
        fireEvent.click(container.querySelector(".swarm-stopped__name")!);
        expect(onOpen, "a second press while the first is out waits").toHaveBeenCalledTimes(1);
        await vi.waitFor(() => expect(row.querySelector("button:disabled")).toBeNull());
        fireEvent.keyDown(row, { key: "Enter" });
        expect(onOpen).toHaveBeenCalledTimes(2);
        await vi.waitFor(() => expect(row.querySelector("button:disabled")).toBeNull());
        fireEvent.click(getByRole("button", { name: "Start Agent a" }));
        expect(onStart).toHaveBeenCalledTimes(1);
        expect(onOpen).toHaveBeenCalledTimes(2);
    });

    it("says why srv refused an Open, under that row, and clears it on the next press", async () => {
        const onOpen = vi
            .fn<(a: AgentRuntime) => Promise<string | undefined>>()
            .mockResolvedValueOnce("AGENT_LIVE_ELSEWHERE: it runs in another AgentMux")
            .mockResolvedValueOnce(undefined);
        const { getByRole, container, findByRole } = render(() => (
            <StoppedAgents agents={() => [agent("a"), agent("b")]} hasLive={() => false} onOpen={onOpen} onStart={() => {}} />
        ));
        fireEvent.click(getByRole("button", { name: "Open Agent b" }));
        const alert = await findByRole("alert");
        expect(alert.textContent).toContain("AGENT_LIVE_ELSEWHERE");
        expect(container.querySelectorAll('[role="alert"]').length).toBe(1);
        fireEvent.click(getByRole("button", { name: "Open Agent b" }));
        await vi.waitFor(() => expect(container.querySelector('[role="alert"]')).toBeNull());
    });

    it("starts the agent whose Start was pressed, and holds both buttons until srv answers", async () => {
        let answer: (why: string | undefined) => void = () => {};
        const onStart = vi.fn((_agent: AgentRuntime) => new Promise<string | undefined>((resolve) => (answer = resolve)));
        const onOpen = vi.fn();
        const { getByRole } = render(() => (
            <StoppedAgents agents={() => [agent("a"), agent("b")]} hasLive={() => false} onOpen={onOpen} onStart={onStart} />
        ));
        fireEvent.click(getByRole("button", { name: "Start Agent b" }));
        expect(onStart).toHaveBeenCalledTimes(1);
        expect(onStart.mock.calls[0][0].agent_id).toBe("b");
        const starting = getByRole("button", { name: "Start Agent b" }) as HTMLButtonElement;
        expect(starting.textContent).toBe("Starting…");
        expect(starting.disabled).toBe(true);
        expect((getByRole("button", { name: "Open Agent b" }) as HTMLButtonElement).disabled).toBe(true);
        fireEvent.click(starting);
        expect(onStart).toHaveBeenCalledTimes(1);
        // The other agent's row is not held.
        expect((getByRole("button", { name: "Start Agent a" }) as HTMLButtonElement).disabled).toBe(false);
        answer(undefined);
        await vi.waitFor(() => expect(getByRole("button", { name: "Start Agent b" }).textContent).toBe("Start"));
        expect(onOpen).not.toHaveBeenCalled();
    });

    it("says why srv refused a Start, under that row", async () => {
        const onStart = vi
            .fn<(a: AgentRuntime) => Promise<string | undefined>>()
            .mockResolvedValue("a terminal-tier agent can't run without a pane");
        const { getByRole, findByRole } = render(() => (
            <StoppedAgents agents={() => [agent("a")]} hasLive={() => false} onOpen={() => {}} onStart={onStart} />
        ));
        fireEvent.click(getByRole("button", { name: "Start Agent a" }));
        expect((await findByRole("alert")).textContent).toContain("terminal-tier");
    });
    it("lists an agent that runs with no pane in its own group, always open, with Open and no Start", () => {
        const onOpen = vi.fn();
        const { container, getByRole, queryByRole } = render(() => (
            <StoppedAgents
                agents={() => [agent("run", "working"), agent("stop")]}
                hasLive={() => true}
                onOpen={onOpen}
                onStart={() => {}}
            />
        ));
        const group = container.querySelector(".swarm-nopane")!;
        expect(group.querySelector(".swarm-nopane__heading")!.textContent).toContain("Running with no pane");
        expect(group.querySelectorAll(".swarm-stopped__row").length).toBe(1);
        expect(group.querySelector(".agent-runtime-chip")!.textContent).toBe("working");
        expect(queryByRole("button", { name: "Start Agent run" })).toBeNull();
        fireEvent.click(getByRole("button", { name: "Open Agent run" }));
        expect(onOpen.mock.calls[0][0].agent_id).toBe("run");
        // The stopped one stays folded under the live agents, in its own group.
        expect(container.querySelectorAll('[aria-label="Stopped agents"] .swarm-stopped__row').length).toBe(0);
    });
    it("keeps a limited or signed-out agent in the running group: it is not stopped", () => {
        const { container } = render(() => (
            <StoppedAgents
                agents={() => [agent("lim", "limited"), agent("out", "signed_out"), agent("err", "error")]}
                hasLive={() => true}
                onOpen={() => {}}
                onStart={() => {}}
            />
        ));
        expect(container.querySelectorAll(".swarm-nopane .swarm-stopped__row").length).toBe(2);
        expect(container.querySelectorAll('[aria-label="Stopped agents"] .swarm-stopped__count')[0].textContent).toBe("1");
    });

    it("offers an agent on a removed harness a move and a delete, and says why it was refused without the code", async () => {
        const gone: AgentRuntime = { ...agent("k"), provider: "kimi" };
        const why = "INVALID_PROVIDER: Kimi is no longer available in AgentMux: it was removed in this version. Change this agent to another harness, or delete it.";
        const { container, getByRole, getByTestId, queryByTestId } = render(() => (
            <StoppedAgents agents={() => [agent("a"), gone]} hasLive={() => false} onOpen={async () => why} onStart={() => {}} />
        ));
        expect(container.querySelectorAll("[data-testid=removed-harness-actions]").length, "only the removed harness's agent").toBe(1);
        fireEvent.click(getByRole("button", { name: "Open Agent k" }));
        await vi.waitFor(() => expect(container.querySelector(".swarm-stopped__error")).toBeTruthy());
        expect(container.querySelector(".swarm-stopped__error")!.textContent).toBe(why.replace("INVALID_PROVIDER: ", ""));
        expect(getByTestId("removed-harness-move")).toBeTruthy();
        expect(getByTestId("removed-harness-delete")).toBeTruthy();
        expect(queryByTestId("removed-harness-confirm")).toBeNull();
    });
});
