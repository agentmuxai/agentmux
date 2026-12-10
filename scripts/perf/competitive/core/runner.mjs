// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One run of one product on one host: the launch markers (first, cold and warm launches), the memory states, and the growth
// run. The runner knows no product and no operating system: it calls an adapter and a platform driver. It returns the run
// file, judged and ready for `writeRun`; it does not write it.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sampleFor, settleSteady } from "./memory.mjs";
import { SCHEMA_VERSION } from "./schema.mjs";
import { median } from "./stats.mjs";
import { baselineOf, members } from "./tree.mjs";
import { judgeRun, MIN_STATE_SAMPLES } from "./validity.mjs";

/** The least settle time before each memory state is sampled, the most it waits for the memory to be steady, and how long it is sampled, in seconds. */
export const STATE_SETTLE_SECONDS = 60;
export const STATE_SETTLE_MAX_SECONDS = 240;
export const STATE_SAMPLE_SECONDS = 60;
/** The end-of-block sample of a growth run, in seconds. */
export const GROWTH_SAMPLE_SECONDS = 10;
/** The longest a marker is waited for, in milliseconds. */
export const MARKER_TIMEOUT_MS = 120000;

const stampOf = (iso) => iso.replace(/[-:]/g, "").replace(/\.\d+Z$/, "Z");

/** The run-file fields every kind of run shares. */
async function base({ driver, adapter, ctx, product, host, harness, profile, kind, seq, startedAt }) {
    const started = new Date(startedAt).toISOString();
    return {
        schemaVersion: SCHEMA_VERSION,
        runId: `${stampOf(started)}-${product.id}-${kind}-${seq}`,
        startedAt: started,
        harness,
        host: await driver.hostInfo(host),
        product: { id: product.id, client: product.client, kind: product.kind, version: await adapter.version(ctx), versionAtEnd: null, installedAt: product.installedAt ?? null },
        profile,
        kind,
        metric: driver.metric,
        markers: {},
        states: {},
        valid: true,
        invalidReasons: [],
        notes: [],
    };
}

/** Starts the product with its settings and returns what the runner needs to watch its tree. */
async function start({ driver, adapter, ctx }) {
    const baseline = baselineOf(await driver.processSnapshot());
    const settings = await adapter.settings(ctx);
    const launched = await adapter.launch({ ...ctx, ...settings });
    const rule = { ...adapter.processTree(ctx, launched), rootKeys: new Set() };
    const t0 = launched.startedAt;
    const pids = async () => members(await driver.processSnapshot(), rule, t0, baseline).map((p) => p.pid);
    await pids();
    return { baseline, launched, rule, t0, pids };
}

/** Quits the product, and ends anything of its tree that is still running; returns the number of processes it had to end. */
async function finish({ driver, adapter, ctx }, run) {
    let left = [];
    try {
        await adapter.stop({ ...ctx, tree: await run.pids() });
    } finally {
        left = await run.pids();
        if (left.length > 0) await driver.terminate(left);
    }
    return left.length;
}

/** A marker's time after the launch, or null when it was not reached; a value that is not a time counts as not reached. */
const offset = (t, t0) => (Number.isFinite(t) ? Math.max(0, Math.round(t - t0)) : null);

/**
 * The host's quiet check, tried again when it fails on the load alone: a machine that has just run a product is still busy for a while
 * (the system scanning the files the product wrote, the product's own last work), and one 60 s reading at that moment says "busy" for a
 * reason that passes by itself. A running AgentMux or agent is never waited for: it does not pass by itself (the driver says which with `retry`).
 */
export async function waitQuiet(driver, { attempts = 3 } = {}) {
    let quiet = await driver.quiesce();
    for (let n = 1; n < attempts && !quiet.ok && quiet.retry; n++) quiet = await driver.quiesce();
    return quiet;
}

/** Runs `body` with the product started; the product and its tree are ended whether `body` finishes or throws. */
async function within(env, s, body) {
    let value;
    try {
        value = await body();
    } catch (err) {
        await finish(env, s).catch(() => {});
        throw err;
    }
    return { value, ended: await finish(env, s) };
}

/** Whether the run, begun at `t0`, is inside its time cap; a run given no cap is always inside it. */
const insideCap = (driver, t0, capMs) => capMs == null || driver.now() - t0 <= capMs;

/** Arms the screen watcher, then starts the product; the watcher is disarmed again when the start fails. */
async function armAndStart(env, armOptions) {
    await env.driver.arm(armOptions);
    try {
        return await start(env);
    } catch (err) {
        await env.driver.disarm();
        throw err;
    }
}

/** Waits until the product has shown a window and then something besides its first frame; false when it never did. */
async function showsContent(driver, s, timeoutMs = MARKER_TIMEOUT_MS) {
    const watch = { pids: s.pids, since: s.t0, timeoutMs };
    const t1 = await driver.firstWindow(watch);
    return t1 != null && (await driver.firstContent({ ...watch, t1 })) != null;
}

/** Where the screen watcher saves its pictures of this run, or null when the context names no evidence folder. */
const evidenceFor = (ctx, run) => (ctx.evidenceRoot ? join(ctx.evidenceRoot, run.runId) : null);

/**
 * A launch run (`kind` first, cold or warm): T1 the first window, T2 its first content, T3 the first echoed input, T4 the
 * agent ready, each in milliseconds after the launch. `capMs` (none by default) is the run's time cap. Returns `{ run }`, or
 * `{ skipped }` when the host was not quiet. The product is ended however the run goes.
 */
export async function runLaunch(opts) {
    const { driver, adapter, host, kind, timeoutMs = MARKER_TIMEOUT_MS, capMs = null } = opts;
    const ctx = { driver, ...opts.ctx };
    const quiet = await waitQuiet(driver);
    if (!quiet.ok) return { skipped: quiet.reason };
    if (kind === "cold") await driver.prepareCold(host);
    const run = await base({ ...opts, ctx, startedAt: Date.now() });
    if (driver.t3Rule) run.t3Rule = driver.t3Rule;
    const s = await armAndStart({ driver, adapter, ctx }, { evidenceDir: evidenceFor(ctx, run) });
    const watch = { pids: s.pids, since: s.t0, timeoutMs };
    const { value: markers, ended } = await within({ driver, adapter, ctx }, s, async () => {
        const [window, ready] = await Promise.all([
            (async () => {
                const t1 = await driver.firstWindow(watch);
                const t2 = t1 == null ? null : await driver.firstContent({ ...watch, t1 });
                const t3 = t2 == null ? null : await driver.firstEcho({ ...watch, t1 });
                const note = t2 == null ? null : driver.echoNote?.();
                if (note) run.notes.push(note);
                return { t1, t2, t3 };
            })(),
            adapter.ready(ctx, s.launched, { pids: s.pids, timeoutMs }),
        ]);
        return { t1Ms: offset(window.t1, s.t0), t2Ms: offset(window.t2, s.t0), t3Ms: offset(window.t3, s.t0), t4Ms: offset(ready, s.t0) };
    }).finally(() => driver.disarm());
    run.markers = markers;
    run.product.versionAtEnd = await adapter.version(ctx);
    if (ended > 0) run.notes.push(`${ended} process(es) were still running after the product quit and were ended`);
    return { run: judgeRun(run, { quiesced: true, withinCap: insideCap(driver, s.t0, capMs), processGaps: 0, agentReadyMarker: adapter.describe?.().agentReadyMarker }) };
}

/**
 * A launch run of a command-line product, seen through its terminal (macOS and Linux). `kind` is first, cold or warm, as for a
 * window: T1 is the first byte the command writes, T2 the prompt ready (the adapter's `terminal(ctx).promptReady`), T3 the first
 * streamed token of the mock model's reply to the adapter's test prompt, T4 the end of that reply. `opts.mock` is the mock model the
 * product talks to: `{ url, first, last }`, the address and the first and last words of its reply. A picture of the screen cannot
 * be taken of a command, so the text on the terminal at each marker is saved beside the run's evidence instead.
 */
export async function runCliLaunch(opts) {
    const { driver, adapter, host, kind, mock, timeoutMs = MARKER_TIMEOUT_MS, capMs = null } = opts;
    if (typeof driver.spawnPty !== "function") throw new Error(`the ${driver.os} driver cannot run a command-line product in a terminal`);
    if (!mock) throw new Error("a command-line launch needs the mock model: pass `mock`");
    const ctx = { driver, ...opts.ctx, mock };
    const quiet = await waitQuiet(driver);
    if (!quiet.ok) return { skipped: quiet.reason };
    if (kind === "cold") await driver.prepareCold(host);
    const run = await base({ ...opts, ctx, startedAt: Date.now() });
    const s = await start({ driver, adapter, ctx });
    const term = s.launched.terminal;
    const spec = adapter.terminal(ctx, mock);
    const evidence = evidenceFor(ctx, run);
    const keep = async (name) => {
        if (!evidence) return;
        mkdirSync(evidence, { recursive: true });
        writeFileSync(join(evidence, `${name}-${driver.now()}.txt`), `${term.tail(60)}\n`);
    };
    const { value: markers, ended } = await within({ driver, adapter, ctx }, s, async () => {
        const t1 = await term.firstOutput(timeoutMs);
        const t2 = t1 == null ? null : await term.waitFor(spec.promptReady, { timeoutMs });
        await keep("prompt");
        let t3 = null;
        let t4 = null;
        if (t2 != null) {
            const from = term.mark();
            term.write(spec.prompt);
            if (spec.submit) {
                await driver.sleep(spec.submitAfterMs ?? 300); // a key that follows the text at once is read as part of a paste by some products
                term.write(spec.submit);
            }
            t3 = await term.waitFor(mock.first, { timeoutMs, from });
            await keep("first-token");
            t4 = t3 == null ? null : await term.waitFor(mock.last, { timeoutMs, from });
            await keep("reply-end");
        }
        return { t1Ms: offset(t1, s.t0), t2Ms: offset(t2, s.t0), t3Ms: offset(t3, s.t0), t4Ms: offset(t4, s.t0) };
    }).finally(() => term.close());
    run.markers = markers;
    run.product.versionAtEnd = await adapter.version(ctx);
    if (ended > 0) run.notes.push(`${ended} process(es) were still running after the product quit and were ended`);
    return { run: judgeRun(run, { quiesced: true, withinCap: insideCap(driver, s.t0, capMs), processGaps: 0 }) };
}

/**
 * A memory run: the states S0 (launched, no agent), S1, S5 (idle sessions) and SW (five sessions working the workload), each
 * settled and sampled in turn. `states` picks which to take.
 */
export async function runMemory(opts) {
    const { driver, adapter, states = ["S0", "S1", "S5", "SW"], workload = "W1", intervalMs = 1000, capMs = null } = opts;
    const ctx = { driver, ...opts.ctx };
    const quiet = await waitQuiet(driver);
    if (!quiet.ok) return { skipped: quiet.reason };
    const run = await base({ ...opts, ctx, startedAt: Date.now(), kind: "memory" });
    const s = await armAndStart({ driver, adapter, ctx }, { echo: false, evidenceDir: evidenceFor(ctx, run) });
    const common = { rule: s.rule, launchedAt: s.t0, baseline: s.baseline, intervalMs };
    let gaps = 0;
    let agentReady = true;
    let contentShown = true;
    const { ended } = await within({ driver, adapter, ctx }, s, async () => {
        // The memory is measured once the product has shown its content, so a slow start is not taken for the product's memory.
        contentShown = await showsContent(driver, s);
        if (!contentShown) return;
        // S0 is the product launched with no agent started, so only the later states need the agent to be ready.
        if (states.some((name) => name !== "S0")) agentReady = Number.isFinite(await adapter.ready(ctx, s.launched, { pids: s.pids, timeoutMs: MARKER_TIMEOUT_MS }));
        if (!agentReady) return;
        for (const name of states) {
            let until = null;
            if (name === "S1") await adapter.session(ctx, 1, {});
            if (name === "S5") await adapter.session(ctx, 5, {});
            if (name === "SW") until = adapter.session(ctx, 5, { workload });
            if (name !== "SW") {
                const settled = await settleSteady(driver, { ...common, minSeconds: STATE_SETTLE_SECONDS, maxSeconds: STATE_SETTLE_MAX_SECONDS });
                run.notes.push(`${name} memory was ${settled.steady ? "steady" : "NOT steady (still changing at the limit)"} after ${settled.seconds} s of settling`);
            }
            const r = await sampleFor(driver, { ...common, seconds: STATE_SAMPLE_SECONDS, until, minSamples: MIN_STATE_SAMPLES });
            if (until) await until;
            run.states[name] = { samples: r.samples, processCount: r.processCount, ...(r.workingSet.length ? { secondary: { workingSet: r.workingSet } } : {}) };
            run.notes.push(`${name} tree at the last sample: ${r.tree}`);
            if (r.workingSet.length) run.notes.push(`${name} private working set, median: ${Math.round(median(r.workingSet) / 2 ** 20)} MiB (the system trims it on an idle product)`);
            gaps += r.partials;
        }
    }).finally(() => driver.disarm());
    run.product.versionAtEnd = await adapter.version(ctx);
    if (ended > 0) run.notes.push(`${ended} process(es) were still running after the product quit and were ended`);
    return { run: judgeRun(run, { quiesced: true, withinCap: insideCap(driver, s.t0, capMs), processGaps: gaps, agentReady, contentShown }) };
}

/**
 * The growth run: five sessions play the workload for `minutes`, in blocks of `blockMinutes`; the memory at the end of each
 * block is the median of a short sample taken then.
 */
export async function runGrowth(opts) {
    const { driver, adapter, minutes = 60, blockMinutes = 5, workload = "W1", intervalMs = 1000, capMs = (minutes + blockMinutes) * 60000 + MARKER_TIMEOUT_MS } = opts;
    const ctx = { driver, ...opts.ctx };
    const quiet = await waitQuiet(driver);
    if (!quiet.ok) return { skipped: quiet.reason };
    const run = await base({ ...opts, ctx, startedAt: Date.now(), kind: "growth" });
    const s = await armAndStart({ driver, adapter, ctx }, { echo: false, evidenceDir: evidenceFor(ctx, run) });
    const common = { rule: s.rule, launchedAt: s.t0, baseline: s.baseline, intervalMs };
    const blocks = [];
    let gaps = 0;
    let agentReady = true;
    let contentShown = true;
    const { ended } = await within({ driver, adapter, ctx }, s, async () => {
        contentShown = await showsContent(driver, s);
        if (!contentShown) return;
        agentReady = Number.isFinite(await adapter.ready(ctx, s.launched, { pids: s.pids, timeoutMs: MARKER_TIMEOUT_MS }));
        if (!agentReady) return;
        await adapter.session(ctx, 5, {});
        const deadline = driver.now() + minutes * 60000;
        for (let i = 0; i < minutes / blockMinutes && driver.now() < deadline; i++) {
            const blockEnd = driver.now() + blockMinutes * 60000;
            await adapter.session(ctx, 5, { workload });
            const left = blockEnd - driver.now() - GROWTH_SAMPLE_SECONDS * 1000;
            if (left > 0) await driver.sleep(left);
            const r = await sampleFor(driver, { ...common, seconds: GROWTH_SAMPLE_SECONDS });
            gaps += r.partials;
            const m = median(r.samples);
            if (m != null) blocks.push(m);
        }
    }).finally(() => driver.disarm());
    run.growth = { blockMinutes, blocks };
    run.product.versionAtEnd = await adapter.version(ctx);
    if (ended > 0) run.notes.push(`${ended} process(es) were still running after the product quit and were ended`);
    return { run: judgeRun(run, { quiesced: true, withinCap: insideCap(driver, s.t0, capMs), processGaps: gaps, agentReady, contentShown }) };
}
