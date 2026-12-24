// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What text printed in a terminal may change on its pane: the title and the folder, and nothing of what the pane runs.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { update, output, setMeta, agentChange, paneEnv } = vi.hoisted(() => ({
    update: vi.fn(() => Promise.resolve()),
    output: vi.fn(() => Promise.resolve()),
    setMeta: vi.fn(() => Promise.resolve()),
    agentChange: vi.fn(),
    paneEnv: {} as Record<string, string>,
}));

vi.mock("@/app/store/services", () => ({ ObjectService: { UpdateObjectMeta: update, UpdateOutputMeta: output } }));
vi.mock("@/app/store/block-meta", () => ({ setBlockMeta: setMeta, blockEnv: () => ({ ...paneEnv }) }));
vi.mock("@/app/store/global", () => ({ MOS: { makeORef: (t: string, id: string) => `${t}:${id}` }, atoms: { staticTabId: () => "tab-1" } }));
vi.mock("./termagent", () => ({ handleAgentIdChange: agentChange }));

import { handleOsc16162Command, handleOsc7Command, handleOscMuxCommand, handleOscTitleCommand } from "./termosc";

const terminal = {} as any;
const env = (payload: object) => handleOsc16162Command(`E;${JSON.stringify(payload)}`, "b1", true, terminal);
const written = () => output.mock.calls.map((c: any[]) => c[1]);

beforeEach(() => {
    vi.useFakeTimers();
    delete paneEnv.AGENTMUX_AGENT_ID;
});

afterEach(async () => {
    await vi.runAllTimersAsync();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

describe("setmeta from output", () => {
    it.each([
        ['setmeta;{"cmd:env":{"X":"1"}}'],
        ['setmeta;{"cmd":"x"}'],
        ['setmeta;{"controller":"cmd","connection":"host","agentId":"a","view":"agent"}'],
    ])("writes nothing for %s", async (data) => {
        handleOscMuxCommand(data, "b1", true);
        await vi.runAllTimersAsync();
        expect(update).not.toHaveBeenCalled();
        expect(output).not.toHaveBeenCalled();
    });

    it("keeps the title and the folder and drops the rest", async () => {
        handleOscMuxCommand('setmeta;{"frame:title":"Build","cmd:cwd":"/x","cmd":"y","frame:icon":"z"}', "b1", true);
        await vi.runAllTimersAsync();
        expect(written()).toEqual([{ "frame:title": "Build", "cmd:cwd": "/x" }]);
        expect(update).not.toHaveBeenCalled();
    });

    it("drops a value that is not text", async () => {
        handleOscMuxCommand('setmeta;{"frame:title":{"a":1},"cmd:cwd":null}', "b1", true);
        await vi.runAllTimersAsync();
        expect(written()).toEqual([{ "cmd:cwd": null }]);
    });
});

describe("the folder and the title", () => {
    it("go through the write that takes nothing else", async () => {
        handleOsc7Command("file://host/home/u/src", "b1", true);
        handleOscTitleCommand("Claude: fixing it", "b1", true);
        await vi.runAllTimersAsync();
        expect(written()).toEqual([{ "cmd:cwd": "/home/u/src" }, { "term:osc_title": "fixing it" }]);
        expect(update).not.toHaveBeenCalled();
    });
});

describe("the agent name a shell reports", () => {
    it("is shown and registered, and the pane's environment is not written", async () => {
        env({ AGENTMUX_AGENT_ID: "Scratch", LD_PRELOAD: "/x.so" });
        await vi.runAllTimersAsync();
        expect(setMeta).not.toHaveBeenCalled();
        expect(written()).toEqual([{ "term:reported_agent": "Scratch" }]);
        expect(agentChange).toHaveBeenCalledWith("b1", "Scratch", "tab-1");
    });

    it("is cleared by an empty report", async () => {
        env({});
        await vi.runAllTimersAsync();
        expect(setMeta).not.toHaveBeenCalled();
        expect(written()).toEqual([{ "term:reported_agent": null }]);
        expect(agentChange).toHaveBeenCalledWith("b1", undefined, "tab-1");
    });

    it.each([[{ AGENTMUX_AGENT_ID: "Other" }], [{}]])("changes nothing on a pane that has its identity: %j", async (payload) => {
        paneEnv.AGENTMUX_AGENT_ID = "Mine";
        env(payload);
        await vi.runAllTimersAsync();
        expect(setMeta).not.toHaveBeenCalled();
        expect(output).not.toHaveBeenCalled();
        expect(agentChange).not.toHaveBeenCalled();
    });

    it("registers the pane's own identity as before", async () => {
        paneEnv.AGENTMUX_AGENT_ID = "Mine";
        env({ AGENTMUX_AGENT_ID: "Mine" });
        await vi.runAllTimersAsync();
        expect(agentChange).toHaveBeenCalledWith("b1", "Mine", "tab-1");
    });
});

describe("poller settings from output", () => {
    it("are not taken", async () => {
        const fetched = vi.fn(() => Promise.resolve({ ok: true, json: () => Promise.resolve({}) }));
        vi.stubGlobal("fetch", fetched);
        handleOsc16162Command('X;{"muxbus_url":"http://x","muxbus_token":"t"}', "b1", true, terminal);
        await vi.runAllTimersAsync();
        expect(fetched).not.toHaveBeenCalled();
    });
});
