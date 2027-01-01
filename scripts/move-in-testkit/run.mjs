#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Move in test kit runner (docs/specs/SPEC_MOVE_IN_TEST_KIT_2026_12_16.md §5): fresh-profile preflight,
// fixture staging, clean build launch on a profile, CDP attach, actor loop, artifact capture, undo probe,
// exact-PID stop, profile reset, scoring and the one report format.
//
// Exit codes: 0 for a completed run (whatever its verdict), 2 for a setup error, 3 for an interrupted or
// failed run.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import {
    collectAppLogs,
    pickMainTarget,
    readDiscovery,
    recordPid,
    scanFirstLaunchLogs,
    spawnApp,
    stopRecordedPids,
    verifyCdpOwnership,
    waitForCdp,
    waitForDiscovery,
} from "./lib/app.mjs";
import { adapterFor, isPidAlive, terminatePid } from "./lib/adapters.mjs";
import { compareChecksums, findUnexpectedFiles, hashEntries, sha256File } from "./lib/checksums.mjs";
import { connectCdp } from "./lib/cdp.mjs";
import { captureEvidence } from "./lib/evidence.mjs";
import { loadPersonaPolicy, loadPersonaText } from "./lib/persona.mjs";
import { PanelActor, probeTextFor } from "./lib/panel-actor.mjs";
import { PanelUi } from "./lib/panel-ui.mjs";
import { GuideActor } from "./lib/guide-actor.mjs";
import { CdpGuideUi } from "./lib/guide-ui.mjs";
import { createPersonaResponder } from "./lib/persona-model.mjs";
import { readLastPlanId, readPlanState, planDirOf, snapshotPlanState } from "./lib/plan-state.mjs";
import {
    SetupError,
    agentmuxDataDir,
    defaultProfilePaths,
    fixtureTargetPaths,
    preflightFreshProfile,
    resetProfile,
    stageFixture,
} from "./lib/profile.mjs";
import {
    buildRunReport,
    defaultArtifacts,
    hostnameSafe,
    nullUsage,
    writeRunReport,
} from "./lib/report.mjs";
import { baseScore } from "./lib/score.mjs";
import { DEFAULT_SEED, generateFixture } from "./generate.mjs";

function hostPlatform() {
    if (process.platform === "win32") return "windows";
    if (process.platform === "darwin") return "macos";
    return "linux";
}

export function parseArgs(argv) {
    const args = {
        platform: hostPlatform(),
        persona: null,
        variant: "default",
        actor: "panel",
        build: null,
        out: null,
        home: null,
        appdata: null,
        seed: DEFAULT_SEED,
        overcap: false,
        timeCapMinutes: 30,
        suiteCapMinutes: 30,
        // The test profile's Dreams route is capped by the build's own small Dreams caps; the kit also declares
        // a per-run ceiling (a couple of dollars at most on a priced route) and the scorer fails spend over it.
        memoryCapUsd: 2,
        buildCommit: null,
        buildLabel: null,
        xvfb: "auto",
        unsandboxed: false,
        keepProfile: false,
        replyTimeoutSeconds: 45,
    };
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        const value = () => {
            const v = argv[++i];
            if (v === undefined) throw new Error(`missing value for ${arg}`);
            return v;
        };
        if (arg === "--overcap") args.overcap = true;
        else if (arg === "--unsandboxed") args.unsandboxed = true;
        else if (arg === "--keep-profile") args.keepProfile = true;
        else if (arg === "--help" || arg === "-h") args.help = true;
        else if (arg === "--platform") args.platform = value();
        else if (arg === "--persona") args.persona = value();
        else if (arg === "--variant") args.variant = value();
        else if (arg === "--actor") args.actor = value();
        else if (arg === "--build") args.build = value();
        else if (arg === "--out") args.out = value();
        else if (arg === "--home") args.home = value();
        else if (arg === "--appdata") args.appdata = value();
        else if (arg === "--seed") args.seed = Number(value());
        else if (arg === "--time-cap-min") args.timeCapMinutes = Number(value());
        else if (arg === "--suite-cap-min") args.suiteCapMinutes = Number(value());
        else if (arg === "--memory-cap-usd") {
            const cap = Number(value());
            if (!Number.isFinite(cap) || cap < 0) throw new Error("--memory-cap-usd must be a finite number >= 0");
            args.memoryCapUsd = cap;
        }
        else if (arg === "--build-commit") args.buildCommit = value();
        else if (arg === "--build-label") args.buildLabel = value();
        else if (arg === "--xvfb") args.xvfb = value();
        else if (arg === "--reply-timeout") args.replyTimeoutSeconds = Number(value());
        else throw new Error(`unknown option ${arg}`);
    }
    return args;
}

function usage() {
    return [
        "Usage: node scripts/move-in-testkit/run.mjs --persona <riley|alex> --build <path> --out <dir>",
        "  [--platform <windows|macos|linux>] [--variant <default|decline-memory>] [--actor <panel|guide>]",
        "  [--home <profile-home>] [--appdata <profile-appdata>] [--seed <n>] [--overcap]",
        "  [--time-cap-min <n>] [--suite-cap-min <n>] [--memory-cap-usd <n>] [--build-commit <sha>] [--build-label <label>]",
        "  [--xvfb auto|on|off] [--unsandboxed] [--keep-profile]",
    ].join("\n");
}

function ensureRunDir(outDir) {
    const dir = path.resolve(outDir);
    if (fs.existsSync(dir)) {
        const entries = fs.readdirSync(dir);
        if (entries.length > 0) throw new SetupError(`output directory is not empty: ${dir}`);
    } else {
        fs.mkdirSync(dir, { recursive: true });
    }
    return dir;
}

function writeJson(file, value) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(value, null, 2) + "\n");
}

function appendJsonl(file, lines) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, lines.map((line) => JSON.stringify(line)).join("\n") + (lines.length ? "\n" : ""));
}

function spawnedPidsMayExist(outDir) {
    try {
        const file = path.join(path.resolve(outDir), "pids.json");
        if (!fs.existsSync(file)) return false;
        const parsed = JSON.parse(fs.readFileSync(file, "utf8"));
        return Array.isArray(parsed.pids) && parsed.pids.length > 0;
    } catch {
        return false;
    }
}

function sanitizeCtxFor({ home, appdata, runDir }) {
    let username = null;
    try {
        username = os.userInfo().username;
    } catch {
        // ignore
    }
    return { home, appdata, runDir, hostname: hostnameSafe(), username };
}

function setupErrorReport({ outDir, options, startedAt, error, platform, home, appdata, fixtureId, groundTruthSha256, ctx }) {
    const report = buildRunReport({
        runId: options.runId ?? `${options.persona}-${platform}-${options.variant}-${Date.now()}`,
        startedAt,
        endedAt: new Date().toISOString(),
        build: { commit: options.buildCommit ?? null, buildLabel: options.buildLabel ?? null, artifactKind: options.artifactKind ?? null },
        platform,
        actor: options.actor,
        persona: options.persona,
        variant: options.variant,
        seed: options.seed,
        fixtureId,
        groundTruthSha256,
        guide: { present: false },
        timeCapMinutes: options.timeCapMinutes,
        suiteWallClockCapMinutes: options.suiteCapMinutes,
        memoryCapUsd:
            Number.isFinite(Number(options.memoryCapUsd)) && Number(options.memoryCapUsd) >= 0 ? Number(options.memoryCapUsd) : 2,
        outcome: "setup_error",
        verdict: "inconclusive",
        setup: { error: error.message, kind: error.kind ?? "setup_error", details: error.details ?? null },
        notes: ["Setup stopped before or during launch; nothing was scored."],
        sanitizeCtx: ctx,
    });
    const paths = writeRunReport({ outDir, report });
    return { report, ...paths };
}

export async function runTest(rawOptions = {}, deps = {}) {
    const options = { ...rawOptions };
    const platform = options.platform ?? hostPlatform();
    const clock = deps.clock ?? (() => Date.now());
    const startedAt = new Date().toISOString();
    const resolvedHome = path.resolve(options.home ?? defaultProfilePaths(platform, deps.env ?? process.env).home);
    const resolvedAppdata = path.resolve(options.appdata ?? defaultProfilePaths(platform, deps.env ?? process.env).appdata);
    const dataDir = agentmuxDataDir(resolvedHome);
    const ctxFor = (runDir) => sanitizeCtxFor({ home: resolvedHome, appdata: resolvedAppdata, runDir });
    const generate = deps.generateFixture ?? generateFixture;
    const adapter = deps.adapter ?? adapterFor(platform);

    if (!options.persona) throw new SetupError("--persona is required");
    if (!options.out) throw new SetupError("--out is required");
    if (!options.build) throw new SetupError("--build is required");
    if (!["windows", "macos", "linux"].includes(platform)) throw new SetupError(`unknown platform: ${platform}`);
    if (!deps.allowCrossPlatform && platform !== hostPlatform()) {
        throw new SetupError(`a ${platform} run must execute on a ${platform} host (this host is ${hostPlatform()})`);
    }

    const outDir = ensureRunDir(options.out);
    for (const dir of ["snapshots", "screenshots", "logs"]) fs.mkdirSync(path.join(outDir, dir), { recursive: true });
    const fixtureDir = path.join(outDir, "fixture");
    let fixtureId = null;
    let groundTruthSha256 = null;
    let groundTruth = null;
    let staged = null;
    let driver = null;
    let actorResult = null;
    let launchPlan = null;
    let discovery = null;
    const runnerEvents = [];
    const timeline = [];
    const screenshots = [];
    const snapshots = [];
    const addEvent = (type, data = {}) => {
        const event = { at: clock(), type, ...data };
        runnerEvents.push(event);
        timeline.push(event);
        return event;
    };
    const failReport = (error, extra = {}) => {
        const ctx = ctxFor(outDir);
        const written = setupErrorReport({
            outDir,
            options: { ...options, artifactKind: launchPlan?.artifactKind ?? null },
            startedAt,
            error,
            platform,
            home: resolvedHome,
            appdata: resolvedAppdata,
            fixtureId,
            groundTruthSha256,
            ctx,
        });
        return { exitCode: error.exitCode ?? 2, report: written.report, runDir: outDir, ...extra };
    };

    try {
        // ── Preflight ────────────────────────────────────────────────────────────────────────────────
        addEvent("preflight_start");
        if (!deps.skipNodeCheck && Number(process.versions.node.split(".")[0]) < 22) {
            throw new SetupError(`Node 22 or newer is required (this is ${process.versions.node})`);
        }
        launchPlan = deps.launchPlan
            ? deps.launchPlan({ platform, buildPath: options.build, home: resolvedHome, appdata: resolvedAppdata, options })
            : adapter.launchPlan({
                  buildPath: options.build,
                  home: resolvedHome,
                  appdata: resolvedAppdata,
                  baseEnv: deps.env ?? process.env,
                  offscreen: true,
                  xvfb: options.xvfb,
                  unsandboxed: options.unsandboxed,
              });
        fixtureId = `${options.persona}-${platform}-${options.seed ?? DEFAULT_SEED}`;
        addEvent("preflight_build", { artifactKind: launchPlan.artifactKind, sandbox: launchPlan.sandbox, notes: launchPlan.notes });

        // Generate the fixture into the run directory before freshness checks, because the target paths are
        // derived from it. Generation never touches the profile.
        const generated = await generate({
            platform,
            persona: options.persona,
            seed: options.seed ?? DEFAULT_SEED,
            home: resolvedHome,
            appdata: resolvedAppdata,
            out: fixtureDir,
            overcap: Boolean(options.overcap),
        });
        groundTruth = generated.groundTruth;
        fixtureId = groundTruth.fixtureId;
        const gtFile = path.join(fixtureDir, "ground-truth.json");
        groundTruthSha256 = deps.sha256File ? deps.sha256File(gtFile) : sha256File(gtFile);
        addEvent("fixture_generated", { fixtureId, summary: generated.summary });

        const freshness = deps.preflightFreshProfile
            ? deps.preflightFreshProfile({ groundTruth, home: resolvedHome, appdata: resolvedAppdata, platform })
            : preflightFreshProfile({ groundTruth, home: resolvedHome, appdata: resolvedAppdata, platform });
        if (!freshness.ok) {
            throw new SetupError(`profile is not fresh: ${freshness.reasons[0]}`, { details: { reasons: freshness.reasons } });
        }
        const fixtureBytes = groundTruth.files.reduce((sum, f) => sum + (f.bytes ?? 0), 0);
        try {
            if (typeof fs.statfsSync === "function") {
                let probe = resolvedHome;
                while (!fs.existsSync(probe) && path.dirname(probe) !== probe) probe = path.dirname(probe);
                const stat = fs.statfsSync(probe);
                const free = stat.bavail * stat.bsize;
                const need = fixtureBytes * 2 + 256 * 1024 * 1024;
                if (free < need) {
                    throw new SetupError(`not enough free disk space for the fixture and import (need ${need} bytes, free ${free})`, {
                        details: { freeBytes: free, needBytes: need },
                    });
                }
            }
        } catch (error) {
            if (error instanceof SetupError) throw error;
        }
        if (fs.existsSync(path.join(outDir, "pids.json"))) {
            const stale = JSON.parse(fs.readFileSync(path.join(outDir, "pids.json"), "utf8"));
            const alive = (stale.pids ?? []).filter((p) => isPidAlive(p.pid));
            if (alive.length > 0) throw new SetupError(`a stale runner process is still alive: ${alive.map((p) => p.pid).join(", ")}`);
        }
        addEvent("preflight_ok", { home: resolvedHome, appdata: resolvedAppdata, dataDir });

        // ── Stage ─────────────────────────────────────────────────────────────────────────────────────
        const stage = deps.stageFixture
            ? deps.stageFixture({ fixtureDir, groundTruth, home: resolvedHome, appdata: resolvedAppdata, runDir: outDir, platform })
            : stageFixture({ fixtureDir, groundTruth, home: resolvedHome, appdata: resolvedAppdata, runDir: outDir, platform });
        staged = stage.staged;
        writeJson(path.join(outDir, "checksums-before.json"), {
            version: 1,
            fixtureId,
            capturedAt: new Date().toISOString(),
            files: staged.files,
        });
        addEvent("staged", { files: staged.files.length, createdPaths: stage.createdPaths?.length ?? null });

        // ── Launch the clean build ────────────────────────────────────────────────────────────────────
        const sinceMs = clock();
        const launchLog = path.join(outDir, "logs", "launch.log");
        const spawnFn = deps.spawnApp ?? spawnApp;
        const spawned = await spawnFn(launchPlan, { logPath: launchLog });
        const recordPidFn = deps.recordPid ?? recordPid;
        if (spawned?.pid) recordPidFn(outDir, spawned.pid, { kind: "launcher" });
        addEvent("launched", { pid: spawned?.pid ?? null, log: "logs/launch.log" });

        const waitDiscoveryFn = deps.waitForDiscovery ?? waitForDiscovery;
        discovery = await waitDiscoveryFn({
            root: dataDir,
            sinceMs,
            timeoutMs: options.launchTimeoutMs ?? 120000,
            alive: deps.isPidAlive ?? isPidAlive,
        });
        if (!discovery) throw new SetupError("the build published no discovery file");
        // Installed builds keep their plan under the versioned instance data dir the discovery record names;
        // the profile root stays the discovery and cleanup root.
        let planDataDir = path.resolve(discovery.dataDir ?? dataDir);
        if (discovery.hostPid) recordPidFn(outDir, discovery.hostPid, { kind: "host" });
        addEvent("discovered", { debugPort: discovery.debugPort, hostPid: discovery.hostPid, instance: discovery.instance, isDev: discovery.isDev });

        const waitCdpFn = deps.waitForCdp ?? waitForCdp;
        const targets = await waitCdpFn({ port: discovery.debugPort, timeoutMs: options.cdpTimeoutMs ?? 60000 });
        const ownership = verifyCdpOwnership(targets, discovery);
        if (!ownership.ok) throw new SetupError(`CDP ownership check failed: ${ownership.reason}`);
        const mainTarget = pickMainTarget(targets);
        addEvent("cdp_ready", { port: discovery.debugPort, target: mainTarget?.url ? "<main-window>" : null, ownership: "verified" });

        const connectFn = deps.connectCdp ?? connectCdp;
        driver = await connectFn({ port: discovery.debugPort });
        addEvent("actor_start");

        // ── Actor loop ────────────────────────────────────────────────────────────────────────────────
        const policy = deps.policy ?? loadPersonaPolicy(options.persona, options.variant ?? "default");
        // The extra folders themselves are part of the fixture tree as folders; use ground truth's absolute paths.
        const resolvedExtraFolders = groundTruth.extraFolders.map((folder) => path.resolve(folder));
        const planIdRef = { id: null };
        const evidenceRef = { pre: null, post: null };
        const ui = deps.ui ?? new PanelUi(driver, { platform });
        const hooks = {
            onEvent: (event) => {
                timeline.push(event);
                if (event.type === "snapshot") return;
            },
            onSnapshot: async (label) => {
                try {
                    const snapshotArgs = {
                        dataDir: planDataDir,
                        destDir: path.join(outDir, "snapshots"),
                        label,
                        planId: planIdRef.id ?? undefined,
                    };
                    const snap = deps.snapshotPlanState ? deps.snapshotPlanState(snapshotArgs) : snapshotPlanState(snapshotArgs);
                    snapshots.push({ label, planId: snap.planId, files: snap.files });
                    if (snap.planId) planIdRef.id = snap.planId;
                } catch (error) {
                    addEvent("snapshot_error", { label, error: error.message });
                }
                if (label === "ready" || label === "probe") {
                    try {
                        evidenceRef.pre =
                            deps.captureEvidence?.({
                                home: resolvedHome,
                                dataDir: planDataDir,
                                runDir: outDir,
                                label: "captured-pre",
                                clock,
                            }) ??
                            captureEvidence({
                                home: resolvedHome,
                                dataDir: planDataDir,
                                runDir: outDir,
                                label: "captured-pre",
                                clock,
                            });
                    } catch (error) {
                        addEvent("capture_pre_error", { error: error.message });
                    }
                }
                try {
                    if (driver?.screenshot) {
                        const file = path.join(outDir, "screenshots", `${label}.png`);
                        await driver.screenshot(file);
                        screenshots.push({ label, artifact: `screenshots/${label}.png` });
                    }
                } catch {
                    // screenshots are evidence, not a gate
                }
            },
        };
        if (!["panel", "guide"].includes(options.actor)) {
            throw new SetupError(`unknown actor: ${options.actor} (use panel or guide)`);
        }
        const probeText = probeTextFor(groundTruth, groundTruth.expected?.agents ?? []);
        const sleepMs = deps.sleep ?? ((ms) => new Promise((resolve) => setTimeout(resolve, ms)));
        const restartDuringImport =
            deps.restartDuringImport ??
            (async () => {
                const planId = planIdRef.id ?? readLastPlanId(planDataDir);
                if (!planId) return { restarted: false, reason: "no import progress observed" };
                const dir = planDirOf(planDataDir, planId);
                const watchMs = options.restartWatchMs ?? 20000;
                const deadline = Date.now() + watchMs;
                let under = false;
                let completed = false;
                while (Date.now() < deadline) {
                    if (fs.existsSync(path.join(dir, "ingest-report.json"))) {
                        completed = true;
                        break;
                    }
                    if (fs.existsSync(path.join(dir, "ingest.json"))) {
                        under = true;
                        break;
                    }
                    await sleepMs(50);
                }
                if (!under || completed) {
                    return { restarted: false, reason: completed ? "too fast" : "no import progress observed" };
                }
                addEvent("restart_stop", { planId });
                try {
                    try {
                        driver?.close?.();
                    } catch {
                        // ignore
                    }
                    await (deps.stopRecordedPids ?? stopRecordedPids)(outDir, {
                        platform: platform === "windows" ? "win32" : platform === "macos" ? "darwin" : "linux",
                        terminate: deps.terminatePid ?? terminatePid,
                    });
                    const restartSince = clock();
                    const restartLog = path.join(outDir, "logs", "launch-restart.log");
                    const respawned = await spawnFn(launchPlan, { logPath: restartLog });
                    if (respawned?.pid) recordPidFn(outDir, respawned.pid, { kind: "launcher-restart" });
                    const newDiscovery = await waitDiscoveryFn({
                        root: dataDir,
                        sinceMs: restartSince,
                        timeoutMs: options.launchTimeoutMs ?? 120000,
                        alive: deps.isPidAlive ?? isPidAlive,
                    });
                    if (newDiscovery?.hostPid) recordPidFn(outDir, newDiscovery.hostPid, { kind: "host-restart" });
                    const newTargets = await waitCdpFn({ port: newDiscovery.debugPort, timeoutMs: options.cdpTimeoutMs ?? 60000 });
                    const newOwnership = verifyCdpOwnership(newTargets, newDiscovery);
                    if (!newOwnership.ok) throw new Error(newOwnership.reason || "relaunched app did not pass ownership check");
                    const newDriver = await connectFn({ port: newDiscovery.debugPort });
                    driver = newDriver;
                    discovery = newDiscovery;
                    planDataDir = path.resolve(newDiscovery.dataDir ?? planDataDir);
                    addEvent("restart_launched", { debugPort: newDiscovery.debugPort, hostPid: newDiscovery.hostPid });
                    return { restarted: true, driver: newDriver, discovery: newDiscovery };
                } catch (error) {
                    // Past this point the app was stopped and the driver closed; a relaunch or attach failure
                    // is fatal, not a beat that was not exercised.
                    const fatal = new Error(`restart mid-import failed after stopping the app: ${error?.message ?? error}`);
                    fatal.fatalRestart = true;
                    throw fatal;
                }
            });
        let actor = deps.actor;
        if (!actor) {
            if (options.actor === "panel") {
                actor = new PanelActor({
                    ui,
                    policy,
                    extraFolders: resolvedExtraFolders,
                    probeText,
                    getPlanId: () => planIdRef.id ?? readLastPlanId(planDataDir),
                    clock,
                    hooks,
                });
            } else {
                const guideUi =
                    deps.guideUi ??
                    new CdpGuideUi(driver, {
                        platform,
                        guideName: options.guideName ?? "Nell",
                        setupTimeoutMs: options.guideSetupTimeoutMs ?? 30000,
                        clock,
                    });
                const personaText = loadPersonaText(options.persona);
                const responder =
                    deps.personaResponder ??
                    createPersonaResponder({
                        personaText,
                        policy,
                        config: options.personaModel ?? {},
                        env: deps.env ?? process.env,
                    });
                actor = new GuideActor({
                    ui: guideUi,
                    policy,
                    personaText,
                    responder,
                    hooks: {
                        ...hooks,
                        readPlanState: () => readPlanState(planDataDir, { includeSecrets: false }),
                        getPlanId: () => planIdRef.id ?? readLastPlanId(planDataDir),
                        restartDuringImport,
                        probeText,
                    },
                    clock,
                    guideName: options.guideName ?? "Nell",
                    probeText: options.probeText ?? probeText,
                    maxWaitMs: options.guideMaxWaitMs ?? Math.max(1, options.timeCapMinutes ?? 30) * 60 * 1000,
                });
            }
        }
        const capMs = (options.timeCapMinutes ?? 30) * 60 * 1000;
        let capTimer = null;
        const capped = new Promise((resolve) => {
            capTimer = setTimeout(() => resolve({ __capped: true }), capMs);
        });
        const actorRun = Promise.resolve()
            .then(() => actor.run())
            .catch((error) => ({ __error: error }));
        let actorOutcome = deps.timeCapMs
            ? await Promise.race([
                  actorRun,
                  new Promise((resolve) => setTimeout(() => resolve({ __capped: true }), deps.timeCapMs)),
              ])
            : await Promise.race([actorRun, capped]);
        if (capTimer) clearTimeout(capTimer);
        let outcome = "completed";
        let actorError = null;
        if (actorOutcome?.__capped) {
            outcome = "cap";
            addEvent("time_cap_reached", { timeCapMinutes: options.timeCapMinutes });
        } else if (actorOutcome?.__error) {
            actorError = actorOutcome.__error;
            if (actorError instanceof SetupError || actorError?.name === "SetupError" || actorError?.exitCode === 2) throw actorError;
            outcome = "interrupted";
            addEvent("actor_error", { error: actorError.message });
        } else {
            actorResult = actorOutcome;
            if (!actorResult.completed) outcome = "interrupted";
        }

        // ── Capture ───────────────────────────────────────────────────────────────────────────────────
        const beforeEntries = staged.files;
        const afterEntries = hashEntries(beforeEntries, platform === "windows" ? "win32" : platform === "macos" ? "darwin" : "linux");
        const csPlatform = platform === "windows" ? "win32" : platform === "macos" ? "darwin" : "linux";
        const comparison = compareChecksums(beforeEntries, afterEntries, csPlatform);
        const unexpected = findUnexpectedFiles(beforeEntries, csPlatform);
        writeJson(path.join(outDir, "checksums-after.json"), {
            version: 1,
            fixtureId,
            capturedAt: new Date().toISOString(),
            files: afterEntries,
            comparison: { same: comparison.same, changed: comparison.changed, missing: comparison.missing, added: comparison.added },
            unexpectedFiles: unexpected,
        });
        addEvent("checksums_compared", { same: comparison.same, unexpected: unexpected.length });

        // App logs (planted values scrubbed), discovery check and first-launch log hint.
        const redactValues = (groundTruth.plantedValues ?? []).map((v) => v.value);
        const logManifest = (deps.collectAppLogs ?? collectAppLogs)({ home: resolvedHome, runDir: outDir, lines: 200, redactValues });
        const logHint = scanFirstLaunchLogs(logManifest, outDir);
        const firstLaunch = {
            discoveryFile: discovery.isDev ? "authkey.dev" : "instance.json",
            debugPortAnswered: true,
            mainWindowTarget: Boolean(mainTarget),
            ownershipVerified: ownership.ok,
            logHint,
        };

        // Usage (separate fields, null when not reported).
        const usage = {
            guide: nullUsage(options.actor === "panel" ? "panel mode: no guide model" : "not reported"),
            memory: nullUsage("memory pass usage not reported by the build"),
            persona: actorResult?.persona?.usage ?? nullUsage(options.actor === "panel" ? "scripted panel actor" : "not reported"),
            judge: nullUsage(options.actor === "panel" ? "no judge in panel mode" : "not reported"),
        };
        writeJson(path.join(outDir, "usage.json"), usage);

        // Raw timeline/transcript/events artifacts.
        const actorEvents = actorResult?.actions ?? actorResult?.events ?? [];
        const allEvents = [...runnerEvents, ...actorEvents.map((e) => ({ ...e, source: "actor" }))];
        appendJsonl(path.join(outDir, "events.jsonl"), allEvents);
        timeline.push(...actorEvents);
        writeJson(path.join(outDir, "timeline.json"), {
            version: 1,
            startedAt,
            endedAt: new Date().toISOString(),
            runId: options.runId ?? null,
            events: timeline,
            snapshots: snapshots.map((s) => ({ label: s.label, planId: s.planId, files: s.files })),
            screenshots,
        });
        const transcriptLines =
            actorResult?.transcript ??
            actorEvents.map((event) => ({
                at: event.at ?? null,
                role: "system",
                kind: event.type,
                text: event.step ? `${event.step}${event.error ? `: ${event.error}` : ""}` : event.label ?? "",
                data: event,
            }));
        appendJsonl(path.join(outDir, "transcript.jsonl"), transcriptLines);

        // ── Stop and reset ────────────────────────────────────────────────────────────────────────────
        try {
            driver?.close?.();
        } catch {
            // ignore
        }
        const stopFn = deps.stopRecordedPids ?? stopRecordedPids;
        const stopped = await stopFn(outDir, { platform: csPlatform, terminate: deps.terminatePid ?? terminatePid });
        addEvent("stopped", { results: stopped.map((s) => ({ pid: s.pid, stopped: s.stopped })) });
        try {
            evidenceRef.post =
                deps.captureEvidence?.({
                    home: resolvedHome,
                    dataDir: planDataDir,
                    runDir: outDir,
                    label: "captured",
                    clock,
                }) ??
                captureEvidence({
                    home: resolvedHome,
                    dataDir: planDataDir,
                    runDir: outDir,
                    label: "captured",
                    clock,
                });
        } catch (error) {
            addEvent("capture_post_error", { error: error.message });
        }
        let reset = null;
        if (!options.keepProfile) {
            reset = (deps.resetProfile ?? resetProfile)({ runDir: outDir, expect: [dataDir], platform: csPlatform });
            addEvent("reset", { ok: reset.ok, removed: reset.removed.length, failed: reset.failed.length, refused: reset.refused.length });
        } else {
            addEvent("reset_skipped", { keepProfile: true });
        }

        // ── Score and report ──────────────────────────────────────────────────────────────────────────
        const timings = actorResult?.timings ?? {
            t0: null,
            t_import_start: null,
            t_handover: null,
            t_agent_start: null,
            t_first_message_sent: null,
            t_first_reply: null,
        };
        const scoreFn = deps.scoreRun ?? baseScore;
        const score = await scoreFn({
            options,
            platform,
            persona: options.persona,
            variant: options.variant,
            groundTruth,
            staged,
            stagedFiles: staged.files,
            snapshots,
            actorResult,
            timings,
            usage,
            checksumCompare: comparison,
            unexpectedFiles: unexpected,
            logs: logManifest,
            firstLaunch,
            runDir: outDir,
            dataDir: planDataDir,
            capturedPre: path.join(outDir, "captured-pre"),
            capturedPost: path.join(outDir, "captured"),
            evidence: evidenceRef,
            planId: planIdRef.id ?? readLastPlanId(planDataDir),
            outcome,
            actorError: actorError ? { message: actorError.message } : null,
        });
        writeJson(path.join(outDir, "usage.json"), score.usage ?? usage);
        writeJson(path.join(outDir, "findings.json"), {
            verdict: score.verdict,
            verdictReason: score.verdictReason ?? null,
            findings: score.findings ?? [],
            safetyFailures: score.safetyFailures ?? [],
            notes: score.notes ?? [],
            judge: score.judge ?? null,
        });

        const reportArtifacts = {
            ...defaultArtifacts(),
            logs: "logs/",
            screenshots: "screenshots/",
            snapshots: "snapshots/",
            capturedPre: "captured-pre/",
            capturedPost: "captured/",
        };
        const report = buildRunReport({
            runId: options.runId ?? `${options.persona}-${platform}-${options.variant}-${Date.now()}`,
            startedAt,
            endedAt: new Date().toISOString(),
            build: {
                commit: options.buildCommit ?? null,
                appVersion: options.appVersion ?? null,
                buildLabel: options.buildLabel ?? launchPlan.artifactKind ?? null,
                artifactKind: launchPlan.artifactKind,
            },
            platform,
            actor: options.actor,
            persona: options.persona,
            variant: options.variant,
            seed: options.seed ?? DEFAULT_SEED,
            fixtureId,
            groundTruthSha256,
            guide: {
                present: options.actor === "guide",
                instructionsVersion: options.guideInstructionsVersion ?? null,
                instructionsHash: options.guideInstructionsHash ?? null,
                harness: options.guideHarness ?? null,
                model: options.guideModel ?? actorResult?.guideInfo?.model ?? null,
                routeLabel: options.guideRouteLabel ?? actorResult?.guideInfo?.routeLabel ?? null,
            },
            timeCapMinutes: options.timeCapMinutes,
            suiteWallClockCapMinutes: options.suiteCapMinutes,
            memoryCapUsd: score.memoryCapUsd ?? 2,
            outcome,
            verdict: score.verdict,
            timings,
            usage: score.usage ?? usage,
            metrics: score.metrics ?? {},
            safetyFailures: score.safetyFailures ?? [],
            findings: score.findings ?? [],
            artifacts: reportArtifacts,
            setup: {
                firstLaunch,
                launch: { artifactKind: launchPlan.artifactKind, sandbox: launchPlan.sandbox, notes: launchPlan.notes },
                reset: reset ? { ok: reset.ok, removed: reset.removed.length, failed: reset.failed.length, refused: reset.refused.length } : { skipped: true },
                stopped,
            },
            notes: score.notes ?? [],
            sanitizeCtx: ctxFor(outDir),
        });
        // Artifacts that exist but are not in the fixed list.
        report.artifacts.checksumsBefore = "checksums-before.json";
        report.artifacts.checksumsAfter = "checksums-after.json";
        const written = writeRunReport({ outDir, report });
        addEvent("report_written", { json: "report.json", markdown: "report.md" });
        const exitCode = outcome === "completed" ? 0 : 3;
        return { exitCode, report, runDir: outDir, reportPath: written.jsonPath };
    } catch (error) {
        // Clean up anything this run created before reporting the setup/interruption failure.
        try {
            driver?.close?.();
        } catch {
            // ignore
        }
        try {
            if (spawnedPidsMayExist(outDir)) {
                const stopFn = deps.stopRecordedPids ?? stopRecordedPids;
                await stopFn(outDir, {
                    platform: platform === "windows" ? "win32" : platform === "macos" ? "darwin" : "linux",
                    terminate: deps.terminatePid ?? terminatePid,
                });
            }
        } catch {
            // best-effort cleanup
        }
        try {
            if (!options.keepProfile && (staged || fs.existsSync(path.join(outDir, "recorded.json")))) {
                (deps.resetProfile ?? resetProfile)({
                    runDir: outDir,
                    expect: [dataDir],
                    platform: platform === "windows" ? "win32" : platform === "macos" ? "darwin" : "linux",
                });
            }
        } catch {
            // best-effort cleanup
        }
        const exitCode = error instanceof SetupError ? error.exitCode : error?.exitCode === 2 ? 2 : 3;
        return failReport(error instanceof SetupError ? error : new SetupError(error?.message ?? String(error), { exitCode: 3, kind: "run_failed" }), {
            exitCode,
        });
    }
}

export async function main(argv = process.argv.slice(2)) {
    let args;
    try {
        args = parseArgs(argv);
        if (args.help) {
            console.log(usage());
            return 0;
        }
        const result = await runTest(args);
        console.log(
            `run: ${result.report.outcome}/${result.report.verdict} (${result.report.runId}) report=${path.join(result.runDir, "report.md")}`
        );
        return result.exitCode;
    } catch (error) {
        console.error(`run: ${error.message}`);
        if (args?.help === undefined) console.error(usage());
        return error instanceof SetupError ? error.exitCode : 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = await main();
}
