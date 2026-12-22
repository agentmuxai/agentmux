// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The one-run self-check of a host: AgentMux, launched three times from a production build (first, warm, then a memory pass with
// no agent), to prove the driver, the adapter and the runner work together on this machine before any real campaign. The
// agent-ready marker is not built yet, so the checks cover the first window, first content, first echoed input and the memory of
// the tree with no agent. It takes the screen and keyboard of the host and stops at its cap, so it runs only under a lab card.
//
//   node scripts/perf/competitive/selfcheck.mjs --portable <build folder> --host <id> --hosts <hosts.json> --out <results folder>
//   node scripts/perf/competitive/selfcheck.mjs --product claude-code --exe <path of the program> --host <id> --hosts <hosts.json> --out <results folder>   (a command-line product, macOS and Linux)
//
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 6.4 ("a one-run self-check on each host").

import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import agentmux from "./adapters/agentmux.mjs";
import { CONFIG_DIR, configHash, gate, loadHosts, loadProducts } from "./core/config.mjs";
import { runCliLaunch, runLaunch, runMemory } from "./core/runner.mjs";
import { loadAdapter } from "./core/adapter.mjs";
import { createMockServer } from "./mock-model/server.mjs";
import { replyMarkers } from "./mock-model/replay.mjs";
import { createDriver, PLATFORM_OF } from "./platform/index.mjs";
import { writeRun } from "./core/results.mjs";
import { MIN_STATE_SAMPLES } from "./core/validity.mjs";

/** The time cap of each of the three runs, in milliseconds; the lab card caps the whole self-check at 2 hours. */
export const CAP_MS = 20 * 60 * 1000;

/** What is wrong with the self-check's runs, as sentences; empty when it passed. The agent-ready marker is not part of a window run's check yet; a terminal run measures it (the end of the reply), so there it counts. */
export function selfcheckProblems(runs) {
    const problems = [];
    for (const run of runs) {
        const reasons = run.product?.kind === "cli" ? run.invalidReasons : run.invalidReasons.filter((r) => r !== "marker t4Ms was not reached");
        for (const r of reasons) problems.push(`${run.runId}: ${r}`);
        if (run.kind === "memory") {
            const s0 = run.states.S0;
            if (!s0 || s0.samples.length < MIN_STATE_SAMPLES) problems.push(`${run.runId}: S0 has too few samples`);
            else if (s0.processCount < 2) problems.push(`${run.runId}: only ${s0.processCount} process counted in the tree: the tree rule probably missed the helpers`);
        }
    }
    return problems;
}

function args(argv) {
    const out = {};
    for (let i = 0; i < argv.length; i += 2) out[argv[i].replace(/^--/, "")] = argv[i + 1];
    out.product ??= "agentmux";
    // A command-line product is given the path of its program; a desktop product the folder of its build.
    for (const need of ["host", "hosts", "out", out.product === "agentmux" ? "portable" : "exe"]) if (!out[need]) throw new Error(`--${need} is required`);
    return out;
}

/** The self-check of a command-line product: a first and a warm launch in a terminal against the mock model, which replies at once so the markers are the product's own. */
async function cliCheck({ a, driver, product, host, harness, home }) {
    const adapter = await loadAdapter(product.adapter);
    const tokens = 30;
    const server = createMockServer({ tokens, durationMs: 0 });
    const { url } = await server.listen(0);
    const mock = { url, ...replyMarkers({ tokens }) };
    const base = { driver, adapter, product, host, harness, profile: "selfcheck", mock, ctx: { exe: a.exe, home, evidenceRoot: join(a.out, "evidence") } };
    const runs = [];
    try {
        for (const kind of ["first", "warm"]) {
            const r = await runCliLaunch({ ...base, kind, seq: 1, ctx: { ...base.ctx, fresh: kind === "first" }, capMs: CAP_MS });
            if (r.skipped) throw new Error(`the host is not quiet: ${r.skipped}`);
            runs.push(r.run);
            console.log(`${r.run.runId}: ${r.run.valid ? "valid" : "invalid"} ${JSON.stringify(r.run.markers)} ${r.run.invalidReasons.join("; ")}`);
            writeRun(a.out, r.run);
        }
    } finally {
        await server.close();
    }
    console.log(`The mock model answered ${server.stats().requests.length} request(s); the terminal's text at each marker is under ${join(a.out, "evidence")}`);
    const problems = selfcheckProblems(runs);
    console.log(problems.length ? `SELF-CHECK FAILED:\n${problems.join("\n")}` : "SELF-CHECK PASSED (the markers still need checking by hand against the terminal text once)");
    process.exit(problems.length ? 1 : 0);
}

async function main() {
    const a = args(process.argv.slice(2));
    const host = loadHosts(a.hosts).find((h) => h.id === a.host);
    if (!host) throw new Error(`host ${a.host} is not in ${a.hosts}`);
    if (process.platform !== PLATFORM_OF[host.os]) throw new Error("this host's operating system is not the one the hosts file says");
    const product = gate(loadProducts().find((p) => p.id === a.product), "run");
    const driver = await createDriver(host.os);
    const harness = { commit: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(), configHash: configHash(join(CONFIG_DIR, "products.json"), join(CONFIG_DIR, "profiles.json")) };
    const home = mkdtempSync(join(tmpdir(), "selfcheck-home-"));
    if (product.kind === "cli") return cliCheck({ a, driver, product, host, harness, home });
    const base = { driver, adapter: agentmux, product, host, harness, profile: "selfcheck", ctx: { portable: a.portable, home, evidenceRoot: join(a.out, "evidence") } };
    const runs = [];
    const keep = (r) => {
        if (r.skipped) throw new Error(`the host is not quiet: ${r.skipped}`);
        runs.push(r.run);
        console.log(`${r.run.runId}: ${r.run.valid ? "valid" : "invalid"} ${JSON.stringify(r.run.markers)} ${r.run.invalidReasons.join("; ")}`);
        return writeRun(a.out, r.run);
    };
    keep(await runLaunch({ ...base, kind: "first", seq: 1, ctx: { ...base.ctx, fresh: true }, capMs: CAP_MS }));
    keep(await runLaunch({ ...base, kind: "warm", seq: 1, capMs: CAP_MS }));
    keep(await runMemory({ ...base, seq: 1, states: ["S0"], capMs: CAP_MS }));
    for (const r of runs) for (const n of r.notes) console.log(`NOTE ${r.runId}: ${n}`);
    for (const r of runs) if (r.markers.t2Ms != null && r.markers.t1Ms != null && r.markers.t2Ms - r.markers.t1Ms > 30000) console.log(`NOTE ${r.runId}: first content came ${Math.round((r.markers.t2Ms - r.markers.t1Ms) / 1000)} s after the first window: look at the pictures in ${join(a.out, "evidence", r.runId)}`);
    console.log(`Pictures of the window at each step: ${join(a.out, "evidence")}`);
    const problems = selfcheckProblems(runs);
    console.log(problems.length ? `SELF-CHECK FAILED:\n${problems.join("\n")}` : "SELF-CHECK PASSED (the markers still need checking by hand against a screen recording once)");
    process.exit(problems.length ? 1 : 0);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main().catch((e) => (console.error(e.message), process.exit(2)));
