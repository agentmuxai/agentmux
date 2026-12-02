// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for muxspect.mjs's argument parsing — pure, no network, no
// running instance needed. Runs as part of `npm test` (vitest) — NOT
// node:test (reagent P1 on PR #2380: vitest.config.ts's default include
// glob picks up this path, unlike tools/tests/lib/*.test.mjs which is
// excluded via `**/tools/**`; a node:test file here made vitest fail with
// "No test suite found in file" instead of actually running).
//
// Pins the fix for reagent P2 on PR #2380: flags could appear before OR
// after the positional command/block_id, and the original (raw-index)
// parser silently misbehaved depending on which side they landed on.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
    channelProblem,
    checkSpawnerTier,
    logSrvVersion,
    parseArgs,
    browsersPath,
    renderBrowsers,
    renderInstances,
    renderLayout,
    splitSampleFlag,
    renderMemory,
    renderMigrations,
    renderWork,
    splitChannelFlag,
    uptimeString,
    withChannel,
} from "./muxspect.mjs";

describe("muxspect renderMigrations", () => {
    let logSpy;
    beforeEach(() => {
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        logSpy.mockRestore();
    });

    const printed = () => logSpy.mock.calls.map((c) => c.join(" ")).join("\n");

    const report = (overrides = {}) => ({
        data_dir: "/data",
        shared_store: "/shared/store.db",
        channel_store: "/data/db/objects.db",
        tracking_errors: [],
        migrations: [
            { id: "0007_agents_consolidate", scope: "channel", description: "Consolidate", state: "applied", verify: "ok", detail: "db_agents=5 (legacy: definitions=4, instances=1)" },
            { id: "0003_x", scope: "channel", description: "x", state: "applied", verify: "n/a" },
            { id: "0024_y", scope: "global", description: "y", state: "pending" },
        ],
        summary: { total: 3, applied: 2, pending: 1, unknown: 0, checked: 2, ok: 1, mismatch: 0, error: 0, not_verifiable: 1 },
        exit_code: 0,
        ...overrides,
    });

    it("shows every migration's state, the verdict for applied ones, and the --verify summary line", () => {
        renderMigrations(report());
        const out = printed();
        expect(out).toContain("0007_agents_consolidate  [channel]  applied  verify=ok");
        expect(out).toContain("db_agents=5");
        expect(out).toContain("0003_x  [channel]  applied  verify=n/a");
        // A pending row has no verdict — nothing to verify yet.
        expect(out).toContain("0024_y  [global]  pending");
        expect(out).not.toContain("0024_y  [global]  pending  verify");
        expect(out).toContain("verify: 2 applied checked — 1 ok, 0 mismatch, 0 error, 1 not verifiable");
        expect(out).not.toContain("RUNBOOK");
    });

    it("shouts a MISMATCH and points at the runbook, without claiming to have changed anything", () => {
        renderMigrations(
            report({
                migrations: [
                    { id: "0007_agents_consolidate", scope: "channel", description: "Consolidate", state: "applied", verify: "MISMATCH", detail: "db_agent_definitions=3 db_agent_instances=2 but db_agents=0" },
                ],
                summary: { total: 1, applied: 1, pending: 0, unknown: 0, checked: 1, ok: 0, mismatch: 1, error: 0, not_verifiable: 0 },
                exit_code: 3,
            }),
        );
        const out = printed();
        expect(out).toContain("MISMATCH — recorded applied, effect is NOT there");
        expect(out).toContain("but db_agents=0");
        expect(out).toContain("RUNBOOK_MIGRATION_RECOVERY_2026_09_07.md");
        expect(out).toContain("read-only");
    });

    it("surfaces an unreadable tracking store once, by cause, and counts its rows as unknown", () => {
        renderMigrations(
            report({
                tracking_errors: ["read db_migrations in /shared/store.db: file is not a database"],
                migrations: [
                    { id: "0024_y", scope: "global", description: "y", state: "unknown", verify: "error", detail: "cannot read applied state: file is not a database" },
                ],
                summary: { total: 1, applied: 0, pending: 0, unknown: 1, checked: 1, ok: 0, mismatch: 0, error: 1, not_verifiable: 0 },
                exit_code: 3,
            }),
        );
        const out = printed();
        expect(out).toContain("1 UNKNOWN (tracking store unreadable)");
        expect(out).toContain("tracking state unreadable: read db_migrations in /shared/store.db: file is not a database");
        expect(out).toContain("0024_y  [global]  unknown  ERROR — check could not run");
    });

    it("parses as a bare command", () => {
        expect(parseArgs(["migrations"])).toEqual({ cmd: "migrations", blockId: undefined, json: false, help: false });
        expect(parseArgs(["migrations", "--json"]).json).toBe(true);
    });
});

describe("muxspect renderMemory", () => {
    let logSpy;
    beforeEach(() => {
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        logSpy.mockRestore();
    });

    const printed = () => logSpy.mock.calls.map((c) => c.join(" ")).join("\n");
    const MB = 1024 * 1024;

    const report = (overrides = {}) => ({
        uptime_secs: 7200,
        process: { resident_bytes: 630 * MB, private_bytes: 800 * MB, threads: 187, handles: 3084 },
        heap: {
            live_bytes: 350 * MB,
            live_blocks: 1200000,
            allocated_total_bytes: 90000 * MB,
            large_count: 412,
            large_total_bytes: 5000 * MB,
            largest_bytes: 96 * MB,
        },
        structures: [
            { name: "subagent events", count: 204800, bytes: 180 * MB, groups: 100 },
            { name: "kept events: bash:output", count: 51200, bytes: 90.5 * MB, groups: 51 },
            { name: "decoded frame cache", count: 12, bytes: 24 * MB, groups: 0 },
        ],
        counted_bytes: 294.5 * MB,
        census_ms: 41,
        ...overrides,
    });

    it("shows the system's figures, the allocated bytes, and each structure with its count and size", () => {
        renderMemory(report());
        const out = printed();
        expect(out).toContain("srv memory, 2h 0m after start");
        expect(out).toContain("private:   800.0 MB");
        expect(out).toContain("resident:  630.0 MB");
        expect(out).toContain("threads:   187");
        expect(out).toContain("handles:   3084");
        expect(out).toContain("allocated and not freed: 350.0 MB in 1200000 allocations");
        expect(out).toContain("allocations of 1 MB or more: 412, 5000.0 MB together, the largest 96.0 MB");
        expect(out).toContain("counted structures: 294.5 MB (counting took 41 ms)");
        expect(out).toContain("  180.0 MB  subagent events: 204800 in 100 lists");
        expect(out).toContain("   90.5 MB  kept events: bash:output: 51200 in 51 lists");
        // One list: no list count.
        expect(out).toMatch(/24\.0 MB {2}decoded frame cache: 12$/m);
    });

    it("says what the platform or the build does not give", () => {
        renderMemory(report({ process: { resident_bytes: 100 * MB, private_bytes: null, threads: null, handles: null }, heap: null, structures: [] }));
        const out = printed();
        expect(out).toContain("private:   unknown");
        expect(out).toContain("threads:   unknown");
        expect(out).toContain("handles:   unknown");
        expect(out).toContain("allocated and not freed: not counted by this server");
    });

    it("parses as a bare command", () => {
        expect(parseArgs(["memory"])).toEqual({ cmd: "memory", blockId: undefined, json: false, help: false });
        expect(parseArgs(["memory", "--json"]).json).toBe(true);
    });
});

describe("muxspect parseArgs", () => {
    it("'layout' with no tab id parses as a bare command", () => {
        expect(parseArgs(["layout"])).toEqual({ cmd: "layout", blockId: undefined, json: false, help: false });
    });

    it("'layout <tab_id>' puts the tab id in the generic positional", () => {
        // `layout` reuses muxspect's single positional slot for an optional
        // tab id rather than adding a parser special case.
        expect(parseArgs(["layout", "tab-1"])).toEqual({
            cmd: "layout",
            blockId: "tab-1",
            json: false,
            help: false,
        });
    });

    it("'layout --json' works with the flag on either side of the positional", () => {
        expect(parseArgs(["layout", "tab-1", "--json"]).json).toBe(true);
        expect(parseArgs(["--json", "layout", "tab-1"]).json).toBe(true);
        expect(parseArgs(["--json", "layout", "tab-1"]).blockId).toBe("tab-1");
    });

    it("no args defaults to 'list'", () => {
        expect(parseArgs([])).toEqual({ cmd: "list", blockId: undefined, json: false, help: false });
    });

    it("plain 'describe <id>'", () => {
        expect(parseArgs(["describe", "block-1"])).toEqual({
            cmd: "describe",
            blockId: "block-1",
            json: false,
            help: false,
        });
    });

    it("flag AFTER the command and block_id: 'describe block-1 --json'", () => {
        const r = parseArgs(["describe", "block-1", "--json"]);
        expect(r.cmd).toBe("describe");
        expect(r.blockId).toBe("block-1");
        expect(r.json).toBe(true);
    });

    it("flag BETWEEN the command and block_id: 'describe --json block-1' (reagent P2 on PR #2380)", () => {
        const r = parseArgs(["describe", "--json", "block-1"]);
        expect(r.cmd, "must still resolve to describe, not fall back to list").toBe("describe");
        expect(r.blockId, "must not pick up '--json' itself as the block_id").toBe("block-1");
        expect(r.json).toBe(true);
    });

    it("flag BEFORE the command: '--json describe block-1' (reagent P2 on PR #2380)", () => {
        const r = parseArgs(["--json", "describe", "block-1"]);
        expect(r.cmd, "must not fall back to list just because argv[0] is a flag").toBe("describe");
        expect(r.blockId).toBe("block-1");
        expect(r.json).toBe(true);
    });

    it("'watch <id>' parses the same way as describe", () => {
        const r = parseArgs(["watch", "block-1"]);
        expect(r.cmd).toBe("watch");
        expect(r.blockId).toBe("block-1");
    });

    it("'help' / '--help' / '-h' all set help regardless of position", () => {
        expect(parseArgs(["help"]).cmd).toBe("help");
        expect(parseArgs(["--help"]).help).toBe(true);
        expect(parseArgs(["list", "-h"]).help).toBe(true);
    });

    it("missing block_id for describe/watch is representable as undefined, not a flag string", () => {
        const r = parseArgs(["describe", "--json"]);
        expect(r.cmd).toBe("describe");
        expect(r.blockId, "no positional after 'describe' — must not be '--json'").toBeUndefined();
    });

    it("'dock <id>' parses like describe (no sub, blockId in positional[1])", () => {
        const r = parseArgs(["dock", "block-1"]);
        expect(r.cmd).toBe("dock");
        expect(r.sub).toBeUndefined();
        expect(r.blockId).toBe("block-1");
        expect(r.nodeId).toBeUndefined();
    });

    it("'dock clear <block_id> <node_id>' sets sub and both ids", () => {
        const r = parseArgs(["dock", "clear", "block-1", "node-1"]);
        expect(r.cmd).toBe("dock");
        expect(r.sub).toBe("clear");
        expect(r.blockId).toBe("block-1");
        expect(r.nodeId).toBe("node-1");
    });

    it("'dock clear' tolerates a flag anywhere, same discipline as describe", () => {
        const r = parseArgs(["dock", "--json", "clear", "block-1", "node-1"]);
        expect(r.sub, "must still resolve to clear, not fall back to plain dock").toBe("clear");
        expect(r.blockId).toBe("block-1");
        expect(r.nodeId).toBe("node-1");
        expect(r.json).toBe(true);
    });

    it("'dock' with only a block_id (no 'clear') never sets sub, even if positional[1] looks id-like", () => {
        const r = parseArgs(["dock", "not-the-word-clear"]);
        expect(r.sub).toBeUndefined();
        expect(r.blockId).toBe("not-the-word-clear");
    });

    it("'verify-sender <name>' parses like describe (name lands in blockId)", () => {
        const r = parseArgs(["verify-sender", "AgentA"]);
        expect(r.cmd).toBe("verify-sender");
        expect(r.blockId).toBe("AgentA");
    });

    // SPEC_MUXSPECT_CROSS_TIER_CONVERSATION_VISIBILITY_2026_08_21.md Phase A —
    // both commands fall out of the existing generic parsing for free (no
    // 'sub' shape needed, unlike 'dock clear'); these tests just pin that.
    it("'conversations' (no arg) parses like plain 'list'", () => {
        const r = parseArgs(["conversations"]);
        expect(r.cmd).toBe("conversations");
        expect(r.blockId).toBeUndefined();
    });

    it("'conversation <agent>' parses like describe (agent name lands in blockId)", () => {
        const r = parseArgs(["conversation", "AgentA"]);
        expect(r.cmd).toBe("conversation");
        expect(r.blockId).toBe("AgentA");
    });

    it("'conversation <agent> --json' still resolves the agent name, flag anywhere", () => {
        const r = parseArgs(["conversation", "--json", "AgentA"]);
        expect(r.cmd).toBe("conversation");
        expect(r.blockId).toBe("AgentA");
        expect(r.json).toBe(true);
    });

    // Ext 4 (SPEC_MUXSPECT_CROSS_INSTANCE_FIND_2026_08_22.md) — 'find' parses
    // like 'conversation'/'describe': single positional lands in blockId, no
    // 'sub' shape needed. The UUID-vs-agent-name dispatch itself lives in
    // main() (query string routing, not argv parsing) — out of scope for
    // this pure parser, covered instead by manual/integration verification.
    it("'find <query>' parses like describe (query lands in blockId)", () => {
        const r = parseArgs(["find", "71a6b2ae-b651-43aa-aed4-6121f24fd713"]);
        expect(r.cmd).toBe("find");
        expect(r.blockId).toBe("71a6b2ae-b651-43aa-aed4-6121f24fd713");
    });

    it("'find <agent_name>' parses the same way for a non-UUID query", () => {
        const r = parseArgs(["find", "Korp"]);
        expect(r.cmd).toBe("find");
        expect(r.blockId).toBe("Korp");
    });

    it("'find <query> --json' still resolves the query, flag anywhere", () => {
        const r = parseArgs(["find", "--json", "Korp"]);
        expect(r.cmd).toBe("find");
        expect(r.blockId).toBe("Korp");
        expect(r.json).toBe(true);
    });
});

// SPEC_MUXSPECT_VERIFY_SENDER_2026_08_21.md tier 0 — checked before any
// network call, so it must work purely off process.env with no I/O.
describe("muxspect checkSpawnerTier", () => {
    it("matches when AGENTMUX_CHANNEL is a dev channel prefixed with the sender name", () => {
        const env = { AGENTMUX_CHANNEL: "dev-agenta-background-task-dashboard-intelligence-6c345e93dbc777e1" };
        const verdict = checkSpawnerTier("AgentA", env);
        expect(verdict).toEqual({
            name: "AgentA",
            status: "found",
            tier: "spawner",
            channel: env.AGENTMUX_CHANNEL,
        });
    });

    it("matches on AGENTMUX_RUNTIME_MODE when AGENTMUX_CHANNEL is absent", () => {
        const env = { AGENTMUX_RUNTIME_MODE: "dev:agenta-background-task-dashboard-intelligence" };
        const verdict = checkSpawnerTier("agenta", env);
        expect(verdict?.status).toBe("found");
        expect(verdict?.tier).toBe("spawner");
    });

    it("is case-insensitive", () => {
        const env = { AGENTMUX_CHANNEL: "dev-agenta-background-task-dashboard-intelligence-6c345e93dbc777e1" };
        expect(checkSpawnerTier("agenta", env)?.status).toBe("found");
    });

    it("returns null when the channel prefix names a DIFFERENT agent", () => {
        const env = { AGENTMUX_CHANNEL: "dev-someoneelse-other-feature-abc123" };
        expect(checkSpawnerTier("AgentA", env)).toBeNull();
    });

    it("returns null when neither env var is set (not a task-dev instance)", () => {
        expect(checkSpawnerTier("AgentA", {})).toBeNull();
    });

    it("returns null for a non-dev channel (e.g. plain 'stable')", () => {
        expect(checkSpawnerTier("AgentA", { AGENTMUX_CHANNEL: "stable" })).toBeNull();
    });
});

// Ext 5 (docs/reports/REPORT_MUXSPECT_MUXLOG_CROSS_CHANNEL_INSPECTION_2026_08_22.md):
// every response carries an x-agentmux-srv-version header (server/mod.rs's
// version_header middleware); logSrvVersion reads it and prints to stderr
// so a stale-build 404 is self-diagnosing instead of a bare, unexplained
// one. console.error is mocked (not asserted on message text — that's
// rendering detail) purely to keep test output clean; the return value is
// what callers (apiGet/apiPost's 404 version-hint) actually depend on.
describe("muxspect logSrvVersion", () => {
    let errSpy;

    beforeEach(() => {
        errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    });

    afterEach(() => {
        errSpy.mockRestore();
    });

    function fakeResponse(headerValue) {
        return { headers: { get: (name) => (name === "x-agentmux-srv-version" ? headerValue : null) } };
    }

    it("returns the version string when the header is present", () => {
        expect(logSrvVersion(fakeResponse("0.55.19"))).toBe("0.55.19");
    });

    it("logs to console.error (not stdout) when the header is present", () => {
        logSrvVersion(fakeResponse("0.55.19"));
        expect(errSpy).toHaveBeenCalledOnce();
    });

    it("returns undefined/falsy and logs nothing when the header is absent (older srv build)", () => {
        expect(logSrvVersion(fakeResponse(null))).toBeFalsy();
        expect(errSpy).not.toHaveBeenCalled();
    });
});

describe("muxspect renderLayout - whole-request failure", () => {
    let errSpy;
    let logSpy;
    beforeEach(() => {
        errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        errSpy.mockRestore();
        logSpy.mockRestore();
    });

    // reagent P1 on PR #2856: a store-read failure returns 200 + {error} with
    // NO `layouts` key. Falling through to `data.layouts ?? []` printed
    // "no layouts found" and exited 0, reporting success for exactly the
    // on-disk failure this command exists to surface.
    it("prints the error to stderr instead of 'no layouts found'", () => {
        renderLayout({ error: "failed to list tabs: db locked" });
        expect(errSpy).toHaveBeenCalledWith(expect.stringContaining("failed to list tabs"));
        expect(logSpy).not.toHaveBeenCalledWith("no layouts found");
    });

    it("still says 'no layouts found' for a genuinely empty but SUCCESSFUL response", () => {
        renderLayout({ layouts: [] });
        expect(logSpy).toHaveBeenCalledWith("no layouts found");
        expect(errSpy).not.toHaveBeenCalled();
    });

    it("renders a per-tab error without swallowing the rest of the tabs", () => {
        renderLayout({
            layouts: [
                { tab_id: "t1", tab_name: "broken", error: "layoutstate unreadable" },
                {
                    tab_id: "t2",
                    tab_name: "ok",
                    healthy: true,
                    violations: [],
                    leaf_count: 1,
                    minimized_leaf_count: 0,
                    nodes: [],
                },
            ],
        });
        const printed = logSpy.mock.calls.map((c) => c.join(" ")).join(" | ");
        expect(printed).toContain("layoutstate unreadable");
        expect(printed).toContain("healthy");
    });
});

describe("muxspect renderWork", () => {
    let errSpy;
    let logSpy;
    beforeEach(() => {
        errSpy = vi.spyOn(console, "error").mockImplementation(() => {});
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        errSpy.mockRestore();
        logSpy.mockRestore();
    });

    const printed = () => logSpy.mock.calls.map((c) => c.join(" ")).join("\n");

    // REMOVED (reagent P2 on PR #2903): a test asserting renderWork printed a
    // top-level `data.error` to stderr. Unlike the layout endpoint, whose
    // handler deliberately returns 200-with-{error}, `/agentmux/work` returns
    // HTTP 500 — which apiGet turns into fail() + exit(1) before renderWork is
    // ever called. The branch was unreachable and this test verified a
    // response shape production never produces, which is worse than no test:
    // it made an uncovered failure mode look covered.

    it("says 'queue is empty' for a genuinely empty but SUCCESSFUL response", () => {
        renderWork({ items: [] }, "");
        expect(logSpy).toHaveBeenCalledWith("queue is empty");
        expect(errSpy).not.toHaveBeenCalled();
    });

    /// A filtered query that matches nothing is a DIFFERENT statement from an
    /// empty queue — conflating them is the same error class as the
    /// error-vs-empty one above, one level down.
    it("distinguishes 'no matches for this filter' from an empty queue", () => {
        renderWork({ items: [] }, "failed");
        expect(logSpy).toHaveBeenCalledWith("no failed items");
        expect(logSpy).not.toHaveBeenCalledWith("queue is empty");
    });

    it("shows state, holder, attempts, and the recorded result", () => {
        renderWork(
            {
                items: [
                    {
                        id: "w1",
                        title: "repro the thing",
                        state: "done",
                        claimed_by: "agentx",
                        attempts: 2,
                        max_attempts: 3,
                        result: "fixed in PR #123",
                    },
                ],
            },
            "",
        );
        const out = printed();
        expect(out).toContain("w1");
        expect(out).toContain("done");
        expect(out).toContain("held-by=agentx");
        expect(out).toContain("attempts=2/3");
        expect(out).toContain("fixed in PR #123");
    });

    /// The interesting pathology: a claimed row whose lease already lapsed.
    /// Nobody is working it, and nothing surfaces that until the next claim
    /// reaps it — so the reader must not have to compare epoch timestamps by
    /// eye to notice.
    it("flags a claimed item whose lease has already expired", () => {
        renderWork(
            {
                items: [
                    {
                        id: "w2",
                        title: "abandoned",
                        state: "claimed",
                        claimed_by: "ghost",
                        attempts: 1,
                        max_attempts: 3,
                        claim_expires: Date.now() - 60_000,
                    },
                ],
            },
            "",
        );
        const out = printed();
        expect(out).toContain("LEASE EXPIRED");
        expect(out).toContain("1 item(s) hold an EXPIRED lease");
    });

    it("does not flag a claimed item whose lease is still live", () => {
        renderWork(
            {
                items: [
                    {
                        id: "w3",
                        title: "in progress",
                        state: "claimed",
                        claimed_by: "worker",
                        attempts: 1,
                        max_attempts: 3,
                        claim_expires: Date.now() + 60_000,
                    },
                ],
            },
            "",
        );
        expect(printed()).not.toContain("LEASE EXPIRED");
    });

    /// Codex P2 on PR #2903. An expired lease does NOT always mean the item
    /// comes back: the reaper parks one whose attempts are already spent as
    /// `failed` instead of reopening it. Promising a comeback for those is
    /// exactly the false reassurance this command exists to prevent — and is
    /// the same over-promise WorkRelease made on #2902, repeated in the
    /// renderer.
    it("distinguishes an expired lease that will be reoffered from one that is doomed", () => {
        renderWork(
            {
                items: [
                    {
                        id: "back",
                        title: "will be reoffered",
                        state: "claimed",
                        claimed_by: "ghost",
                        attempts: 1,
                        max_attempts: 3,
                        claim_expires: Date.now() - 60_000,
                    },
                    {
                        id: "doomed",
                        title: "attempts spent",
                        state: "claimed",
                        claimed_by: "ghost",
                        attempts: 3,
                        max_attempts: 3,
                        claim_expires: Date.now() - 60_000,
                    },
                ],
            },
            "",
        );
        const out = printed();
        expect(out).toContain("ATTEMPTS SPENT");
        expect(out).toContain("NOT reoffered");
        // Both summary lines, each counting only its own case.
        expect(out).toContain("1 item(s) hold an EXPIRED lease — their claimant is gone");
        expect(out).toContain("1 item(s) hold an EXPIRED lease AND have spent every attempt");
    });

    /// Codex P2 on PR #2903: a full page must not be presented as the whole
    /// backlog. `work_queue_list` orders by `updated_at DESC`, so it is
    /// precisely the OLDEST open work and oldest expired claims — the things
    /// this command exists to surface — that fall off the end.
    it("warns that output may be truncated when a full page comes back", () => {
        const items = Array.from({ length: 3 }, (_, i) => ({
            id: `w${i}`,
            title: `item ${i}`,
            state: "open",
            attempts: 0,
            max_attempts: 3,
        }));
        renderWork({ items }, "", 3);
        expect(printed()).toContain("there may be MORE");
    });

    it("does not warn about truncation for a partial page", () => {
        const items = [{ id: "w0", title: "only one", state: "open", attempts: 0, max_attempts: 3 }];
        renderWork({ items }, "", 500);
        expect(printed()).not.toContain("there may be MORE");
    });
});

describe("muxspect --channel (Phase 2a)", () => {
    it("takes the channel from either spelling, anywhere in argv, and keeps it out of the positionals", () => {
        for (const argv of [
            ["--channel", "posa-dev", "describe", "b1"],
            ["describe", "--channel", "posa-dev", "b1"],
            ["describe", "b1", "--channel=posa-dev"],
        ]) {
            const r = parseArgs(argv);
            expect(r.channel, argv.join(" ")).toBe("posa-dev");
            expect(r.cmd).toBe("describe");
            expect(r.blockId).toBe("b1");
        }
    });

    it("no flag means no channel, and a bare flag is an empty one the caller reports", () => {
        expect(parseArgs(["list"]).channel).toBeUndefined();
        expect(splitChannelFlag(["list", "--channel"]).channel).toBe("");
        expect(splitChannelFlag(["--channel", "--json", "list"])).toEqual({ channel: "", rest: ["--json", "list"] });
    });

    it("bare --channel <name> with no command lists that instance", () => {
        const r = parseArgs(["--channel", "posa-dev"]);
        expect(r.cmd).toBe("list");
        expect(r.channel).toBe("posa-dev");
    });

    it("adds the channel to a path, with the right separator and escaping", () => {
        expect(withChannel("/api/v1/muxspect/list", undefined)).toBe("/api/v1/muxspect/list");
        expect(withChannel("/api/v1/muxspect/list", "dev")).toBe("/api/v1/muxspect/list?channel=dev");
        expect(withChannel("/api/v1/muxspect/describe?block_id=b", "a b/c")).toBe(
            "/api/v1/muxspect/describe?block_id=b&channel=a%20b%2Fc",
        );
    });

    it("accepts the forwarded reads and refuses everything else", () => {
        for (const cmd of ["list", "describe", "watch", "dock", "layout", "verify-sender"]) {
            expect(channelProblem(cmd, undefined, "dev"), cmd).toBeNull();
        }
        expect(channelProblem("list", undefined, undefined)).toBeNull();
        expect(channelProblem("list", undefined, "")).toMatch(/needs a name/);
        expect(channelProblem("dock", "clear", "dev")).toMatch(/never takes --channel/);
        for (const cmd of ["find", "conversations", "conversation", "work", "migrations", "memory", "instances"]) {
            expect(channelProblem(cmd, undefined, "dev"), cmd).toMatch(/does not take --channel/);
        }
    });
});

describe("muxspect instances", () => {
    let logSpy;
    beforeEach(() => {
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        logSpy.mockRestore();
    });
    const printed = () => logSpy.mock.calls.map((c) => c.join(" ")).join("\n");

    it("prints a table with the caller marked", () => {
        renderInstances({
            instances: [
                { channel: "stable", version: "0.60.27", pid: 100, agent_count: 7, uptime_ms: 90_000_000, self: true },
                { channel: "dev-posa", version: "0.60.28", pid: 200, agent_count: 0, uptime_ms: 125_000, self: false },
            ],
        });
        const out = printed();
        expect(out).toMatch(/\* stable\s+0\.60\.27\s+100\s+7\s+1d 1h/);
        expect(out).toMatch(/ {2}dev-posa\s+0\.60\.28\s+200\s+0\s+2m/);
        expect(out).toContain("* = the instance you are in");
    });

    it("says so when none are listed, and shows the note the server gave", () => {
        renderInstances({ instances: [], error: "no shared folder" });
        expect(printed()).toContain("note: no shared folder");
        expect(printed()).toContain("no live AgentMux instances");
    });

    it("formats uptimes as days, hours, minutes or seconds", () => {
        expect(uptimeString(40_000)).toBe("40s");
        expect(uptimeString(5 * 3_600_000 + 12 * 60_000)).toBe("5h 12m");
        expect(uptimeString(2 * 86_400_000 + 3 * 3_600_000)).toBe("2d 3h");
        expect(uptimeString(undefined)).toBe("?");
    });
});

describe("muxspect browsers", () => {
    let logSpy;
    beforeEach(() => {
        logSpy = vi.spyOn(console, "log").mockImplementation(() => {});
    });
    afterEach(() => {
        logSpy.mockRestore();
    });
    const printed = () => logSpy.mock.calls.map((c) => c.join(" ")).join("\n");

    const answer = {
        sample_secs: 3.02,
        page_facts: true,
        others: { processes: 4, cpu_pct: 14.25 },
        browsers: [
            { pid: 5128, label: "window-pool-3", role: "pool-window", title: "AgentMux (pre-warmed window)", answer: "answered", visibility: "visible", animations: 2, kinds: ["CSSAnimation:startup-spin"], frame: false, cpu_pct: 47.2 },
            { pid: 7340, label: "pane-a", role: "browser-pane", origin: "https://example.com", answer: "answered", visibility: "hidden", animations: 0, frame: false, shared_with: ["pane-b"], cpu_pct: 2.1, main_thread_pct: { TaskDuration: 1.5, ScriptDuration: 0.5 } },
            { pid: 6021, label: "pane-a", role: "browser-pane", origin: "https://example.com", answer: "answered", frame: true, cpu_pct: null, cpu_note: "started during the sample" },
            { pid: null, label: "pane-z", role: "browser-pane", origin: "https://asleep.test", answer: "asleep", frame: false, cpu_pct: null },
        ],
    };

    it("--sample and --detail are flags, never positionals", () => {
        expect(splitSampleFlag(["browsers", "--sample", "5", "--json"])).toEqual({ sample: 5, rest: ["browsers", "--json"] });
        expect(splitSampleFlag(["browsers", "--sample=2.5"]).sample).toBe(2.5);
        expect(splitSampleFlag(["browsers"]).sample).toBeUndefined();
        expect(Number.isNaN(splitSampleFlag(["browsers", "--sample", "soon"]).sample)).toBe(true);
        // No value: not zero, and the next flag is left alone.
        expect(Number.isNaN(splitSampleFlag(["browsers", "--sample"]).sample)).toBe(true);
        expect(Number.isNaN(splitSampleFlag(["browsers", "--sample="]).sample)).toBe(true);
        const swallowed = splitSampleFlag(["browsers", "--sample", "--json"]);
        expect(Number.isNaN(swallowed.sample)).toBe(true);
        expect(swallowed.rest).toEqual(["browsers", "--json"]);
        const parsed = parseArgs(["browsers", "--sample", "5", "--detail", "--json"]);
        expect(parsed).toMatchObject({ cmd: "browsers", sample: 5, detail: true, json: true, blockId: undefined });
        expect(parseArgs(["browsers"]).detail).toBeUndefined();
    });

    it("the request carries the sample length and the detail flag only when asked", () => {
        expect(browsersPath(undefined, undefined)).toBe("/api/v1/muxspect/browsers");
        expect(browsersPath(5, true)).toBe("/api/v1/muxspect/browsers?sample=5&detail=1");
    });

    it("browsers is a read that can be asked of another instance", () => {
        expect(channelProblem("browsers", undefined, "dev")).toBeNull();
    });

    it("prints one row per renderer, then the scale line", () => {
        renderBrowsers(answer);
        const out = printed();
        expect(out).toMatch(/PID\s+CPU%\s+ROLE\s+PAGE\s+VISIBLE\s+ANIMATIONS \(running\)\s+SHARED/);
        expect(out).toMatch(/5128\s+47\.2\s+pool-window\s+AgentMux \(pre-warmed window\)\s+visible\s+2 css: CSSAnimation:startup-spin/);
        expect(out).toMatch(/7340\s+2\.1\s+browser-pane\s+https:\/\/example\.com\s+hidden\s+0\s+also pane-b/);
        expect(out).toContain("https://example.com (frame)");
        expect(out).toMatch(/-\s+-\s+browser-pane\s+https:\/\/asleep\.test\s+asleep/);
        expect(out).toContain("pid 6021 (pane-a): no CPU figure, started during the sample");
        expect(out).toContain("pid 7340 main thread: Task 1.5%  Script 0.5%");
        expect(out).toContain("4 other AgentMux processes (GPU, network service, window host, srv, launcher): 14.3% together, for scale");
        expect(out).toContain("CPU is percent of one core over 3.0 s.");
    });

    it("a page that gave no answer says so instead of a visibility", () => {
        renderBrowsers({ sample_secs: 3, browsers: [{ pid: 9, label: "main", role: "app-window", answer: "no_answer", frame: false, cpu_pct: 90 }] });
        expect(printed()).toContain("no answer 1.5 s");
    });

    it("says when the host gave no page facts, and when there is nothing to list", () => {
        renderBrowsers({ sample_secs: 3, page_facts: false, browsers: [{ pid: 9, label: "main", role: "app-window", answer: "unknown", frame: false, cpu_pct: 1 }] });
        expect(printed()).toContain("window host gave no page facts");
        logSpy.mockClear();
        renderBrowsers({ sample_secs: 3, browsers: [] });
        expect(printed()).toContain("no browsers listed");
    });
});
