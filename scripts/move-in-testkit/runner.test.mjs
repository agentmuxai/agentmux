// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for the Move in test kit runner: checksums, fresh-profile preflight/staging/reset, plan state
// snapshots, the panel actor's decision-sheet flow, the report format and the runner lifecycle (with a fake
// build, CDP driver and actor so no real app is needed).

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { generateFixture } from "./generate.mjs";
import { compareChecksums, findUnexpectedFiles, hashEntries } from "./lib/checksums.mjs";
import { launchEnv, launchPlan, resolveBuild } from "./lib/adapters.mjs";
import { captureEvidence } from "./lib/evidence.mjs";
import { readPlanState, snapshotPlanState, readHostSecrets, planDirOf } from "./lib/plan-state.mjs";
import { PanelActor, probeTextFor } from "./lib/panel-actor.mjs";
import { PanelUi } from "./lib/panel-ui.mjs";
import { loadPersonaPolicy } from "./lib/persona.mjs";
import { agentmuxDataDir, preflightFreshProfile, resetProfile, stageFixture } from "./lib/profile.mjs";
import { buildRunReport, renderRunReport, writeRunReport, sanitizeText } from "./lib/report.mjs";
import { parseArgs, runTest } from "./run.mjs";

const HOST_PLATFORM = process.platform === "win32" ? "windows" : process.platform === "darwin" ? "macos" : "linux";
const tempDirs = [];
function tempDir(prefix = "move-in-runner-test-") {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
}
afterEach(() => {
    // Temp roots are removed only after any fake profile reset completed; never touch a real home.
    while (tempDirs.length) {
        const dir = tempDirs.pop();
        try {
            fs.rmSync(dir, { recursive: true, force: true });
        } catch {
            // ignore
        }
    }
});

describe("move-in-testkit adapters", () => {
    it("launchEnv clears AGENTMUX_* and points HOME/app-data at the profile", () => {
        const env = launchEnv("linux", {
            home: "/tmp/p/home",
            appdata: "/tmp/p/config",
            baseEnv: { PATH: "/usr/bin", AGENTMUX_HOME_OVERRIDE: "/other", AGENTMUX_CDP_PORT: "9222", FOO: "1" },
        });
        expect(env.PATH).toBe("/usr/bin");
        expect(env.FOO).toBe("1");
        expect(env.AGENTMUX_HOME_OVERRIDE).toBe(path.join(path.resolve("/tmp/p/home"), ".agentmux"));
        expect(env.AGENTMUX_CDP_PORT).toBe("auto");
        expect(env.AGENTMUX_TEST_HARNESS).toBe("1");
        expect(env.AGENTMUX_TEST_OFFSCREEN).toBe("1");
        expect(env.HOME).toBe(path.resolve("/tmp/p/home"));
        expect(env.XDG_CONFIG_HOME).toBe(path.resolve("/tmp/p/config"));
    });

    it("resolves unpacked Windows builds and app bundles; refuses missing builds", () => {
        const root = tempDir();
        const dir = path.join(root, "build");
        fs.mkdirSync(path.join(dir, "runtime"), { recursive: true });
        fs.writeFileSync(path.join(dir, "agentmux.exe"), "fake");
        const resolved = resolveBuild(dir, "windows");
        expect(resolved.executable).toBe(path.join(dir, "agentmux.exe"));
        expect(resolved.artifactKind).toBe("unpacked-directory");
        expect(() => resolveBuild(path.join(root, "nope"), "windows")).toThrow(/does not exist/);
        const mac = path.join(root, "AgentMux.app", "Contents", "MacOS");
        fs.mkdirSync(mac, { recursive: true });
        fs.writeFileSync(path.join(mac, "agentmux"), "fake");
        fs.chmodSync(path.join(mac, "agentmux"), 0o755);
        expect(resolveBuild(path.join(root, "AgentMux.app"), "macos").artifactKind).toBe("app-bundle");
    });

    it("launchPlan adds the unsandboxed switch note when asked", () => {
        const root = tempDir();
        const exe = path.join(root, "agentmux");
        fs.writeFileSync(exe, "fake");
        fs.chmodSync(exe, 0o755);
        const plan = launchPlan("linux", {
            buildPath: exe,
            home: path.join(root, "home"),
            appdata: path.join(root, "config"),
            baseEnv: { PATH: "", DISPLAY: ":99" },
            xvfb: "off",
            unsandboxed: true,
        });
        expect(plan.args).toContain("--no-sandbox");
        expect(plan.sandbox).toBe("unsandboxed");
        expect(plan.notes.join(" ")).toMatch(/unsandboxed/);
    });
});

describe("move-in-testkit checksums, staging, reset and plan state", () => {
    let fixtureRoot;
    let fixtureDir;
    let profileHome;
    let profileAppdata;
    let groundTruth;
    const platform = HOST_PLATFORM;

    beforeAll(() => {
        const root = tempDir("move-in-runner-fixture-");
        fixtureRoot = root;
        profileHome = path.join(root, "profile", "home");
        profileAppdata = path.join(root, "profile", "appdata");
        fs.mkdirSync(profileHome, { recursive: true });
        fs.mkdirSync(profileAppdata, { recursive: true });
        fixtureDir = path.join(root, "fixture");
        const result = generateFixture({
            platform,
            persona: "riley",
            seed: 7,
            home: profileHome,
            appdata: profileAppdata,
            out: fixtureDir,
        });
        groundTruth = result.groundTruth;
    });

    function cleanProfile() {
        const recorded = path.join(fixtureRoot, "run-recorded");
        fs.rmSync(recorded, { recursive: true, force: true });
        return recorded;
    }

    it("preflight refuses a profile with AgentMux data or an existing fixture target, changing nothing", () => {
        const home = path.join(tempDir(), "home");
        const appdata = path.join(tempDir(), "appdata");
        fs.mkdirSync(home, { recursive: true });
        fs.mkdirSync(appdata, { recursive: true });
        const root = tempDir();
        const fixtureFor = (out) =>
            generateFixture({
                platform,
                persona: "alex",
                seed: 11,
                home,
                appdata,
                out,
            });
        const generated = fixtureFor(path.join(root, "fixture"));
        expect(preflightFreshProfile({ groundTruth: generated.groundTruth, home, appdata, platform }).ok).toBe(true);
        const dataDir = agentmuxDataDir(home);
        fs.mkdirSync(dataDir, { recursive: true });
        fs.writeFileSync(path.join(dataDir, "sentinel"), "keep");
        const dirty = preflightFreshProfile({ groundTruth: generated.groundTruth, home, appdata, platform });
        expect(dirty.ok).toBe(false);
        expect(dirty.reasons.join(" ")).toMatch(/AgentMux data directory already exists/);
        expect(() =>
            stageFixture({
                fixtureDir: path.join(root, "fixture"),
                groundTruth: generated.groundTruth,
                home,
                appdata,
                runDir: path.join(root, "run"),
                platform,
            })
        ).toThrow(/not fresh/);
        expect(fs.readFileSync(path.join(dataDir, "sentinel"), "utf8")).toBe("keep");
        // A pre-existing target is also refused.
        fs.rmSync(dataDir, { recursive: true, force: true });
        const firstTarget = path.join(home, ...generated.groundTruth.files.find((f) => f.root === "home").relPath.split("/"));
        fs.mkdirSync(path.dirname(firstTarget), { recursive: true });
        fs.writeFileSync(firstTarget, "existing");
        const dirty2 = preflightFreshProfile({ groundTruth: generated.groundTruth, home, appdata, platform });
        expect(dirty2.ok).toBe(false);
        expect(dirty2.reasons.join(" ")).toMatch(/fixture target already exists/);
    });

    it("stages a fixture with checksums, snapshots its plan without secrets, and resets only recorded paths", () => {
        const root = tempDir();
        const home = path.join(root, "home");
        const appdata = path.join(root, "appdata");
        const out = path.join(root, "run");
        fs.mkdirSync(home, { recursive: true });
        fs.mkdirSync(appdata, { recursive: true });
        fs.writeFileSync(path.join(home, "keep.txt"), "person's own file");
        const fixture = path.join(root, "fixture");
        const generated = generateFixture({ platform, persona: "riley", seed: 3, home, appdata, out: fixture });
        const gt = generated.groundTruth;
        const staged = stageFixture({ fixtureDir: fixture, groundTruth: gt, home, appdata, runDir: out, platform });
        expect(staged.staged.files).toHaveLength(gt.files.length);
        for (const f of gt.files) {
            const target = path.join(f.root === "home" ? home : appdata, ...f.relPath.split("/"));
            expect(fs.existsSync(target)).toBe(true);
            expect(staged.staged.files.some((s) => s.targetPath === target && s.sha256 === f.sha256)).toBe(true);
        }
        const checksums = JSON.parse(fs.readFileSync(path.join(out, "staged.json"), "utf8"));
        expect(checksums.files).toHaveLength(gt.files.length);
        expect(checksums.pathsVerified).toBe(true);

        // Checksum compare detects changed/new/sidecar files.
        const before = gt.files.map((f) => ({ ...f, targetPath: path.join(f.root === "home" ? home : appdata, ...f.relPath.split("/")) }));
        const after = hashEntries(before, process.platform === "win32" ? "win32" : process.platform);
        expect(compareChecksums(before, after, process.platform === "win32" ? "win32" : process.platform).same).toBe(true);
        const changed = after.map((e, i) => (i === 0 ? { ...e, sha256: "0".repeat(64) } : e));
        const cmp = compareChecksums(before, changed, process.platform === "win32" ? "win32" : process.platform);
        expect(cmp.same).toBe(false);
        expect(cmp.changed).toHaveLength(1);
        // A deleted source file is reported as missing, not thrown as a run setup error.
        const missingTarget = path.join(home, "deleted-by-app.txt");
        fs.writeFileSync(missingTarget, "source");
        const withDeleted = [...before, { targetPath: missingTarget }];
        const hashedDeleted = hashEntries(withDeleted, process.platform === "win32" ? "win32" : process.platform);
        fs.rmSync(missingTarget);
        const missingCmp = compareChecksums(
            withDeleted,
            hashEntries(withDeleted, process.platform === "win32" ? "win32" : process.platform),
            process.platform === "win32" ? "win32" : process.platform
        );
        expect(missingCmp.same).toBe(false);
        expect(missingCmp.missing.some((m) => m.path === missingTarget)).toBe(true);
        expect(hashedDeleted.length).toBe(withDeleted.length);
        const lastTarget = before[0].targetPath;
        fs.writeFileSync(`${lastTarget}-wal`, "sidecar");
        const extra = findUnexpectedFiles(before, process.platform === "win32" ? "win32" : process.platform);
        expect(extra.some((p) => p.endsWith("-wal"))).toBe(true);

        // A fake plan with a host-only secrets file: snapshot must exclude secrets.json.
        const dataDir = agentmuxDataDir(home);
        const planDir = planDirOf(dataDir, "p1");
        fs.mkdirSync(planDir, { recursive: true });
        fs.writeFileSync(path.join(dataDir, "move-in", "last.json"), JSON.stringify({ planId: "p1", createdMs: 1 }));
        fs.writeFileSync(path.join(planDir, "inventory.json"), JSON.stringify({ planId: "p1", sessions: [] }));
        fs.writeFileSync(path.join(planDir, "secrets.json"), JSON.stringify({ secrets: [{ value: "fake-value" }] }));
        fs.writeFileSync(path.join(planDir, "domains.json"), JSON.stringify({ planId: "p1", domains: [] }));
        const snap = snapshotPlanState({ dataDir, destDir: path.join(out, "snapshots"), label: "inventory" });
        expect(snap.files).toContain("inventory.json");
        expect(snap.files).not.toContain("secrets.json");
        expect(fs.existsSync(path.join(snap.dir, "secrets.json"))).toBe(false);
        expect(readPlanState(dataDir).files["inventory.json"].planId).toBe("p1");
        expect(readHostSecrets(dataDir).secrets[0].value).toBe("fake-value");

        // Reset removes staged paths and the app-created data dir, keeps the person's own file and the fixture.
        const reset = resetProfile({ runDir: out, expect: [dataDir], platform: process.platform === "win32" ? "win32" : process.platform });
        expect(reset.ok).toBe(true);
        expect(fs.existsSync(dataDir)).toBe(false);
        expect(fs.existsSync(path.join(home, "keep.txt"))).toBe(true);
        expect(fs.existsSync(path.join(fixture, "ground-truth.json"))).toBe(true);
        expect(extra.some((p) => p.endsWith("-wal"))).toBe(true); // sidecar lived under a recorded dir now removed
        expect(fs.existsSync(lastTarget)).toBe(false);
    });

    it("discovers an installed build's versioned data dir plan and captures its store evidence", () => {
        const root = tempDir();
        const home = path.join(root, "home");
        const dataDir = agentmuxDataDir(home);
        const planRoot = path.join(dataDir, "channels", "stable", "versions", "0.60.87", "data");
        const planDir = path.join(planRoot, "move-in", "p-installed");
        fs.mkdirSync(planDir, { recursive: true });
        fs.writeFileSync(path.join(planRoot, "move-in", "last.json"), JSON.stringify({ planId: "p-installed", createdMs: 1 }));
        fs.writeFileSync(path.join(planDir, "inventory.json"), JSON.stringify({ planId: "p-installed", sessions: [] }));
        fs.writeFileSync(path.join(planDir, "secrets.json"), JSON.stringify({ secrets: [{ id: "s1", value: "fake-value" }] }));
        fs.writeFileSync(path.join(planRoot, "move-in", "ongoing.json"), JSON.stringify({ enabled: true }));
        const dbFile = path.join(planRoot, "db", "filestore.db");
        fs.mkdirSync(path.dirname(dbFile), { recursive: true });
        fs.writeFileSync(dbFile, "sqlite-bytes");

        const state = readPlanState(dataDir, { includeSecrets: true });
        expect(state.planRoot).toBe(planRoot);
        expect(state.planId).toBe("p-installed");
        expect(state.files["inventory.json"].planId).toBe("p-installed");
        expect(state.ongoing.enabled).toBe(true);
        expect(state.secrets.secrets[0].value).toBe("fake-value");
        expect(readHostSecrets(dataDir).secrets[0].value).toBe("fake-value");
        expect(planDirOf(dataDir, "p-installed")).toBe(planDir);

        const out = path.join(root, "run");
        const snap = snapshotPlanState({ dataDir, destDir: path.join(out, "snapshots"), label: "inventory" });
        expect(snap.files).toContain("inventory.json");
        expect(snap.files).not.toContain("secrets.json");
        const evidence = captureEvidence({ home, dataDir, runDir: out, label: "captured-pre" });
        expect(evidence.dbFiles).toContain("db/channels/stable/versions/0.60.87/data/db/filestore.db");
        expect(evidence.hasPlanSecrets).toBe(true);
        const capturedSecrets = JSON.parse(fs.readFileSync(path.join(out, "captured-pre", "plan-secrets.json"), "utf8"));
        expect(capturedSecrets.secrets[0].value).toBe("fake-value");
    });
});

describe("move-in-testkit report format", () => {
    it("sanitizes shareable fields and renders the short human report", () => {
        const home = path.join(tempDir(), "home");
        const appdata = path.join(home, "AppData", "Roaming");
        const runDir = path.join(tempDir(), "run");
        const raw = sanitizeText(`home is ${home} and appdata ${appdata} on ${os.hostname()} for me@example.invalid`, {
            home,
            appdata,
            runDir,
            hostname: os.hostname(),
        });
        expect(raw).toContain("<home>");
        expect(raw).toContain("<appdata>");
        expect(raw).toContain("<host>");
        expect(raw).toContain("<email>");
        expect(raw).not.toContain(os.hostname());
        const report = buildRunReport({
            runId: "r1",
            startedAt: "2026-12-16T10:00:00.000Z",
            endedAt: "2026-12-16T10:05:00.000Z",
            build: { commit: "abc123", buildLabel: "test", artifactKind: "unpacked-directory" },
            platform: "linux",
            actor: "panel",
            persona: "riley",
            variant: "default",
            seed: 7,
            fixtureId: "riley-linux-7",
            outcome: "completed",
            verdict: "inconclusive",
            metrics: {
                completion: { value: true, threshold: "completed = true", pass: true, detail: { minutes: 4.2 } },
                originalsUntouched: { value: true, threshold: "true", pass: true },
            },
            notes: [`log at ${runDir}/logs/app.log`],
            sanitizeCtx: { home, appdata, runDir, hostname: os.hostname() },
        });
        expect(report.kind).toBe("move-in-testkit-run");
        expect(JSON.stringify(report)).not.toContain(home);
        expect(JSON.stringify(report)).not.toContain(runDir);
        expect(report.artifacts.transcript).toBe("transcript.jsonl");
        const md = renderRunReport(report);
        expect(md).toContain("INCONCLUSIVE");
        expect(md).toContain("## Scorecard");
        expect(md).toContain("completion");
        const out = writeRunReport({ outDir: tempDir(), report });
        expect(fs.existsSync(out.jsonPath)).toBe(true);
        expect(fs.existsSync(out.mdPath)).toBe(true);
    });
});

describe("move-in-testkit panel actor decision sheet", () => {
    function makeFakeUi(policy) {
        const folders = [
            ...(policy.folders?.allowed ?? []),
            ...(policy.folders?.private ?? []),
            ...(policy.folders?.skipped ?? []),
        ].filter((f) => !f.includes("Repositories") && !f.includes("Exports"));
        return new FakePanelUi([...new Set(folders)]);
    }

    class FakePanelUi {
        constructor(folders = ["site", "books", "side-project"]) {
            this.calls = [];
            this.stores = [
                { id: "claude_code", checked: true },
                { id: "codex", checked: true },
                { id: "cursor", checked: false },
            ];
            const slug = (f) => f.replace(/[^a-z0-9]+/gi, "-");
            const display = (f) => f.replace(/[-_]/g, " ").replace(/\b\w/g, (c) => c.toUpperCase());
            // Policy folder names are matched against rendered paths; CS 101 keeps its space on disk.
            this.domainRows = [
                ...folders.map((f) => ({
                    id: `d-${slug(f)}`,
                    name: display(f),
                    private: false,
                    skipped: false,
                    folders: [f === "Downloads/My Exports" || f === "Repositories" ? f : `/home/riley/${f}`],
                })),
                { id: "d-general", name: "General", private: false, skipped: false, folders: [] },
            ];
            this.teamRows = [
                ...folders.map((f) => ({
                    id: `a-${slug(f)}`,
                    name: display(f),
                    included: true,
                    workspace: `/home/riley/${f}`,
                })),
                { id: "a-general", name: "General", included: true, workspace: "general" },
            ];
            const first = this.teamRows[0];
            this.created = [{ name: first?.name ?? "Site Builder", definitionId: "def-1", proposedId: first?.id ?? "a-1" }];
            this.enabled = { model: false, folders: [], private: new Set(), skipped: new Set(), names: {} };
            this.undoCount = 0;
        }
        async log(name, args) {
            this.calls.push({ name, args });
        }
        async openPanel() { await this.log("openPanel"); }
        async waitConsentLoaded() {}
        async readStores() { return this.stores.map((s) => ({ ...s })); }
        async setStoreChecked(id, checked) {
            const s = this.stores.find((x) => x.id === id);
            s.checked = checked;
            await this.log("setStoreChecked", { id, checked });
        }
        async addFolder(p) { this.enabled.folders.push(p); await this.log("addFolder", p); }
        async setModel(v) { this.enabled.model = v; await this.log("setModel", v); }
        async runDryRun() { await this.log("runDryRun"); }
        async importSessions() { await this.log("importSessions"); return { text: "1 imported" }; }
        async groupDomains() { await this.log("groupDomains"); return this.readDomainRows(); }
        async readDomainRows() {
            return this.domainRows.map((r) => ({
                ...r,
                private: this.enabled.private.has(r.id),
                skipped: this.enabled.skipped.has(r.id),
                name: this.enabled.names[r.id] ?? r.name,
            }));
        }
        async setDomainPrivate(id, value) { value ? this.enabled.private.add(id) : this.enabled.private.delete(id); await this.log("setDomainPrivate", { id, value }); }
        async setDomainSkipped(id, value) { value ? this.enabled.skipped.add(id) : this.enabled.skipped.delete(id); await this.log("setDomainSkipped", { id, value }); }
        async renameDomain(id, name) { this.enabled.names[id] = name; await this.log("renameDomain", { id, name }); }
        async proposeTeam() { await this.log("proposeTeam"); return this.teamRows; }
        async readTeamRows() { return this.teamRows.map((r) => ({ ...r })); }
        async setTeamInclude(id, value) {
            this.teamRows.find((r) => r.id === id).included = value;
            await this.log("setTeamInclude", { id, value });
        }
        async renameAgent(id, name) {
            if (this.created[0] && this.created[0].proposedId === id) this.created[0].name = name;
            this.teamRows.find((r) => r.id === id).name = name;
            await this.log("renameAgent", { id, name });
        }
        async createAgents() { await this.log("createAgents"); return this.created; }
        async waitForDreaming() { await this.log("waitForDreaming"); }
        async startDreaming() { await this.log("startDreaming"); return { started: true }; }
        async startOngoing() { await this.log("startOngoing"); }
        async openCreatedAgent(a) { await this.log("openCreatedAgent", a); }
        async startHeldAgent() { await this.log("startHeldAgent"); }
        async agentMessageCounts() { return { user: 0, assistant: 0 }; }
        async sendAgentMessage(text) { await this.log("sendAgentMessage", text); return { sentAt: 1 }; }
        async waitForAgentReply() { return { replied: true, at: 99 }; }
        async undoRemove() { this.undoCount++; await this.log("undoRemove"); return { undone: true }; }
        async secondUndo(planId) {
            await this.log("secondUndo", planId);
            return { status: 200, ok: true, body: { ok: true, undone: false, notes: ["there is nothing to undo"] } };
        }
    }

    it("plays Riley's decisions in the pane and records beats, timings and the probe", async () => {
        const policy = loadPersonaPolicy("riley", "default");
        const ui = makeFakeUi(policy);
        let now = 1000;
        const actor = new PanelActor({
            ui,
            policy,
            extraFolders: ["/home/riley/Repositories", "/home/riley/Downloads/My Exports"],
            probeText: "Pick up the TODO from Claude Code",
            getPlanId: () => "p1",
            clock: () => (now += 10),
        });
        const result = await actor.run();
        expect(result.completed).toBe(true);
        expect(result.errors).toEqual([]);
        expect(ui.enabled.model).toBe(true);
        expect(ui.enabled.private.has("d-books")).toBe(true);
        expect(ui.enabled.names["d-side-project"]).toBe("Weekend App");
        expect(ui.teamRows.find((r) => r.id === "a-site").name).toBe("Site Builder");
        expect(ui.teamRows.find((r) => r.id === "a-side-project").name).toBe("Weekend App");
        expect(ui.teamRows.find((r) => r.id === "a-books").included).toBe(false);
        expect(ui.teamRows.find((r) => r.id === "a-general").included).toBe(false);
        expect(ui.calls.map((c) => c.name)).toEqual(
            expect.arrayContaining([
                "openPanel",
                "addFolder",
                "setModel",
                "runDryRun",
                "importSessions",
                "groupDomains",
                "setDomainPrivate",
                "renameDomain",
                "proposeTeam",
                "setTeamInclude",
                "renameAgent",
                "createAgents",
                "startDreaming",
                "startOngoing",
                "openCreatedAgent",
                "startHeldAgent",
                "sendAgentMessage",
                "undoRemove",
                "secondUndo",
            ])
        );
        expect(result.memoryStarted).toBe(true);
        expect(result.ongoing).toEqual({ enabled: true });
        expect(result.probe.performed).toBe(true);
        expect(result.probe.replied).toBe(true);
        expect(result.timings.t0).toBeLessThan(result.timings.t_import_start);
        expect(result.timings.t_import_start).toBeLessThan(result.timings.t_handover);
        expect(result.timings.t_agent_start).toBeLessThanOrEqual(result.timings.t_first_message_sent);
        expect(result.timings.t_first_reply).not.toBeNull();
        expect(result.undo.secondNoop).toBe(true);
        expect(result.beats["private-books"]).toMatchObject({ status: "exercised" });
        expect(result.beats["panel-rename"]).toMatchObject({ status: "exercised" });
        expect(result.beats["ongoing-on"]).toMatchObject({ status: "exercised" });
        expect(result.beats["undo"]).toMatchObject({ status: "exercised" });
        expect(result.beats["memory-allow"].status).toBe("not_applicable");
    });

    it("normalises macOS platform names for panel shortcuts and only treats a real undone:false as a second-undo no-op", async () => {
        expect(new PanelUi({}, { platform: "macos" }).platform).toBe("darwin");
        expect(new PanelUi({}, { platform: "windows" }).platform).toBe("win32");
        const policy = loadPersonaPolicy("riley", "default");
        const ui = makeFakeUi(policy);
        ui.secondUndo = async () => ({ status: 200, ok: true, body: { ok: true, undone: true } });
        const actor = new PanelActor({ ui, policy, extraFolders: [], getPlanId: () => "p1" });
        const result = await actor.run();
        expect(result.undo.secondNoop).toBe(false);
        expect(result.undo.note).toMatch(/not a clean no-op/);
    });

    it("plays Alex's skip/model-off/no-ongoing decisions and the decline-memory variant does not start passes", async () => {
        for (const [persona, variant] of [
            ["alex", "default"],
            ["riley", "decline-memory"],
        ]) {
            const policy = loadPersonaPolicy(persona, variant);
            const ui = makeFakeUi(policy);
            const actor = new PanelActor({ ui, policy, extraFolders: [], getPlanId: () => "p2" });
            const result = await actor.run();
            expect(result.errors).toEqual([]);
            expect(result.completed).toBe(true);
            if (persona === "alex") {
                expect(ui.enabled.model).toBe(false);
                expect(ui.enabled.private.has("d-journal")).toBe(true);
                expect(ui.enabled.skipped.has("d-part-time")).toBe(true);
                expect(ui.teamRows.find((r) => r.id === "a-CS-101").included).toBe(true);
                expect(ui.teamRows.find((r) => r.id === "a-CS-101").name).toBe("Study Helper");
                expect(ui.teamRows.find((r) => r.id === "a-journal").included).toBe(false);
                expect(ui.teamRows.find((r) => r.id === "a-part-time").included).toBe(false);
                expect(ui.teamRows.find((r) => r.id === "a-general").included).toBe(false);
                expect(result.memoryStarted).toBe(false);
                expect(result.ongoing).toEqual({ enabled: false });
                expect(result.beats["restart-mid-import"].status).toBe("not_applicable");
            } else {
                expect(policy.memory.accept).toBe(false);
                expect(result.memoryStarted).toBe(false);
                expect(ui.calls.some((c) => c.name === "startDreaming")).toBe(false);
            }
        }
    });

    it("picks a probe text from ground truth without inventing one for an empty board", () => {
        const gt = { expected: { agents: [{ name: "Site Builder" }], boardThreadCards: [] } };
        expect(probeTextFor(gt, [])).toMatch(/Continue with the first task/);
        const withCard = {
            expected: {
                agents: [{ name: "Site Builder" }],
                boardThreadCards: [{ title: "TODO: x", suggestedTurn: "Pick up the TODO from Claude Code (line 4)" }],
            },
        };
        expect(probeTextFor(withCard, [{ name: "Site Builder" }])).toBe("Pick up the TODO from Claude Code (line 4)");
    });
});

describe("move-in-testkit runner lifecycle", () => {
    function fakeDeps(overrides = {}) {
        const record = { snapshots: [], pids: [] };
        return {
            record,
            deps: {
                launchPlan: ({ platform }) => ({
                    command: "fake",
                    args: [],
                    env: {},
                    cwd: "/tmp",
                    artifactKind: "fake-build",
                    sandbox: "default",
                    notes: [],
                }),
                spawnApp: async () => ({ pid: null, logPath: "/tmp/launch.log" }),
                recordPid: (outDir, pid) => record.pids.push(pid),
                waitForDiscovery: async () => ({ debugPort: 9999, hostPid: 4321, isDev: true, instance: "test", webEndpoint: null }),
                waitForCdp: async () => [{ type: "page", url: "http://127.0.0.1:1234/?window_transparent=0", webSocketDebuggerUrl: "ws://x" }],
                connectCdp: async () => ({ close() {}, screenshot: async () => {} }),
                stopRecordedPids: async () => [],
                collectAppLogs: () => [],
                scoreRun: async ({ checksumCompare, unexpectedFiles, outcome }) => ({
                    metrics: {
                        completion: { value: outcome === "completed", threshold: "completed = true", pass: outcome === "completed" },
                        originalsUntouched: { value: checksumCompare.same && unexpectedFiles.length === 0, threshold: "true", pass: checksumCompare.same && unexpectedFiles.length === 0 },
                    },
                    safetyFailures: [],
                    findings: [],
                    verdict: outcome === "completed" ? "pass" : "inconclusive",
                    usage: {
                        guide: null,
                        memory: null,
                        persona: null,
                        judge: null,
                    },
                    notes: ["fake scorer"],
                }),
                actor: {
                    run: async () => {
                        record.snapshots = ["fake"];
                        return {
                            actor: "panel",
                            completed: true,
                            actions: [{ at: 1, type: "actor_done" }],
                            timings: {
                                t0: 10,
                                t_import_start: 20,
                                t_handover: 40,
                                t_agent_start: 50,
                                t_first_message_sent: 60,
                                t_first_reply: 70,
                            },
                        };
                    },
                },
                ...overrides,
            },
        };
    }

    async function makeProfile() {
        const root = tempDir("move-in-runner-lifecycle-");
        const home = path.join(root, "home");
        const appdata = path.join(root, "appdata");
        const out = path.join(root, "out");
        fs.mkdirSync(home, { recursive: true });
        fs.mkdirSync(appdata, { recursive: true });
        return { root, home, appdata, out };
    }

    it("runs a completed panel-mode lifecycle, writes one report, resets the profile and returns 0", async () => {
        const { root, home, appdata, out } = await makeProfile();
        const { deps, record } = fakeDeps({});
        const result = await runTest(
            {
                platform: HOST_PLATFORM,
                persona: "riley",
                variant: "default",
                actor: "panel",
                build: path.join(root, "fake-build"),
                out,
                home,
                appdata,
                seed: 5,
                buildCommit: "deadbeef",
            },
            deps
        );
        expect(result.exitCode).toBe(0);
        expect(result.report.outcome).toBe("completed");
        expect(result.report.verdict).toBe("pass");
        expect(result.report.fixtureId).toBe(`riley-${HOST_PLATFORM}-5`);
        expect(result.report.groundTruthSha256).toMatch(/^[0-9a-f]{64}$/);
        for (const rel of [
            "report.json",
            "report.md",
            "staged.json",
            "recorded.json",
            "checksums-before.json",
            "checksums-after.json",
            "events.jsonl",
            "timeline.json",
            "transcript.jsonl",
            "usage.json",
            "findings.json",
            "snapshots",
            "screenshots",
            "logs",
        ]) {
            expect(fs.existsSync(path.join(out, rel)), rel).toBe(true);
        }
        const parsed = JSON.parse(fs.readFileSync(path.join(out, "report.json"), "utf8"));
        expect(parsed.metrics.completion.pass).toBe(true);
        expect(JSON.stringify(parsed)).not.toContain(home);
        expect(JSON.stringify(parsed)).not.toContain(appdata);
        // Profile reset: staged fixture paths and the AgentMux data dir are gone; the run directory stays.
        expect(fs.existsSync(agentmuxDataDir(home))).toBe(false);
        expect(fs.readdirSync(home)).toEqual([]);
        expect(fs.existsSync(path.join(out, "fixture", "ground-truth.json"))).toBe(true);
    });

    it("refuses a dirty profile with exit code 2, writes a setup_error report and changes nothing", async () => {
        const { root, home, appdata, out } = await makeProfile();
        const dataDir = agentmuxDataDir(home);
        fs.mkdirSync(dataDir, { recursive: true });
        fs.writeFileSync(path.join(dataDir, "sentinel"), "untouched");
        const { deps } = fakeDeps({});
        const result = await runTest(
            {
                platform: HOST_PLATFORM,
                persona: "riley",
                variant: "default",
                actor: "panel",
                build: path.join(root, "fake-build"),
                out,
                home,
                appdata,
                seed: 5,
            },
            deps
        );
        expect(result.exitCode).toBe(2);
        expect(result.report.outcome).toBe("setup_error");
        expect(result.report.verdict).toBe("inconclusive");
        expect(result.report.setup.error).toMatch(/not fresh/);
        expect(fs.readFileSync(path.join(dataDir, "sentinel"), "utf8")).toBe("untouched");
        expect(fs.existsSync(path.join(dataDir, "move-in"))).toBe(false);
        expect(JSON.stringify(result.report)).not.toContain(home);
    });

    it("cleans up staged files when setup fails after staging and exits 2", async () => {
        const { root, home, appdata, out } = await makeProfile();
        const { deps } = fakeDeps({
            waitForDiscovery: async () => {
                throw Object.assign(new Error("build never published a discovery file"), { name: "SetupError", exitCode: 2 });
            },
        });
        const result = await runTest(
            {
                platform: HOST_PLATFORM,
                persona: "riley",
                variant: "default",
                actor: "panel",
                build: path.join(root, "fake-build"),
                out,
                home,
                appdata,
                seed: 5,
            },
            deps
        );
        expect(result.exitCode).toBe(2);
        expect(result.report.outcome).toBe("setup_error");
        expect(fs.existsSync(agentmuxDataDir(home))).toBe(false);
        expect(fs.readdirSync(home)).toEqual([]);
        expect(fs.existsSync(path.join(out, "report.json"))).toBe(true);
    });

    it("resets a partly staged fixture when recorded.json exists even if staging threw before returning", async () => {
        const { root, home, appdata, out } = await makeProfile();
        const dataDir = agentmuxDataDir(home);
        const { deps } = fakeDeps({
            stageFixture: ({ runDir }) => {
                fs.mkdirSync(path.join(dataDir, "partial"), { recursive: true });
                fs.writeFileSync(path.join(dataDir, "partial", "leftover"), "partial");
                fs.writeFileSync(
                    path.join(runDir, "recorded.json"),
                    JSON.stringify({
                        version: 1,
                        home,
                        appdata,
                        createdPaths: [],
                        dataDirCreatedByApp: dataDir,
                    })
                );
                throw Object.assign(new Error("disk full while staging"), { name: "SetupError", exitCode: 2 });
            },
        });
        const result = await runTest(
            {
                platform: HOST_PLATFORM,
                persona: "riley",
                variant: "default",
                actor: "panel",
                build: path.join(root, "fake-build"),
                out,
                home,
                appdata,
                seed: 5,
            },
            deps
        );
        expect(result.exitCode).toBe(2);
        expect(result.report.outcome).toBe("setup_error");
        expect(fs.existsSync(dataDir)).toBe(false);
        expect(fs.existsSync(path.join(out, "report.json"))).toBe(true);
    });

    it("accepts only a finite non-negative memory spend cap", () => {
        expect(parseArgs(["--memory-cap-usd", "1.5"]).memoryCapUsd).toBe(1.5);
        expect(parseArgs([]).memoryCapUsd).toBe(2);
        for (const bad of ["abc", "-1", "Infinity", "NaN"]) {
            expect(() => parseArgs(["--memory-cap-usd", bad])).toThrow(/memory-cap-usd/);
        }
    });
});
