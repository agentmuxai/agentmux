// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import {
    REMOTE_PANE_CALLS,
    isRemotePane,
    markRemotePane,
    remoteAgentId,
    remotePaneRefusal,
    remoteTargetOf,
} from "./remote-pane-guard";
import { RpcClient } from "./rpc-client";

const REMOTE = "block-remote";
const LOCAL = "block-local";
const agentId = remoteAgentId({ computer: "c1", agent: "korp" });

afterEach(() => markRemotePane(REMOTE, false));

describe("remote pane guard (SPEC_REMOTE_PANES §7.1)", () => {
    it("lists exactly the calls a remote pane may make", () => {
        expect([...REMOTE_PANE_CALLS].sort()).toEqual(
            ["getmeta", "remotepane.close", "remotepane.older", "remotepane.open", "remotepane.range", "remotepane.send", "setmeta"].sort(),
        );
    });

    it("reads a remote pane from its block meta, and only a whole one", () => {
        expect(remoteTargetOf({ "remote:computer": "c1", "remote:agent": "korp" })).toEqual({ computer: "c1", agent: "korp" });
        expect(remoteTargetOf({ "remote:computer": "c1" })).toBeNull();
        expect(remoteTargetOf({ agentId: "korp" })).toBeNull();
        expect(remoteTargetOf(undefined)).toBeNull();
        expect(agentId).toBe("remote:c1:korp");
    });

    it("refuses every host write of the live path for a remote pane's block, and lets a local pane's through", () => {
        markRemotePane(REMOTE, true);
        expect(isRemotePane(REMOTE)).toBe(true);
        const writes: [string, Record<string, unknown>][] = [
            ["docknodestatus", { blockid: REMOTE, node_id: "n" }],
            ["ambientnarrate", { blockid: REMOTE }],
            ["backgroundtaskcompletion", { blockid: REMOTE, node_id: "n" }],
            ["agentinput", { blockid: REMOTE, message: "memory", hidden: true }],
            ["compose", { block_id: REMOTE, reason: "compact" }],
            ["claimfallback", { block_id: REMOTE, reason: "compact" }],
            ["controllerinput", { blockid: REMOTE, termsize: { rows: 24, cols: 80 } }],
            ["controllerresync", { blockid: REMOTE }],
            ["blockfile:line_count", { block_id: REMOTE, filename: "output" }],
            ["agentactivitysummary", { block_id: REMOTE }],
            ["nextpromptsuggestion", { block_id: REMOTE }],
            ["agentanswer", { blockid: REMOTE, answer: {} }],
            ["tooldecision", { blockId: REMOTE }],
            ["agentstart", { oref: `block:${REMOTE}` }],
        ];
        for (const [command, data] of writes) {
            expect(remotePaneRefusal(command, data), command).toContain(`"${command}"`);
            const local = { ...data };
            for (const k of ["blockid", "blockId", "block_id"]) if (k in local) local[k] = LOCAL;
            if ("oref" in local) local.oref = `block:${LOCAL}`;
            expect(remotePaneRefusal(command, local), `${command} for a local pane`).toBeNull();
        }
        for (const command of REMOTE_PANE_CALLS) {
            expect(remotePaneRefusal(command, { block_id: REMOTE, blockid: REMOTE }), command).toBeNull();
        }
    });

    it("refuses a call for the remote pane's agent id, which names no agent here", () => {
        expect(remotePaneRefusal("agent:session:write_state", { definition_id: agentId, content: "{}" })).not.toBeNull();
        expect(remotePaneRefusal("agent.input-history-append", { agent_id: agentId, text: "hi" })).not.toBeNull();
        expect(remotePaneRefusal("agent.input-draft", { agent_id: agentId, text: "hi" })).not.toBeNull();
        expect(remotePaneRefusal("agent.input-draft", { agent_id: "korp", text: "hi" })).toBeNull();
        expect(remotePaneRefusal("getwaveinfo", null)).toBeNull();
    });

    it("is applied to every call the window's RPC client makes", async () => {
        markRemotePane(REMOTE, true);
        const client = new RpcClient("test-route");
        await expect(client.rpcCall("docknodestatus", { blockid: REMOTE, node_id: "n" }, {})).rejects.toThrow(/remote pane/);
        markRemotePane(REMOTE, false);
        expect(isRemotePane(REMOTE)).toBe(false);
        expect(remotePaneRefusal("docknodestatus", { blockid: REMOTE })).toBeNull();
    });
});
