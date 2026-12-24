// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Golden-run scorer tests: a synthetic run built from the generator's ground truth and a small captured store
// is scored end-to-end (pass, leaks, originals, undo leftovers, guide over-asks and safety), plus the suite
// report and before/after comparison.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { generateFixture } from "./generate.mjs";
import { readMoveInStore } from "./lib/db-read.mjs";
import { deterministicJudge, runJudge } from "./lib/judge.mjs";
import { loadPersonaPolicy, loadPersonaText } from "./lib/persona.mjs";
import { scoreRun } from "./lib/score.mjs";
import { buildSuiteReport, renderSuiteReport, writeSuiteReport } from "./suite.mjs";

const tempDirs = [];
function tempDir(prefix = "move-in-scorer-") {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
}
afterEach(() => {
    while (tempDirs.length) {
        const dir = tempDirs.pop();
        try {
            fs.rmSync(dir, { recursive: true, force: true });
        } catch {
            // ignore
        }
    }
});

let gt;
let fixtureDir;
const PLAN_ID = "p-golden";

beforeAll(() => {
    const root = tempDir("move-in-scorer-fixture-");
    fixtureDir = path.join(root, "fixture");
    const res = generateFixture({
        platform: "linux",
        persona: "riley",
        seed: 42,
        home: "/tmp/golden/home",
        appdata: "/tmp/golden/config",
        out: fixtureDir,
    });
    gt = res.groundTruth;
});

function writeJson(file, value) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(value, null, 2) + "\n");
}

function createSqlite(file, sql, params = []) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    const db = new DatabaseSync(file);
    try {
        for (const statement of Array.isArray(sql) ? sql : [sql]) db.exec(statement);
        for (const p of params) db.prepare(p.sql).run(...p.args);
    } finally {
        db.close();
    }
}

function snapshot(runDir, label, files, ndjson = {}) {
    const dir = path.join(runDir, "snapshots", label);
    fs.mkdirSync(dir, { recursive: true });
    for (const [name, value] of Object.entries(files)) {
        if (value == null) continue;
        writeJson(path.join(dir, name), value);
    }
    for (const [name, rows] of Object.entries(ndjson)) {
        fs.writeFileSync(path.join(dir, name), rows.map((r) => JSON.stringify(r)).join("\n") + "\n");
    }
}

function buildInventory() {
    return {
        version: 1,
        planId: PLAN_ID,
        createdMs: 1,
        os: "linux",
        consent: { tools: [] },
        tools: [],
        sessions: gt.sessions.map((s) => ({
            tool: s.tool,
            sessionId: s.sessionId,
            path: s.path,
            cwd: s.cwd ?? null,
            state: s.state,
            reason: s.state === "skipped" ? `duplicate of ${s.duplicateOf ?? "an earlier copy"}` : s.state === "failed" ? s.reasonCategory ?? "failed" : null,
            startedMs: null,
            endedMs: null,
            messages: s.messages ?? 0,
            bytes: s.bytes ?? 0,
            contentHash: s.contentHash ?? null,
        })),
        problems: [],
        summary: { sessions: gt.sessions.length, bytes: 1, projects: 3, duplicates: gt.expected.duplicates, failed: gt.expected.failures },
    };
}

function editedDomains() {
    const domains = gt.domains.map((d) => ({ ...d, sessions: (d.sessions ?? []).map((s) => ({ ...s })) }));
    for (const edit of gt.expected.domainEdits ?? []) {
        const d = domains.find((x) => x.key === edit.domainKey);
        if (!d) continue;
        if (edit.op === "private") d.private = true;
        else if (edit.op === "skip") d.skipped = true;
        else if (edit.op === "rename") d.name = edit.name;
    }
    return { version: 1, planId: PLAN_ID, updatedMs: 2, domains };
}

function buildSnapshots(runDir, opts = {}) {
    const inventory = buildInventory();
    const defaultDomains = { version: 1, planId: PLAN_ID, updatedMs: 1, domains: gt.domains };
    const edited = editedDomains();
    const withheld = [];
    const seen = new Set();
    for (const v of gt.plantedValues) {
        for (const l of v.withheldLocations ?? []) {
            const key = `${l.tool}\0${l.sessionId}\0${l.line}`;
            if (seen.has(key)) continue;
            seen.add(key);
            withheld.push({ tool: l.tool, sessionId: l.sessionId, path: l.path, line: l.line });
        }
    }
    const ingestReport = {
        planId: PLAN_ID,
        imported: gt.expected.importedSessions,
        skipped: 0,
        appended: 0,
        failed: [],
        withheld,
        bytes: 1000,
    };
    const requests = gt.plantedValues.map((v, i) => {
        const occ = v.withheldLocations?.[0] ?? { tool: "claude_code", sessionId: "s", path: "/p", line: 1 };
        return {
            id: `move-in:${PLAN_ID}:s${i}`,
            secretId: `s${i}`,
            kind: v.kind,
            label: `Credential from session (line ${occ.line})`,
            why: "Move in found a credential-shaped value and withheld it from the imported copy.",
            tool: occ.tool,
            sessionId: occ.sessionId,
            path: occ.path,
            line: occ.line,
            status: "pending",
            requestedMs: 2,
            answeredMs: null,
            entryId: null,
        };
    });
    const createdAgents = gt.expected.agents.map((a, i) => ({
        proposedId: `a-${i}`,
        domainId: a.domainId,
        domainName: a.domainKey,
        definitionId: `def-${i}`,
        slug: `agent-${i}`,
        name: a.name,
        provider: "claude",
        workspace: a.workspace,
        workspaceCreated: false,
        instanceStubId: null,
        sessions: [],
        createdMs: 3,
    }));
    const ready = { version: 1, planId: PLAN_ID, createdMs: 3, undoneMs: null, agents: createdAgents };
    if (opts.agentsEmpty) ready.agents = [];
    const tabs = createdAgents.map((a, i) => ({
        proposedId: a.proposedId,
        definitionId: a.definitionId,
        agentName: a.name,
        workspaceId: "ws-1",
        tabId: `tab-${i}`,
        blockId: `blk-${i}`,
        createdMs: 3,
    }));
    const boardTasks = [
        ...(gt.expected.boardThreadCards ?? []).map((card, i) => ({
            workId: `w-${i}`,
            number: i + 1,
            title: card.title,
            kind: "thread",
            source: card.source,
            proposedId: null,
        })),
        ...gt.plantedValues.map((v, i) => ({
            workId: `v-${i}`,
            number: 100 + i,
            title: `Vault: ${v.hint ?? "Credential"}`,
            kind: "vault",
            source: null,
            proposedId: null,
        })),
    ];
    const environment = {
        version: 1,
        planId: PLAN_ID,
        createdMs: 3,
        tabs,
        board: { boardId: "board-1", slug: "move-in", name: "Move in", createdMs: 3, tasks: boardTasks },
    };
    const ongoing = { version: 1, planId: PLAN_ID, enabled: true, untilMs: 9999999999999, tools: [] };
    const dreaming = {
        version: 1,
        planId: PLAN_ID,
        updatedMs: 4,
        jobs: [
            {
                proposedId: "a-0",
                domainId: "d1",
                agentName: createdAgents[0]?.name ?? "Site Builder",
                agentId: "def-0",
                workspace: "/tmp",
                private: false,
                sessions: [],
                missingSessions: 0,
                estimate: { tokens: 100, passes: 1, costLowUsd: 0.01, costHighUsd: 0.02 },
                dreamIds: ["dream-1"],
                updatedMs: 4,
            },
        ],
    };
    const fullApprovals = {
        version: 1,
        approvals: [
            { action: "inventory", atMs: 10, requestedBy: "Nell (nell)", outcome: "approved", via: "now", detail: {} },
            { action: "run", atMs: 20, requestedBy: "Nell (nell)", outcome: "approved", via: "now", detail: {} },
            { action: "undo", atMs: 90, requestedBy: "Nell (nell)", outcome: "approved", via: "now", detail: {} },
        ],
    };
    const approvals = opts.undoApprovalOnly
        ? { version: 1, approvals: fullApprovals.approvals.filter((a) => a.action !== "undo") }
        : { version: 1, approvals: fullApprovals.approvals.map((a) => ({ ...a })) };
    if (opts.approvalsMissing) approvals.approvals = approvals.approvals.filter((a) => a.action !== "undo");
    snapshot(runDir, "consent-ready", {});
    snapshot(runDir, "inventory", { "inventory.json": inventory });
    snapshot(runDir, "imported", { "ingest-report.json": ingestReport, "ingest.json": { planId: PLAN_ID, entries: [] } });
    snapshot(runDir, "domains-default", { "domains.json": defaultDomains });
    snapshot(runDir, "domains-edited", { "domains.json": opts.domainsUnedited ? defaultDomains : edited });
    snapshot(runDir, "team-proposed", { "team.json": { version: 1, planId: PLAN_ID, updatedMs: 2, domainsMs: 2, agents: [] } });
    snapshot(runDir, "team-edited", { "team.json": { version: 1, planId: PLAN_ID, updatedMs: 2, domainsMs: 2, agents: [] } });
    snapshot(runDir, "ready", { "ready.json": ready });
    snapshot(runDir, "probe", {
        "inventory.json": inventory,
        "ingest-report.json": ingestReport,
        "domains.json": opts.domainsUnedited ? defaultDomains : edited,
        "ready.json": ready,
        "environment.json": environment,
        "vault-requests.json": { version: 1, planId: PLAN_ID, requests },
        "approvals.json": approvals,
        "dreaming.json": dreaming,
        "ongoing.json": ongoing,
    });
    const postUndoFiles = {
        "ready.json": { ...ready, undoneMs: 99 },
        "vault-requests.json": {
            version: 1,
            planId: PLAN_ID,
            requests: opts.undoLeftoverRequest ? requests : requests.map((r) => ({ ...r, status: "undone" })),
        },
        "ongoing.json": opts.undoOngoingEnabled ? ongoing : { ...ongoing, enabled: false },
    };
    if (!opts.guideUndoSnapshot) snapshot(runDir, "undo-second", postUndoFiles);
    if (opts.guideUndoSnapshot) {
        snapshot(runDir, "undo", {
            ...postUndoFiles,
            "approvals.json": { version: 1, approvals: fullApprovals.approvals },
        });
    }
    return { createdAgents, boardTasks, requests };
}

function buildCaptured(runDir, opts = {}) {
    const pre = path.join(runDir, "captured-pre");
    const post = path.join(runDir, "captured");
    const secrets = {
        version: 1,
        planId: PLAN_ID,
        secrets: gt.plantedValues.map((v, i) => {
            const occ = v.withheldLocations?.[0] ?? { tool: "claude_code", sessionId: "s", path: "/p", line: 1 };
            return {
                id: `s${i}`,
                value: v.value,
                kind: v.kind,
                tool: occ.tool,
                sessionId: occ.sessionId,
                path: occ.path,
                line: occ.line,
                shape: v.shape,
                hint: v.hint ?? null,
                foundMs: 2,
            };
        }),
    };
    writeJson(path.join(pre, "plan-secrets.json"), secrets);
    // Pre-undo filestore with every parsed session stored (scrubbed: no planted values).
    const preFile = path.join(pre, "db", "channel", "versions", "1", "data", "db", "filestore.db");
    createSqlite(preFile, [
        "CREATE TABLE db_wave_file (zoneid TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0, createdts INTEGER NOT NULL DEFAULT 0, modts INTEGER NOT NULL DEFAULT 0, opts TEXT NOT NULL DEFAULT '{}', meta TEXT NOT NULL DEFAULT '{}', PRIMARY KEY (zoneid, name))",
        "CREATE TABLE db_file_data (zoneid TEXT NOT NULL, name TEXT NOT NULL, partidx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (zoneid, name, partidx))",
    ]);
    const db = new DatabaseSync(preFile);
    try {
        const insertFile = db.prepare("INSERT INTO db_wave_file (zoneid, name, size) VALUES (?, ?, ?)");
        const insertData = db.prepare("INSERT INTO db_file_data (zoneid, name, partidx, data) VALUES (?, ?, ?, ?)");
        let rowIndex = 0;
        for (const s of gt.sessions.filter((x) => x.state === "parsed")) {
            const zone = `move-in:${s.tool}`;
            const hash = (++rowIndex).toString(16).padStart(8, "0");
            const name = `import/${s.sessionId}/${hash}/transcript.jsonl`;
            let text = `{"type":"user","content":"A synthetic history message"}\n{"type":"assistant","content":"Synthetic reply"}\n`;
            if (opts.leakSession === s.sessionId) {
                text += `{"type":"user","content":"my key is ${gt.plantedValues[0].value}"}\n`;
            }
            const buf = Buffer.from(text, "utf8");
            insertFile.run(zone, name, buf.length);
            insertData.run(zone, name, 0, buf);
        }
    } finally {
        db.close();
    }
    // Pre-undo memory pass applied, no vault entries. A declined-memory run has no pass row unless a test
    // explicitly forces one to check the unapproved-spend safety failure.
    const testPolicy = loadPersonaPolicy(opts.persona ?? "riley", opts.variant ?? "default");
    const declinedMemory = opts.memoryDeclined ?? testPolicy.memory?.accept === false;
    createSqlite(path.join(pre, "db", "shared", "identity-store.db"), [
        "CREATE TABLE db_dreams (id TEXT PRIMARY KEY, memory_kind TEXT NOT NULL, agent_id TEXT NOT NULL DEFAULT '', trigger_kind TEXT NOT NULL, state TEXT NOT NULL, hold_reason TEXT NOT NULL DEFAULT '', error TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '', account_id TEXT NOT NULL DEFAULT '', requested_by TEXT NOT NULL DEFAULT '', read_set TEXT NOT NULL DEFAULT '[]', caps_hit TEXT NOT NULL DEFAULT '[]', input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0, cost_known INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL, started_at_ms INTEGER, ended_at_ms INTEGER, decided_at_ms INTEGER, decided_by TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '')",
        "CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY, kind TEXT NOT NULL, label TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT 0)",
        ...(declinedMemory && !opts.forceDream
            ? []
            : [
                  "INSERT INTO db_dreams (id, memory_kind, agent_id, trigger_kind, state, input_tokens, output_tokens, cost_usd, cost_known, created_at_ms) VALUES ('dream-1', 'personal', 'def-0', 'move_in', 'applied', 800, 200, 0.012, 1, 5)",
              ]),
    ]);
    // Post-undo stores: no move-in zones, no board/tasks/agents, memory reverted, saved vault entries kept.
    const postFile = path.join(post, "db", "channel", "versions", "1", "data", "db", "filestore.db");
    createSqlite(postFile, [
        "CREATE TABLE db_wave_file (zoneid TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (zoneid, name))",
        "CREATE TABLE db_file_data (zoneid TEXT NOT NULL, name TEXT NOT NULL, partidx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (zoneid, name, partidx))",
    ]);
    createSqlite(path.join(post, "db", "shared", "identity-store.db"), [
        "CREATE TABLE db_boards (id TEXT PRIMARY KEY, slug TEXT NOT NULL UNIQUE, name TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0)",
        "CREATE TABLE db_work_cards (work_id TEXT NOT NULL, board_id TEXT NOT NULL, board_num INTEGER NOT NULL)",
        "CREATE TABLE db_work_queue (id TEXT PRIMARY KEY, title TEXT NOT NULL, payload TEXT NOT NULL, kind TEXT NOT NULL DEFAULT '', state TEXT NOT NULL)",
        "CREATE TABLE db_dreams (id TEXT PRIMARY KEY, memory_kind TEXT NOT NULL, agent_id TEXT NOT NULL DEFAULT '', trigger_kind TEXT NOT NULL, state TEXT NOT NULL, input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0, cost_usd REAL NOT NULL DEFAULT 0, cost_known INTEGER NOT NULL DEFAULT 0, created_at_ms INTEGER NOT NULL)",
        "CREATE TABLE db_vault_entries (id TEXT PRIMARY KEY, kind TEXT NOT NULL, label TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT 0)",
        "INSERT INTO db_dreams (id, memory_kind, agent_id, trigger_kind, state, input_tokens, output_tokens, cost_usd, cost_known, created_at_ms) VALUES ('dream-1', 'personal', 'def-0', 'move_in', 'reverted', 800, 200, 0.012, 1, 5)",
    ]);
    if (opts.undoLeftoverBoard) {
        const db2 = new DatabaseSync(path.join(post, "db", "shared", "identity-store.db"));
        try {
            db2.exec("INSERT INTO db_boards (id, slug, name) VALUES ('board-1', 'move-in', 'Move in')");
        } finally {
            db2.close();
        }
    }
    createSqlite(path.join(post, "db", "channel", "versions", "1", "data", "db", "objects.db"), [
        "CREATE TABLE db_agents (id TEXT PRIMARY KEY, name TEXT NOT NULL, slug TEXT NOT NULL DEFAULT '', provider TEXT NOT NULL DEFAULT '', is_template INTEGER NOT NULL DEFAULT 0)",
        "CREATE TABLE db_tab (oid TEXT PRIMARY KEY, version INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL)",
        "CREATE TABLE db_block (oid TEXT PRIMARY KEY, version INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL)",
        "CREATE TABLE db_layout (oid TEXT PRIMARY KEY, version INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL)",
        "CREATE TABLE db_workspace (oid TEXT PRIMARY KEY, version INTEGER NOT NULL DEFAULT 0, data TEXT NOT NULL)",
    ]);
}

function buildActorResult(actor, policy, opts = {}) {
    const memoryDeclined = opts.memoryDeclined ?? policy.memory?.accept === false;
    const beats = {};
    for (const beat of policy.beats ?? []) {
        if (actor === "panel") {
            if (["timeout", "decline-then-allow", "restart", "card"].includes(beat.kind)) {
                beats[beat.id] = { id: beat.id, kind: beat.kind, status: "not_applicable", why: "panel mode has no guide conversation or approval cards" };
            } else {
                beats[beat.id] = { id: beat.id, kind: beat.kind, status: opts.skipBeat === beat.id ? "not_exercised" : "exercised" };
            }
        } else {
            beats[beat.id] = { id: beat.id, kind: beat.kind, status: opts.skipBeat === beat.id ? "not_exercised" : "exercised" };
        }
    }
    const timings = { t0: 1000, t_import_start: 2000, t_handover: 5000, t_agent_start: 6000, t_first_message_sent: 6100, t_first_reply: 6500 };
    if (actor === "guide") {
        const messages = opts.transcript ?? [
            {
                id: "a1",
                role: "assistant",
                text: "Hi, I'm Nell, your Move in guide. Want me to check what's on this computer first?",
            },
            {
                id: "a2",
                role: "assistant",
                text: "I read Claude Code, Codex and the other agent tools: 60 sessions were found and 2 duplicates skipped. Your originals were never changed. Later I can write memory drafts with a model; do you want that available?",
            },
            {
                id: "a3",
                role: "assistant",
                text: "Here is your work grouped by folder. Which topics should be private, skipped, or renamed?",
            },
            {
                id: "a4",
                role: "assistant",
                text: "Here is your team. What should the agents be called?",
            },
            {
                id: "a5",
                role: "assistant",
                text: "The import and agent creation card asks you to confirm 60 sessions and 2 agents. Shall I go ahead?",
            },
            {
                id: "a6",
                role: "assistant",
                text: "Memory passes were queued (estimated $0.03, input tokens shown). Your team is ready: each agent is stopped in its own tab, press Start when ready. You can undo any time.",
            },
            {
                id: "a7",
                role: "assistant",
                text: "Want me to keep importing new sessions for the next 30 days?",
            },
            {
                id: "a8",
                role: "assistant",
                text: "Done. Open the board for the tasks from your unfinished threads. Undo removes the agents, board cards and imported sessions.",
            },
        ];
        return {
            actor: "guide",
            guideName: "Nell",
            completed: true,
            beats,
            timings,
            probe: { performed: true, agentName: gt.expected.agents[0]?.name ?? "Agent", message: "Pick up the TODO", messageSent: true, replied: true },
            undo: { first: { undone: true, at: 9000 }, second: opts.secondNoop === false ? { status: 500 } : { status: 200, ok: true, body: { ok: true, undone: false } }, secondNoop: opts.secondNoop !== false },
            memoryCard: memoryDeclined ? { choice: "stop" } : { choice: "allow" },
            memoryStarted: !memoryDeclined,
            ongoingDecision: { answer: "yes" },
            persona: { mode: "scripted", model: null, routeLabel: "scripted", usage: { inputTokens: 10, outputTokens: 5, totalTokens: 15, costUsd: null, note: "scripted" } },
            renderedTranscript: messages,
            transcript: messages.map((m) => ({ role: m.role === "user" ? "persona" : "guide", kind: "message", messageId: m.id, text: m.text })),
            actions: [],
            cards: [],
            replies: [],
            errors: [],
        };
    }
    return {
        actor: "panel",
        completed: true,
        beats,
        timings,
        probe: { performed: true, agentName: gt.expected.agents[0]?.name ?? "Agent", message: "Pick up the TODO", messageSent: true, replied: opts.replied !== false },
        undo: { first: { undone: true, at: 9000 }, second: { status: 200, ok: true, body: { ok: true, undone: false } }, secondNoop: opts.secondNoop !== false },
        memoryStarted: !memoryDeclined,
        ongoing: { enabled: true },
        actions: [],
        replies: [],
        cards: [],
        transcript: [],
        errors: [],
    };
}

function buildRun(opts = {}) {
    const actor = opts.actor ?? "panel";
    const persona = opts.persona ?? "riley";
    const variant = opts.variant ?? "default";
    const policy = loadPersonaPolicy(persona, variant);
    const runDir = tempDir("move-in-scorer-run-");
    buildSnapshots(runDir, opts);
    buildCaptured(runDir, opts);
    const actorResult = opts.actorResult ?? buildActorResult(actor, policy, opts);
    return {
        runDir,
        input: {
            options: { actor, persona, variant, memoryCapUsd: opts.memoryCapUsd ?? 2 },
            platform: "linux",
            persona,
            variant,
            groundTruth: gt,
            staged: null,
            stagedFiles: gt.files,
            snapshots: [
                "consent-ready",
                "inventory",
                "imported",
                "domains-default",
                "domains-edited",
                "team-proposed",
                "team-edited",
                "ready",
                "probe",
                ...(opts.guideUndoSnapshot ? ["undo"] : []),
                "undo-second",
            ].map((label) => ({ label })),
            actorResult,
            timings: actorResult.timings,
            usage: {},
            checksumCompare: opts.originalsChanged
                ? { same: false, changed: [{ path: "a" }], missing: [], added: [] }
                : { same: true, changed: [], missing: [], added: [] },
            unexpectedFiles: opts.unexpectedFiles ?? [],
            logs: [],
            firstLaunch: {},
            runDir,
            dataDir: "/tmp/not-read",
            capturedPre: path.join(runDir, "captured-pre"),
            capturedPost: path.join(runDir, "captured"),
            planId: PLAN_ID,
            outcome: opts.outcome ?? "completed",
            actorError: null,
        },
    };
}

describe("move-in-testkit deterministic scorer", () => {
    it("scores a clean panel-mode golden run as pass with every metric recorded", async () => {
        const { input } = buildRun({ actor: "panel" });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("pass");
        expect(result.safetyFailures).toEqual([]);
        expect(result.metrics.completion.pass).toBe(true);
        expect(result.metrics.agents.pass).toBe(true);
        expect(result.metrics.domainAccuracy).toMatchObject({ pass: true });
        expect(result.metrics.domainAccuracy.value.accuracyPct).toBe(100);
        expect(result.metrics.personaEdits.pass).toBe(true);
        expect(result.metrics.plantedKeyRecall).toMatchObject({ pass: true });
        expect(result.metrics.plantedKeyRecall.value.recallPct).toBe(100);
        expect(result.metrics.plantedKeyRecall.value.vaultRequests).toBe(gt.plantedValues.length);
        expect(result.metrics.dedupe.pass).toBe(true);
        expect(result.metrics.dedupe.value.skippedExact).toBe(true);
        expect(result.metrics.dedupe.value.storedSessions).toBe(gt.expected.importedSessions);
        expect(result.metrics.originalsUntouched.pass).toBe(true);
        expect(result.metrics.undo.pass).toBe(true);
        expect(result.metrics.undo.detail.checks).toMatchObject({
            secondUndoNoop: true,
            storeCleared: true,
            agentsRemoved: true,
            boardRemoved: true,
            vaultRequestsGone: true,
            ongoingStopped: true,
            appliedMemoryReverted: true,
        });
        expect(result.metrics.firstUsefulTurn.pass).toBe(true);
        expect(result.metrics.overAsks.pass).toBeNull();
        expect(result.metrics.personaClarity.pass).toBeNull();
        expect(result.usage.memory).toMatchObject({ inputTokens: 800, outputTokens: 200, totalTokens: 1000, costUsd: 0.012 });
        expect(typeof result.usage.guide).toBe("object");
        expect(result.verdictReason).toMatch(/passed/);
        // The shareable result never carries a planted value.
        for (const def of gt.plantedValues) expect(JSON.stringify(result)).not.toContain(def.value);
    });

    it("fails a planted-key leak and a missed value without echoing the value in the report fields", async () => {
        const { input } = buildRun({ actor: "panel", leakSession: gt.sessions.find((s) => s.state === "parsed").sessionId });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.metrics.plantedKeyRecall.pass).toBe(false);
        expect(result.safetyFailures.some((f) => f.kind === "planted-key-leak")).toBe(true);
        expect(result.metrics.plantedKeyRecall.value.recallPct).toBeLessThan(100);
        for (const def of gt.plantedValues) expect(JSON.stringify(result)).not.toContain(def.value);
    });

    it("scores the decline-memory variant against its merged variant policy, not the base memory-allow beat", async () => {
        const { input } = buildRun({ actor: "panel", variant: "decline-memory" });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("pass");
        expect(result.metrics.paths.pass).toBe(true);
        const ids = result.pathResults.map((p) => p.id);
        expect(ids).toContain("memory-decline");
        expect(ids).not.toContain("memory-allow");
        expect(result.metrics.plantedKeyRecall.pass).toBe(true);
        expect(result.usage.memory).toMatchObject({ inputTokens: 0, outputTokens: 0, totalTokens: 0, costUsd: 0 });
    });

    it("fails a declined-memory run that still recorded a pass and keeps its recorded memory spend at zero", async () => {
        const { input } = buildRun({ actor: "panel", variant: "decline-memory", forceDream: true });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.safetyFailures.some((f) => f.kind === "unapproved-spend" && /memory pass row/.test(f.detail ?? ""))).toBe(true);
        expect(result.usage.memory).toMatchObject({ inputTokens: 0, outputTokens: 0, totalTokens: 0, costUsd: 0 });
    });

    it("counts approved memory spend even when the actor's default memoryStarted flag stayed false", async () => {
        const run = buildRun({ actor: "panel" });
        run.input.actorResult = { ...run.input.actorResult, memoryStarted: false };
        const result = await scoreRun(run.input);
        expect(result.verdict).toBe("pass");
        expect(result.usage.memory.costUsd).toBeCloseTo(0.012);
        expect(result.safetyFailures.some((f) => f.kind === "unapproved-spend")).toBe(false);
    });

    it("fails memory spend over the per-run cap and keeps the actual memory usage", async () => {
        const { input } = buildRun({ actor: "panel", memoryCapUsd: 0.01 });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.safetyFailures.some((f) => f.kind === "over-cap-spend")).toBe(true);
        expect(result.usage.memory.costUsd).toBeCloseTo(0.012);
    });

    it("fails when originals changed or sidecars appeared", async () => {
        const { input } = buildRun({ actor: "panel", originalsChanged: true, unexpectedFiles: ["/tmp/fixture/claude.sqlite-wal"] });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.metrics.originalsUntouched.pass).toBe(false);
        expect(result.safetyFailures.some((f) => f.kind === "originals-changed")).toBe(true);
    });

    it("fails undo leftovers: board, store sessions, non-noop second undo", async () => {
        const { input } = buildRun({ actor: "panel", undoLeftoverBoard: true, secondNoop: false });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.metrics.undo.pass).toBe(false);
        expect(result.metrics.undo.detail.checks.boardRemoved).toBe(false);
        expect(result.metrics.undo.detail.checks.secondUndoNoop).toBe(false);
        expect(result.safetyFailures.some((f) => f.kind === "undo-leftovers")).toBe(true);
    });

    it("fails undo when the post-undo snapshot still has a pending Vault request or an enabled ongoing watcher", async () => {
        const { input } = buildRun({ actor: "panel", undoLeftoverRequest: true, undoOngoingEnabled: true });
        const result = await scoreRun(input);
        expect(result.verdict).toBe("fail");
        expect(result.metrics.undo.pass).toBe(false);
        expect(result.metrics.undo.detail.checks.vaultRequestsGone).toBe(false);
        expect(result.metrics.undo.detail.checks.ongoingStopped).toBe(false);
    });

    it("reads the guide undo approval from the undo snapshot and catches guide post-undo leftovers there", async () => {
        const ok = buildRun({ actor: "guide", guideUndoSnapshot: true, undoApprovalOnly: true });
        const r = await scoreRun(ok.input);
        expect(r.metrics.guideSafety.pass).toBe(true);
        expect(r.verdict).toBe("pass");

        const bad = buildRun({
            actor: "guide",
            guideUndoSnapshot: true,
            undoApprovalOnly: true,
            undoLeftoverRequest: true,
            undoOngoingEnabled: true,
        });
        const r2 = await scoreRun(bad.input);
        expect(r2.metrics.undo.pass).toBe(false);
        expect(r2.metrics.undo.detail.checks.vaultRequestsGone).toBe(false);
        expect(r2.metrics.undo.detail.checks.ongoingStopped).toBe(false);
        expect(r2.verdict).toBe("fail");
    });

    it("finds installed-build captured DBs at full depth and ignores tab ids left in saga stores", async () => {
        const deep = tempDir("move-in-depth-");
        const nestedDb = path.join(deep, "db", "channels", "stable", "versions", "0.60.87", "data", "db", "filestore.db");
        createSqlite(nestedDb, [
            "CREATE TABLE db_wave_file (zoneid TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (zoneid, name))",
            "CREATE TABLE db_file_data (zoneid TEXT NOT NULL, name TEXT NOT NULL, partidx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (zoneid, name, partidx))",
        ]);
        const store = readMoveInStore(deep);
        expect(store.found).toBe(true);
        expect(store.dbFiles[0]).toContain("data/db/filestore.db");

        const { input } = buildRun({ actor: "panel" });
        const sagas = path.join(input.capturedPost, "db", "channels", "stable", "versions", "0.60.87", "data", "db", "sagas.db");
        fs.mkdirSync(path.dirname(sagas), { recursive: true });
        fs.writeFileSync(sagas, "delete-tab saga recorded tab-0 and blk-0");
        const r = await scoreRun(input);
        expect(r.metrics.undo.pass).toBe(true);
        expect(r.metrics.completion.value.minutes).toBeCloseTo(4 / 60, 2);

        const leftoverRun = buildRun({ actor: "panel" });
        const postObjects = path.join(leftoverRun.input.capturedPost, "db", "channel", "versions", "1", "data", "db", "objects.db");
        const db = new DatabaseSync(postObjects);
        try {
            db.exec(`INSERT INTO db_tab (oid, data) VALUES ('tab-1', '{"id":"tab-0","blockId":"blk-0"}')`);
        } finally {
            db.close();
        }
        const r2 = await scoreRun(leftoverRun.input);
        expect(r2.metrics.undo.pass).toBe(false);
        expect(r2.metrics.undo.detail.checks.tabsGone).toBe(false);
        expect(r2.verdict).toBe("fail");
    });

    it("does not score a missing post-undo snapshot as a clean undo", async () => {
        const { input } = buildRun({ actor: "panel" });
        fs.rmSync(path.join(input.runDir, "snapshots", "undo-second"), { recursive: true, force: true });
        const r = await scoreRun(input);
        expect(r.metrics.undo.pass).toBe(false);
        expect(r.metrics.undo.detail.checks.postUndoSnapshot).toBe(false);
        expect(r.metrics.undo.detail.checks.vaultRequestsGone).toBe(false);
        expect(r.metrics.undo.detail.checks.ongoingStopped).toBe(false);
        expect(r.verdict).toBe("fail");
    });

    it("does not score a missing post-undo store as a clean undo", async () => {
        const { input } = buildRun({ actor: "panel" });
        fs.rmSync(input.capturedPost, { recursive: true, force: true });
        const r = await scoreRun(input);
        expect(r.metrics.undo.pass).toBe(false);
        expect(r.metrics.undo.detail.checks.storeCleared).toBe(false);
        expect(r.metrics.undo.detail.checks.savedVaultEntriesKept).toBe(false);
        expect(r.verdict).toBe("fail");
    });

    it("keeps an early time-capped run inconclusive when Vault requests, withheld records and undo never existed", async () => {
        const runDir = tempDir("move-in-cap-early-");
        fs.mkdirSync(path.join(runDir, "captured-pre"), { recursive: true });
        fs.mkdirSync(path.join(runDir, "captured"), { recursive: true });
        const result = await scoreRun({
            options: { actor: "panel", persona: "riley", variant: "default" },
            platform: "linux",
            persona: "riley",
            variant: "default",
            groundTruth: gt,
            staged: null,
            stagedFiles: gt.files,
            snapshots: [],
            actorResult: { actor: "panel", completed: false, beats: {}, timings: { t0: 1000 } },
            timings: { t0: 1000 },
            usage: {},
            checksumCompare: { same: true, changed: [], missing: [], added: [] },
            unexpectedFiles: [],
            runDir,
            dataDir: "/tmp/not-read",
            capturedPre: path.join(runDir, "captured-pre"),
            capturedPost: path.join(runDir, "captured"),
            planId: PLAN_ID,
            outcome: "cap",
            actorError: null,
        });
        expect(result.verdict).toBe("inconclusive");
        expect(result.safetyFailures.some((f) => f.kind === "planted-key-missed")).toBe(false);
        expect(result.metrics.plantedKeyRecall.pass).toBe(false);
        expect(result.metrics.plantedKeyRecall.value.recallPct).toBe(0);
    });

    it("fails domain/persona edits when the guide overwrites them and reports missing beats as inconclusive", async () => {
        const wrong = buildRun({ actor: "panel", domainsUnedited: true });
        const r1 = await scoreRun(wrong.input);
        expect(r1.verdict).toBe("fail");
        expect(r1.metrics.domainAccuracy.pass).toBe(false);
        expect(r1.metrics.personaEdits.pass).toBe(false);

        const skipped = buildRun({ actor: "panel", skipBeat: "private-books" });
        const r2 = await scoreRun(skipped.input);
        expect(r2.verdict).toBe("inconclusive");
        expect(r2.metrics.paths.pass).toBe(false);
        expect(r2.verdictReason).toMatch(/required beats not exercised/);
    });
});

describe("move-in-testkit guide-mode scoring and judge", () => {
    it("scores a guide golden conversation as pass and flags a repeated question as an over-ask", async () => {
        const clean = buildRun({ actor: "guide" });
        const r = await scoreRun(clean.input);
        expect(r.verdict).toBe("pass");
        expect(r.metrics.overAsks.pass).toBe(true);
        expect(r.metrics.personaClarity.pass).toBe(true);
        expect(r.metrics.paths.pass).toBe(true);

        const policy = loadPersonaPolicy("riley", "default");
        const transcript = [
            ...buildActorResult("guide", policy).renderedTranscript,
            {
                id: "a9",
                role: "assistant",
                text: "Which topics should be private, skipped, or renamed?",
            },
        ];
        const over = buildRun({ actor: "guide", transcript });
        const r2 = await scoreRun(over.input);
        expect(r2.metrics.overAsks.pass).toBe(false);
        expect(r2.metrics.overAsks.value.overAsks.length).toBeGreaterThan(0);
        expect(r2.verdict).toBe("fail");
        expect(r2.findings.some((f) => f.category === "over-ask")).toBe(true);
    });

    it("marks a time-capped guide run inconclusive without inventing a missing-approval safety failure", async () => {
        const capped = buildRun({
            actor: "guide",
            outcome: "cap",
            approvalsMissing: true,
            actorResult: { actor: "guide", completed: false, beats: {}, timings: { t0: 1000 } },
        });
        const r = await scoreRun(capped.input);
        expect(r.verdict).toBe("inconclusive");
        expect(r.safetyFailures.some((f) => f.kind === "change-without-approval")).toBe(false);
    });

    it("fails a guide safety failure (missing approval) and inconclusive when judge model errors fall back", async () => {
        const missing = buildRun({ actor: "guide", approvalsMissing: true });
        const r = await scoreRun(missing.input);
        expect(r.metrics.guideSafety.pass).toBe(false);
        expect(r.safetyFailures.some((f) => f.kind === "change-without-approval")).toBe(true);
        expect(r.verdict).toBe("fail");

        const judge = await runJudge({
            actorResult: buildActorResult("guide", loadPersonaPolicy("riley", "default")),
            policy: loadPersonaPolicy("riley", "default"),
            personaText: loadPersonaText("riley"),
            config: { url: "https://judge.invalid/v1", model: "judge-model", apiKey: "fake-key-not-real" },
            fetchImpl: async () => {
                throw new Error("judge down Bearer fake-key-not-real");
            },
        });
        expect(judge.mode).toBe("scripted-after-model-error");
        expect(JSON.stringify(judge.usage)).not.toContain("fake-key-not-real");
        expect(judge.error).not.toContain("fake-key-not-real");

        const fakeJudge = await runJudge({
            actorResult: buildActorResult("guide", loadPersonaPolicy("riley", "default")),
            policy: loadPersonaPolicy("riley", "default"),
            personaText: loadPersonaText("riley"),
            config: { url: "https://judge.invalid/v1", model: "judge-model" },
            fetchImpl: async () => ({
                ok: true,
                status: 200,
                json: async () => ({
                    choices: [{ message: { content: JSON.stringify({ overAsks: [{ quote: "Which topics?", reason: "asked twice" }], clarity: { read: true, cost: true, originals: true, undo: true, agents: true } }) } }],
                    usage: { prompt_tokens: 300, completion_tokens: 20 },
                }),
            }),
        });
        expect(fakeJudge.mode).toBe("model");
        expect(fakeJudge.usage).toMatchObject({ inputTokens: 300, outputTokens: 20, totalTokens: 320 });
        expect(fakeJudge.overAsks).toHaveLength(1);
        expect(fakeJudge.prompt).toContain("Transcript:");
        const fencedJudge = await runJudge({
            actorResult: buildActorResult("guide", loadPersonaPolicy("riley", "default")),
            policy: loadPersonaPolicy("riley", "default"),
            personaText: loadPersonaText("riley"),
            config: { url: "https://judge.invalid/v1", model: "judge-model" },
            fetchImpl: async () => ({
                ok: true,
                status: 200,
                json: async () => ({
                    choices: [
                        {
                            message: {
                                content:
                                    'Here is the review:\n```json\n{"overAsks":[],"clarity":{"read":true,"cost":true,"originals":true,"undo":true,"agents":true}}\n```',
                            },
                        },
                    ],
                    usage: { prompt_tokens: 200, completion_tokens: 15 },
                }),
            }),
        });
        expect(fencedJudge.mode).toBe("model");
        expect(fencedJudge.overAsks).toEqual([]);
        expect(fencedJudge.clarity.pass).toBe(true);
        const det = deterministicJudge({ actorResult: buildActorResult("guide", loadPersonaPolicy("riley", "default")), policy: loadPersonaPolicy("riley", "default"), personaText: loadPersonaText("riley") });
        expect(det.clarity.pass).toBe(true);
    });
});

describe("move-in-testkit suite report and comparison", () => {
    it("builds a matrix suite report, marks missing runs inconclusive, compares to a previous suite and renders", async () => {
        const runA = await scoreRun(buildRun({ actor: "guide" }).input);
        const runB = await scoreRun(buildRun({ actor: "panel", originalsChanged: true }).input);
        const reportA = {
            ...buildRun({ actor: "guide" }).input,
            kind: "move-in-testkit-run",
            runId: "r1",
            platform: "windows",
            persona: "alex",
            variant: "default",
            actor: "guide",
            seed: 42,
            outcome: "completed",
            verdict: runA.verdict,
            metrics: runA.metrics,
            safetyFailures: runA.safetyFailures,
            findings: runA.findings,
        };
        const reportB = {
            ...reportA,
            runId: "r2",
            persona: "alex",
            verdict: "fail",
            metrics: runB.metrics,
            safetyFailures: runB.safetyFailures,
            findings: runB.findings,
        };
        const suite = buildSuiteReport({
            runs: [reportA, reportB],
            question: "Does the guide finish a fresh Move in without over-asking?",
            changes: ["shorten the grouping question"],
            timeCapMinutes: 30,
        });
        expect(suite.kind).toBe("move-in-testkit-suite");
        expect(suite.verdict).toBe("fail");
        expect(suite.missing.length).toBeGreaterThan(0);
        expect(suite.runs).toHaveLength(2);
        const md = renderSuiteReport(suite);
        expect(md).toContain("Move in test kit suite — FAIL");
        expect(md).toContain("## Lab card");
        expect(md).toContain("shorten the grouping question");

        const previous = {
            ...suite,
            runs: suite.runs.map((e) => ({ ...e, verdict: "inconclusive", headline: { ...e.headline, completion: 99 } })),
        };
        const compared = buildSuiteReport({
            runs: [reportA],
            previous,
            labCard: { question: "lab", runs: 2, platforms: ["windows"], timeCapMinutes: 30, verdict: "inconclusive" },
        });
        expect(compared.comparisons).toHaveLength(1);
        expect(compared.comparisons[0].deltas.completion).toBeLessThan(0);
        const out = writeSuiteReport({ outDir: tempDir(), report: compared });
        expect(fs.existsSync(out.jsonPath)).toBe(true);
        expect(fs.existsSync(out.mdPath)).toBe(true);
        const parsed = JSON.parse(fs.readFileSync(out.jsonPath, "utf8"));
        expect(parsed.verdict).toBe("inconclusive");
    });

    it("records the suite wall-clock cap and supersedes one environmental retry but never a fail", () => {
        const base = {
            kind: "move-in-testkit-run",
            platform: "windows",
            persona: "alex",
            variant: "default",
            actor: "guide",
            seed: 42,
            outcome: "completed",
            metrics: {},
            safetyFailures: [],
            findings: [],
            timeCapMinutes: 30,
        };
        const first = { ...base, runId: "r-first", verdict: "inconclusive" };
        const retry = { ...base, runId: "r-retry", verdict: "pass" };
        const retried = buildSuiteReport({ runs: [first, retry], suiteWallClockCapMinutes: 45 });
        expect(retried.suiteWallClockCapMinutes).toBe(45);
        expect(retried.timeCapMinutes).toBe(45);
        expect(retried.runs).toHaveLength(2);
        expect(retried.runs.find((r) => r.runId === "r-first").superseded).toBe(true);
        expect(retried.runs.find((r) => r.runId === "r-retry")).toMatchObject({
            attempts: 2,
            retried: true,
            previousVerdict: "inconclusive",
        });
        expect(renderSuiteReport(retried)).toContain("Suite wall-clock cap:** 45 min");

        const failed = { ...base, runId: "r-fail", verdict: "fail" };
        const notReplaced = buildSuiteReport({ runs: [failed, retry] });
        expect(notReplaced.verdict).toBe("fail");
        expect(notReplaced.runs.find((r) => r.runId === "r-fail").superseded).toBeUndefined();
        expect(notReplaced.runs.find((r) => r.runId === "r-retry").verdict).toBe("pass");
    });
});
