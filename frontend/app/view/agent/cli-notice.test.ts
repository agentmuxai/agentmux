// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { cliNoticeText, parseCliNoticeFrame } from "./cli-notice";
import { parseHistoryLines } from "./parseHistoryLines";
import type { CliNoticeNode } from "../../agent-model/types";

const TS = "2026-10-01T08:00:00+00:00";

const install = (state: string, extra: Record<string, unknown> = {}) => ({
    type: "system",
    subtype: "agentmux_cli_install",
    install_id: "claude-2.1.285-1",
    provider: "claude",
    version: "2.1.285",
    state,
    timestamp: TS,
    ...extra,
});

const changed = (pinned: string | null) => ({
    type: "system",
    subtype: "agentmux_cli_version_changed",
    provider: "claude",
    from: "2.1.218",
    to: "2.1.285",
    pinned,
    timestamp: TS,
});

describe("parseCliNoticeFrame", () => {
    it("reads an install frame, with one id for every state of the same install", () => {
        const installing = parseCliNoticeFrame(install("installing"), 0)!;
        const installed = parseCliNoticeFrame(install("installed", { seconds: 14 }), 0)!;
        expect(installing).toMatchObject({ type: "cli_notice", kind: "install", state: "installing", version: "2.1.285" });
        expect(installed.seconds).toBe(14);
        expect(installed.id).toBe(installing.id);
        expect(installing.timestamp).toBe(Date.parse(TS));
    });

    it("reads a version-change frame", () => {
        expect(parseCliNoticeFrame(changed("2.1.285"), 0)).toMatchObject({
            kind: "version_changed",
            from: "2.1.218",
            to: "2.1.285",
            pinned: "2.1.285",
        });
    });

    it("ignores other frames and malformed ones", () => {
        expect(parseCliNoticeFrame({ type: "system", subtype: "init" }, 0)).toBeNull();
        expect(parseCliNoticeFrame({ ...install("installing"), state: "maybe" }, 0)).toBeNull();
        expect(parseCliNoticeFrame({ ...changed(null), to: "" }, 0)).toBeNull();
        expect(parseCliNoticeFrame({ ...install("installing"), provider: undefined }, 0)).toBeNull();
        expect(parseCliNoticeFrame("not an object", 0)).toBeNull();
    });

    it("falls back to `now` when the frame has no usable timestamp", () => {
        expect(parseCliNoticeFrame({ ...install("installing"), timestamp: undefined }, 42)!.timestamp).toBe(42);
    });
});

describe("cliNoticeText", () => {
    const text = (frame: object) => cliNoticeText(parseCliNoticeFrame(frame, 0)!);

    it("names the CLI by its display name", () => {
        expect(text(install("installing"))).toEqual({
            label: "Installing Claude Code 2.1.285…",
            detail: "The agent starts once it's installed",
            tone: "info",
        });
        expect(text(install("installed", { seconds: 14.4 })).label).toBe("Installed Claude Code 2.1.285 (14 s)");
        expect(text(install("installed", { seconds: 0.2 })).label).toBe("Installed Claude Code 2.1.285 (1 s)");
    });

    it("shows a failed install as an error with npm's message", () => {
        expect(text(install("failed", { error: "exit 1; check the output above" }))).toEqual({
            label: "Couldn't install Claude Code 2.1.285",
            detail: "exit 1; check the output above",
            tone: "error",
        });
    });

    it("warns only when the new version isn't the pinned one", () => {
        expect(text(changed("2.1.285"))).toEqual({ label: "Claude Code updated: 2.1.218 → 2.1.285", detail: null, tone: "info" });
        expect(text(changed("2.1.290"))).toMatchObject({ detail: "Not the version AgentMux pins (2.1.290)", tone: "warn" });
        expect(text(changed(null)).tone).toBe("info");
    });

    it("uses the provider id when the catalog doesn't know it", () => {
        expect(text({ ...install("installing"), provider: "mystery" }).label).toBe("Installing mystery 2.1.285…");
    });
});

const containerStart = (state: string, extra: Record<string, unknown> = {}) => ({
    type: "system",
    subtype: "agentmux_container_start",
    start_id: "start-1",
    provider: "claude",
    image: "ghcr.io/agentmuxai/agent-base:latest",
    state,
    timestamp: TS,
    ...extra,
});

describe("a container agent's start-up", () => {
    it("is one row for every state of the same start, updated in place", () => {
        const pulling = parseCliNoticeFrame(containerStart("pulling", { percent: 42 }), 0);
        const ready = parseCliNoticeFrame(containerStart("ready", { seconds: 61.4 }), 0);
        expect(pulling?.id).toBe("container-start-start-1");
        expect(ready?.id).toBe(pulling?.id);
        expect(pulling).toMatchObject({ kind: "container_start", startState: "pulling", percent: 42 });
    });

    it("says what it is doing, with how far the download has got once it is known", () => {
        const text = (state: string, extra: Record<string, unknown> = {}) =>
            cliNoticeText(parseCliNoticeFrame(containerStart(state, extra), 0) as CliNoticeNode);
        expect(text("pulling").label).toBe("Downloading the agent image…");
        expect(text("pulling", { percent: 41.6 }).label).toBe("Downloading the agent image… 42%");
        expect(text("starting").label).toBe("Starting the container…");
        expect(text("ready", { seconds: 61.4 }).label).toBe("Container ready (61 s)");
        const failed = text("failed", { error: "the download of x stopped (no data for 60 s)" });
        expect(failed).toMatchObject({ label: "Couldn't start the container", tone: "error" });
        expect(failed.detail).toContain("no data for 60 s");
    });

    it("says when the container was rebuilt, and what that lost", () => {
        const text = (state: string, extra: Record<string, unknown> = {}) =>
            cliNoticeText(parseCliNoticeFrame(containerStart(state, { rebuilt: true, ...extra }), 0) as CliNoticeNode);
        expect(text("starting").label).toBe("Rebuilding the container…");
        const ready = text("ready", { seconds: 12.2 });
        expect(ready).toMatchObject({ label: "Container rebuilt (12 s)", tone: "warn" });
        for (const t of [text("starting"), text("pulling"), ready]) {
            expect(t.detail).toContain("Anything installed inside the old one is gone");
        }
    });

    it("ignores a frame without an id or a known state", () => {
        expect(parseCliNoticeFrame(containerStart("pulling", { start_id: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(containerStart("dancing"), 0)).toBeNull();
    });
});

const containerImage = (state: string, extra: Record<string, unknown> = {}) => ({
    type: "system",
    subtype: "agentmux_container_image",
    provider: "claude",
    block_id: "blk-1",
    state,
    running: "0.59.41",
    current: "0.60.2",
    timestamp: TS,
    ...extra,
});

describe("a container that runs an older agent image", () => {
    it("is one row per pane, and the updated row replaces the outdated one", () => {
        const outdated = parseCliNoticeFrame(containerImage("outdated"), 0);
        const updated = parseCliNoticeFrame(containerImage("updated", { running: "" }), 0);
        expect(outdated).toMatchObject({ kind: "container_image", imageState: "outdated", blockId: "blk-1", running: "0.59.41" });
        expect(updated?.id).toBe(outdated?.id);
        expect(updated).toMatchObject({ imageState: "updated", current: "0.60.2" });
    });

    it("says what AgentMux did when it moved an idle agent's container itself, and which version it was on", () => {
        const auto = cliNoticeText(parseCliNoticeFrame(containerImage("auto_updated"), 0) as CliNoticeNode);
        expect(auto).toMatchObject({ label: "Updated the container to the 0.60.2 image", tone: "info" });
        expect(auto.detail).toContain("0.59.41");
        expect(auto.detail).toContain("the workspace and memory are kept");
        const row = parseCliNoticeFrame(containerImage("auto_updated"), 0);
        expect(row).toMatchObject({ kind: "container_image", imageState: "auto_updated" });
        expect(row?.id).toBe(parseCliNoticeFrame(containerImage("outdated"), 0)?.id);
    });

    it("names the AgentMux that is running now, not the one that wrote the row", () => {
        const row = parseCliNoticeFrame(containerImage("outdated"), 0) as CliNoticeNode; // written by 0.60.2
        expect(cliNoticeText(row).detail).toContain("This AgentMux runs 0.60.2.");
        expect(cliNoticeText(row, "0.60.6").detail).toContain("This AgentMux runs 0.60.6.");
        expect(cliNoticeText(row, "").detail).toContain("This AgentMux runs 0.60.2.");
    });

    it("says which image it uses and what updating costs, then that the container is gone", () => {
        const text = (state: string, extra: Record<string, unknown> = {}) =>
            cliNoticeText(parseCliNoticeFrame(containerImage(state, extra), 0) as CliNoticeNode);
        const outdated = text("outdated");
        expect(outdated).toMatchObject({ label: "This container uses the 0.59.41 image", tone: "warn" });
        expect(outdated.detail).toContain("tools installed inside the container");
        expect(outdated.detail).toContain("the workspace and memory are kept");
        expect(text("updated", { running: "" })).toMatchObject({
            label: "Container removed",
            detail: "The next message starts it from the 0.60.2 image",
        });
    });

    it("ignores a frame without a pane, a current version or a known state", () => {
        expect(parseCliNoticeFrame(containerImage("outdated", { block_id: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(containerImage("outdated", { current: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(containerImage("sideways"), 0)).toBeNull();
    });
});

describe("replay", () => {
    it("collapses an install's frames into one row that ends in its final state", () => {
        const lines = [install("installing"), install("installed", { seconds: 9 }), changed("2.1.285")].map((f) =>
            JSON.stringify(f)
        );
        const notices = parseHistoryLines(lines, "claude-stream-json").nodes.filter(
            (n): n is CliNoticeNode => n.type === "cli_notice"
        );
        expect(notices.map((n) => [n.kind, n.state ?? null])).toEqual([
            ["install", "installed"],
            ["version_changed", null],
        ]);
    });
});

// A failed compaction (SPEC_COMPACTION_ESTIMATED_PROGRESS_AND_STREAM_FRAMES_2026_10_01.md §6/§10).
// The frame is the one the real CLI 2.1.287 wrote when the summarizing call
// failed; the turn then ended with `is_error: false`, so nothing else says so.
const COMPACT_FAILED = {
    type: "system",
    subtype: "status",
    status: null,
    compact_result: "failed",
    compact_error: "Error during compaction: API Error: 400 probe: simulated summarizer failure",
    session_id: "a9acc189-3ec1-4cce-960e-2bab4a55e486",
    uuid: "e211036a-3ae3-4dbf-a47f-9d6457209af0",
};

describe("a failed compaction", () => {
    it("is a cli_notice row carrying the CLI's own reason, without its boilerplate prefix", () => {
        expect(parseCliNoticeFrame(COMPACT_FAILED, 7)).toEqual({
            type: "cli_notice",
            id: "compaction-failed-e211036a-3ae3-4dbf-a47f-9d6457209af0",
            kind: "compaction_failed",
            provider: "claude",
            error: "API Error: 400 probe: simulated summarizer failure",
            timestamp: 7,
        });
    });

    it("reads as an error, naming the CLI and giving the reason", () => {
        expect(cliNoticeText(parseCliNoticeFrame(COMPACT_FAILED, 0)!)).toEqual({
            label: "Claude Code couldn't compact the conversation",
            detail: "API Error: 400 probe: simulated summarizer failure",
            tone: "error",
        });
    });

    it("still reports a failure that came without a reason", () => {
        const node = parseCliNoticeFrame({ ...COMPACT_FAILED, compact_error: undefined }, 0)!;
        expect(cliNoticeText(node)).toMatchObject({ detail: null, tone: "error" });
    });

    it("keeps a reason that lacks the usual prefix as it is", () => {
        expect(parseCliNoticeFrame({ ...COMPACT_FAILED, compact_error: "boom" }, 0)!.error).toBe("boom");
    });

    it.each([
        ["the start", { status: "compacting", compact_result: undefined, compact_error: undefined }],
        ["a success", { compact_result: "success", compact_error: undefined }],
        ["a status with no result", { compact_result: undefined, compact_error: undefined }],
        ["another status", { status: "requesting", compact_result: undefined, compact_error: undefined }],
    ])("ignores %s", (_name, patch) => {
        expect(parseCliNoticeFrame({ ...COMPACT_FAILED, ...patch }, 0)).toBeNull();
    });

    it("needs the frame's uuid for a stable id, and skips a frame without one", () => {
        expect(parseCliNoticeFrame({ ...COMPACT_FAILED, uuid: undefined }, 0)).toBeNull();
    });

    it("lands on one id live and on replay, so seeing the frame twice shows one row", () => {
        const live = parseCliNoticeFrame(COMPACT_FAILED, 1)!;
        const notices = parseHistoryLines([JSON.stringify(COMPACT_FAILED), JSON.stringify(COMPACT_FAILED)], "claude-stream-json").nodes.filter(
            (n): n is CliNoticeNode => n.type === "cli_notice"
        );
        expect(notices).toHaveLength(1);
        expect(notices[0].id).toBe(live.id);
        expect(notices[0]).toMatchObject({ kind: "compaction_failed" });
    });
});

// The MCP self-heal's row (crates/srv-core/src/backend/mcp_health.rs, notice_frame).
const mcpHealth = (state: string, extra: Record<string, unknown> = {}) => ({
    type: "system",
    subtype: "agentmux_mcp_health",
    provider: "claude",
    episode: "block-1-1000",
    state,
    step: 0,
    error: null,
    safe_profile: false,
    timestamp: TS,
    ...extra,
});

describe("the MCP self-heal row", () => {
    it("reads each state, with one id for the whole episode", () => {
        const healing = parseCliNoticeFrame(mcpHealth("healing", { step: 2, error: "Connection closed" }), 0);
        const ok = parseCliNoticeFrame(mcpHealth("ok", { safe_profile: true }), 0);
        expect(healing).toMatchObject({ kind: "mcp_health", mcpState: "healing", step: 2, error: "Connection closed" });
        expect(ok).toMatchObject({ kind: "mcp_health", mcpState: "ok", safeProfile: true });
        expect(healing?.id).toBe("mcp-health-block-1-1000");
        expect(ok?.id).toBe(healing?.id);
    });

    it("ignores a frame without an episode or with an unknown state", () => {
        expect(parseCliNoticeFrame(mcpHealth("healing", { episode: "" }), 0)).toBeNull();
        expect(parseCliNoticeFrame(mcpHealth("exploded"), 0)).toBeNull();
    });

    it("says what is happening, and how bad it is", () => {
        const text = (frame: Record<string, unknown>) => cliNoticeText(parseCliNoticeFrame(frame, 0)!);
        expect(text(mcpHealth("healing", { step: 1, error: "Connection closed" }))).toEqual({
            label: "AgentMux tools didn't connect. Reconnecting (try 1 of 2)…",
            detail: "Connection closed",
            tone: "warn",
        });
        expect(text(mcpHealth("healing", { step: 3, error: "spawn ENOENT" }))).toEqual({
            label: "AgentMux tools didn't connect. Repairing their config and reconnecting…",
            detail: "spawn ENOENT",
            tone: "warn",
        });
        expect(text(mcpHealth("restarting")).tone).toBe("warn");
        expect(text(mcpHealth("ok"))).toEqual({ label: "AgentMux tools are connected again", detail: null, tone: "info" });
        expect(text(mcpHealth("ok", { safe_profile: true })).detail).toBe(
            "Running without the shell prefix until AgentMux restarts"
        );
        expect(text(mcpHealth("gave_up", { error: "Connection closed" }))).toEqual({
            label: "AgentMux tools aren't connected, and AgentMux couldn't repair them",
            detail: "Connection closed. The agent was told to run `agentmux-mcp doctor`.",
            tone: "error",
        });
    });

    it("is one row on replay, ending in the episode's last state", () => {
        const lines = [mcpHealth("healing", { step: 1 }), mcpHealth("restarting"), mcpHealth("ok")].map((f) =>
            JSON.stringify(f)
        );
        const notices = parseHistoryLines(lines, "claude-stream-json").nodes.filter(
            (n): n is CliNoticeNode => n.type === "cli_notice"
        );
        expect(notices.map((n) => n.mcpState)).toEqual(["ok"]);
    });
});


describe("a container agent that is ready and waiting", () => {
    const ready = (extra: Record<string, unknown> = {}) => ({
        type: "system",
        subtype: "agentmux_agent_ready",
        ready_id: "r-1",
        provider: "claude",
        seconds: 18.4,
        timestamp: TS,
        ...extra,
    });

    it("says it is waiting for the user's first message, with how long the start-up took", () => {
        const node = parseCliNoticeFrame(ready(), 0) as CliNoticeNode;
        expect(node).toMatchObject({ kind: "agent_ready", id: "agent-ready-r-1" });
        expect(cliNoticeText(node)).toMatchObject({ label: "Ready (18 s): send a message to start", tone: "info" });
    });

    it("ignores a frame without an id", () => {
        expect(parseCliNoticeFrame(ready({ ready_id: undefined }), 0)).toBeNull();
    });
});

const containerLimit = (state: string, extra: Record<string, unknown> = {}) => ({
    type: "system",
    subtype: "agentmux_container_limit",
    provider: "claude",
    block_id: "blk-1",
    agent_id: "a-1",
    agent_name: "Aria",
    event_id: "ev-1",
    state,
    timestamp: TS,
    ...extra,
});

describe("a container's CPU and memory limits", () => {
    const text = (state: string, extra: Record<string, unknown> = {}) =>
        cliNoticeText(parseCliNoticeFrame(containerLimit(state, extra), 0) as CliNoticeNode);

    it("is its own row for each event, carrying whose container it is", () => {
        const row = parseCliNoticeFrame(containerLimit("oom", { memory_mb: 8192 }), 0);
        expect(row).toMatchObject({ kind: "container_limit", limitState: "oom", memoryMb: 8192, agentId: "a-1", agentName: "Aria", blockId: "blk-1" });
        expect(parseCliNoticeFrame(containerLimit("oom", { event_id: "ev-2" }), 0)?.id).not.toBe(row?.id);
        expect(parseCliNoticeFrame(containerLimit("oom"), 0)?.id).toBe(row?.id);
    });

    it("says an out-of-memory kill with the limit that was hit", () => {
        expect(text("oom", { memory_mb: 8192 })).toMatchObject({
            label: "A process in this container was stopped: it ran out of its 8 GB memory limit",
            tone: "warn",
        });
        expect(text("oom", { memory_mb: 256 }).label).toContain("256 MB");
        const unlimited = text("oom");
        expect(unlimited.label).toBe("A process in this container was stopped: it ran out of memory");
        expect(unlimited.detail).toContain("Docker's own memory");
    });

    it("says who changed a limit, and when Docker refused one", () => {
        expect(text("changed", { memory_mb: 16384, cpus: 6, by: "Agent1" })).toMatchObject({
            label: "Container limits: Memory limit 16 GB, 6 CPUs, set by Agent1",
            tone: "info",
        });
        expect(text("changed", { memory_mb: 1536, cpus: 1 }).label).toBe("Container limits: Memory limit 1.5 GB, 1 CPU");
        expect(text("changed").label).toBe("Container limits: Memory unlimited, CPUs unlimited");
        expect(text("failed", { error: "refused" })).toMatchObject({ label: "Docker did not take the new container limits", detail: "refused", tone: "error" });
    });

    it("ignores a frame without an event id or with an unknown state", () => {
        expect(parseCliNoticeFrame(containerLimit("oom", { event_id: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(containerLimit("dancing"), 0)).toBeNull();
    });
});

describe("a container agent's large build caches", () => {
    const caches = (extra: Record<string, unknown> = {}) => ({
        type: "system",
        subtype: "agentmux_container_caches",
        provider: "claude",
        block_id: "blk-1",
        agent_id: "a-1",
        agent_name: "Aria",
        event_id: "ev-1",
        bytes: 25 * 1024 ** 3,
        timestamp: TS,
        ...extra,
    });

    it("is a row that carries the size and whose container it is", () => {
        const row = parseCliNoticeFrame(caches(), 0) as CliNoticeNode;
        expect(row).toMatchObject({ kind: "container_caches", cacheBytes: 25 * 1024 ** 3, agentId: "a-1", agentName: "Aria", blockId: "blk-1" });
        expect(cliNoticeText(row)).toMatchObject({ label: "This agent's build caches hold 25.0 GB", tone: "warn" });
        expect(cliNoticeText(row).detail).toContain("Clear them");
    });

    it("ignores a frame without an event id or a size", () => {
        expect(parseCliNoticeFrame(caches({ event_id: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(caches({ bytes: "big" }), 0)).toBeNull();
    });
});

describe("the MCP servers a host agent is not given from its folder's own file", () => {
    const leftOut = (extra: Record<string, unknown> = {}) => ({
        type: "system",
        subtype: "agentmux_mcp_left_out",
        provider: "claude",
        block_id: "blk-1",
        event_id: "ev-1",
        names: ["build-tools", "notes"],
        timestamp: TS,
        ...extra,
    });

    it("is a row that names each server, says why, and says where to add one", () => {
        const row = parseCliNoticeFrame(leftOut(), 0) as CliNoticeNode;
        expect(row).toMatchObject({ kind: "mcp_left_out", id: "mcp-left-out-ev-1", servers: ["build-tools", "notes"], blockId: "blk-1" });
        const text = cliNoticeText(row);
        expect(text).toMatchObject({ label: "2 MCP servers of this folder not started: build-tools, notes", tone: "warn" });
        expect(text.detail).toContain("A container agent can write in this folder");
        expect(text.detail).toContain("add it in the agent's own settings");
        const one = parseCliNoticeFrame(leftOut({ names: ["notes"] }), 0) as CliNoticeNode;
        expect(cliNoticeText(one).label).toBe("1 MCP server of this folder not started: notes");
    });

    it("lists at most twenty names and only text ones", () => {
        const many = Array.from({ length: 30 }, (_, i) => `s${i}`);
        expect((parseCliNoticeFrame(leftOut({ names: many }), 0) as CliNoticeNode).servers).toHaveLength(20);
        expect((parseCliNoticeFrame(leftOut({ names: ["ok", 7, "", null] }), 0) as CliNoticeNode).servers).toEqual(["ok"]);
    });

    it("ignores a frame without an event id or without a name", () => {
        expect(parseCliNoticeFrame(leftOut({ event_id: undefined }), 0)).toBeNull();
        expect(parseCliNoticeFrame(leftOut({ names: [] }), 0)).toBeNull();
        expect(parseCliNoticeFrame(leftOut({ names: "notes" }), 0)).toBeNull();
    });

    it("is replayed from the stored conversation", () => {
        const { nodes } = parseHistoryLines([JSON.stringify(leftOut())], "claude-stream-json");
        expect(nodes.some((n) => n.type === "cli_notice" && n.kind === "mcp_left_out")).toBe(true);
    });

    const counted = (folder: Record<string, unknown>, extra: Record<string, unknown> = {}) => leftOut({ folder, no_path: [], ...extra });

    it("says in one row what else of the folder is not loaded, by kind and count", () => {
        const row = parseCliNoticeFrame(counted({ settings: 2, instructions: 1, skills: 3, commands: 1, agents: 1, other: 2 }), 0) as CliNoticeNode;
        expect(row.folderFiles).toEqual({ settings: 2, instructions: 1, skills: 3, commands: 1, agents: 1, other: 2 });
        const text = cliNoticeText(row);
        expect(text.label).toBe(
            "Not loaded from this folder: 2 MCP servers (build-tools, notes), 2 settings files, 1 instruction file, 3 skills, 1 command, 1 subagent, 2 other files"
        );
        expect(text.tone).toBe("warn");
        expect(text.detail).toContain("takes its settings, hooks, instructions, skills and MCP servers from AgentMux only");
        expect(text.detail).toContain("add it in the agent's own settings");
    });

    it("says that scheduled prompts are off there and that what the agent runs is still the folder's", () => {
        const detail = cliNoticeText(parseCliNoticeFrame(counted({}), 0) as CliNoticeNode).detail;
        expect(detail).toContain("/loop and CronCreate are off here, because a scheduled prompt can be kept in the folder");
        expect(detail).toContain("What the agent itself runs in this folder, such as git and build scripts, still comes from the folder");
    });

    it("is a row for a folder with nothing of its own too, and names only the kinds that are there", () => {
        const none = parseCliNoticeFrame(counted({ settings: 0 }, { names: [] }), 0) as CliNoticeNode;
        expect(none).not.toBeNull();
        expect(cliNoticeText(none).label).toBe("Nothing of this folder's own settings is loaded");
        const one = parseCliNoticeFrame(counted({ skills: 1, agents: "many", other: -3 }, { names: [] }), 0) as CliNoticeNode;
        expect(cliNoticeText(one).label).toBe("Not loaded from this folder: 1 skill");
        expect(one.folderFiles).toMatchObject({ agents: 0, other: 0 });
    });

    it("names the agent's own servers whose command has no path, and what to do", () => {
        const row = parseCliNoticeFrame(counted({}, { no_path: ["search", 4] }), 0) as CliNoticeNode;
        expect(row.serversWithNoPath).toEqual(["search"]);
        expect(cliNoticeText(row).detail).toContain("Not started, because its command is no program found outside this folder: search. Give it by its full path, in a folder no container agent can write");
        expect(cliNoticeText(parseCliNoticeFrame(counted({}), 0) as CliNoticeNode).detail).not.toContain("Not started");
    });
});

describe("an agent whose tools run without the turn gate", () => {
    const frame = (extra: Record<string, unknown> = {}) => ({
        type: "system",
        subtype: "agentmux_gate_missing",
        event_id: "g-1",
        provider: "claude",
        timestamp: TS,
        ...extra,
    });

    it("is a warning row, so no switch hides it, saying what stops and what brings it back", () => {
        const node = parseCliNoticeFrame(frame(), 0) as CliNoticeNode;
        expect(node).toMatchObject({ kind: "gate_missing", id: "gate-missing-g-1" });
        expect(cliNoticeText(node)).toEqual({
            label: "This agent's tools are running without the turn gate",
            detail: "Messages that need you are not given to it. Restart the agent to start it again with the gate",
            tone: "warn",
        });
    });

    it("tells a container agent to update its container, on the row that can do it", () => {
        const node = parseCliNoticeFrame(frame({ runtime: "container", block_id: "b-1" }), 0) as CliNoticeNode;
        expect(node).toMatchObject({ inContainer: true, blockId: "b-1" });
        expect(cliNoticeText(node).detail).toBe("Messages that need you are not given to it. Update its container to start it again with the gate");
        expect(parseCliNoticeFrame(frame({ runtime: "host", block_id: "b-1" }), 0)).toMatchObject({ inContainer: false });
    });

    it("ignores a frame without an id", () => {
        expect(parseCliNoticeFrame(frame({ event_id: undefined }), 0)).toBeNull();
    });
});
