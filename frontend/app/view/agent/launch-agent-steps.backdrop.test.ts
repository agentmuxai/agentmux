// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The backdrop a launch gives the pane: the agent's own, else one that follows the border; a pane of the same
// agent launched again keeps what it has; templates and terminals get none.
import { beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ SetAgentContentCommand: vi.fn(() => Promise.resolve()) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/identity/identity-model", () => ({ refreshAccountCache: vi.fn() }));
vi.mock("@/util/logger", () => ({ Logger: { warn: vi.fn(), error: vi.fn(), info: vi.fn() } }));

import { PALETTE } from "@/app/theme/palette";
import { launchAgentBackdrop } from "./launch-agent-steps";

const teal = PALETTE.find((s) => s.id === "teal")!.hex;
const hue = (id: string) => ({ kind: "builtin" as const, id, polarity: "follow" as const, version: 1 });
const agent = (extra: Record<string, unknown> = {}) => ({ id: "agent-1", is_seeded: 0, ...extra }) as never;
const saved = () => rpc.SetAgentContentCommand.mock.calls;

beforeEach(() => rpc.SetAgentContentCommand.mockClear());

describe("the backdrop a launch gives the pane", () => {
    it("is the border's hue for an agent with none saved, and saves nothing", () => {
        // Saving it here would be a content write, which rewrites the agent's shared definition from this data folder.
        expect(launchAgentBackdrop(agent(), {}, teal, undefined)).toEqual(hue("teal"));
        expect(saved()).toEqual([]);
    });

    it("is none for an agent the person gave none, in a new pane too", () => {
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "none" }, teal, undefined)).toBeNull();
        expect(saved()).toEqual([]);
    });

    it("is the agent's saved pick", () => {
        const pick = JSON.stringify(hue("rose"));
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": pick }, teal, { view: "agent" })).toEqual(hue("rose"));
    });

    it("leaves a pane of the same agent as it is", () => {
        const meta = { view: "agent", agentId: "agent-1", controller: "subprocess", backdrop: hue("amber") };
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "border" }, teal, meta)).toBeUndefined();
        const none = { view: "agent", agentId: "agent-1", controller: "subprocess" };
        expect(launchAgentBackdrop(agent(), {}, teal, none)).toBeUndefined();
    });

    it("moves a border-following backdrop to the new agent color on relaunch", () => {
        const meta = {
            view: "agent",
            agentId: "agent-1",
            controller: "subprocess",
            "frame:activebordercolor": teal,
            backdrop: hue("teal"),
        };
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "border" }, "rose", meta)).toEqual(hue("rose"));
    });

    it("adds a backdrop when a neutral border becomes a hue on relaunch", () => {
        const meta = {
            view: "agent",
            agentId: "agent-1",
            controller: "subprocess",
            "frame:activebordercolor": "white",
        };
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "border" }, "rose", meta)).toEqual(hue("rose"));
    });

    it("keeps a pane-owned border color and backdrop on relaunch", () => {
        const meta = {
            view: "agent",
            agentId: "agent-1",
            controller: "subprocess",
            "frame:color": "amber",
            "frame:activebordercolor": teal,
            backdrop: hue("teal"),
        };
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "border" }, "rose", meta)).toBeUndefined();
    });

    it("gives one to a pane that only names the agent, as a quick fork makes it", () => {
        const meta = { view: "agent", agentId: "agent-1", agentName: "Fork", agentProvider: "claude" };
        expect(launchAgentBackdrop(agent(), {}, teal, meta)).toEqual(hue("teal"));
    });

    it("follows the pane's own border pick over the agent's color", () => {
        expect(launchAgentBackdrop(agent(), {}, teal, { view: "agent", "frame:color": "rose" })).toEqual(hue("rose"));
    });

    it("replaces another agent's", () => {
        const meta = { view: "agent", agentId: "agent-2", backdrop: hue("amber") };
        expect(launchAgentBackdrop(agent(), { "ui:backdrop": "border" }, teal, meta)).toEqual(hue("teal"));
    });

    it("gives a template none, and saves nothing for it", () => {
        expect(launchAgentBackdrop(agent({ is_seeded: 1 }), {}, teal, undefined)).toBeNull();
        expect(saved()).toEqual([]);
    });
});
