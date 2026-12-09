// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One product on one host: its first, cold and warm launches and its memory passes, each written to the results folder as a run file,
// stopping when the time cap is reached. It is the lab's one command; the report generator reads what it wrote. It takes the screen and
// keyboard of the host (the window products), so it runs only under a lab card.
//
//   node scripts/perf/competitive/campaign.mjs --product agentmux --portable <build folder> --host <id> --hosts <hosts.json> --out <results folder> [--first 1] [--cold 0] [--warm 10] [--memory 1] [--states S0] [--cap-minutes 45] [--profile monthly|full|selfcheck]
//   node scripts/perf/competitive/campaign.mjs --product hermes-desktop [--exe <program>] --host <id> --hosts <hosts.json> --out <results folder> ...
//
// A product's own terms gate (products.json) decides whether it may run. Cold launches need the host's `coldCommand` (a restore or reboot step set by its custodian); the runner runs it, after the quiet check.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.

import { execFileSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { loadAdapter } from "./core/adapter.mjs";
import { CONFIG_DIR, configHash, gate, loadHosts, loadProducts } from "./core/config.mjs";
import { writeRun } from "./core/results.mjs";
import { runLaunch, runMemory } from "./core/runner.mjs";
import { createDriver, PLATFORM_OF } from "./platform/index.mjs";

/** The runs to make, in order: first launches, then cold, then warm, then memory passes; each `{ kind, seq }`. */
export function planRuns({ first = 1, cold = 0, warm = 10, memory = 1 } = {}) {
    const runs = [];
    for (const [kind, n] of [["first", first], ["cold", cold], ["warm", warm], ["memory", memory]]) for (let seq = 1; seq <= n; seq++) runs.push({ kind, seq });
    return runs;
}

/**
 * Makes each planned run with `make(run)` (which resolves with `{ run }` or `{ skipped }`), writing each one as it ends. Stops before a
 * run that would start after the cap, and says how many were left. `write(run)` stores a run; `log(line)` prints.
 */
export async function execute({ plan, make, write, now = () => Date.now(), capMs, log = console.log }) {
    const begun = now();
    const done = [];
    for (const step of plan) {
        if (capMs != null && now() - begun >= capMs) {
            log(`the time cap was reached: ${plan.length - done.length} run(s) were not made`);
            break;
        }
        const r = await make(step);
        if (r.skipped) throw new Error(`the host is not quiet: ${r.skipped}`);
        write(r.run);
        done.push(r.run);
        log(`${r.run.runId}: ${r.run.valid ? "valid" : "invalid"} ${JSON.stringify(r.run.markers)} ${r.run.invalidReasons.join("; ")}`);
        for (const note of r.run.notes) log(`  NOTE ${note}`);
    }
    return done;
}

const NUMBERS = ["first", "cold", "warm", "memory", "cap-minutes"];

/** The profiles a run file may name (the run schema's list); the default is the standing series. */
export const PROFILES = ["monthly", "full", "selfcheck"];
export const DEFAULT_PROFILE = "monthly";

export function args(argv) {
    const out = {};
    for (let i = 0; i < argv.length; i += 2) out[argv[i].replace(/^--/, "")] = argv[i + 1];
    for (const need of ["product", "host", "hosts", "out"]) if (!out[need]) throw new Error(`--${need} is required`);
    for (const k of NUMBERS) if (out[k] != null) out[k] = Number(out[k]);
    out.profile ??= DEFAULT_PROFILE;
    if (!PROFILES.includes(out.profile)) throw new Error(`--profile ${out.profile} is not one of ${PROFILES.join(", ")}`);
    out.states = out.states ? out.states.split(",") : ["S0"];
    return out;
}

async function main() {
    const a = args(process.argv.slice(2));
    const host = loadHosts(a.hosts).find((h) => h.id === a.host);
    if (!host) throw new Error(`host ${a.host} is not in ${a.hosts}`);
    if (process.platform !== PLATFORM_OF[host.os]) throw new Error("this host's operating system is not the one the hosts file says");
    const product = gate(loadProducts().find((p) => p.id === a.product), "run");
    if (product.kind === "cli") throw new Error("a command-line product is measured by its own run (selfcheck.mjs --product): the campaign is for window products so far");
    if ((a.cold ?? 0) > 0 && !host.coldCommand) throw new Error(`host ${host.id} has no coldCommand (a restore or reboot step), so cold launches cannot be made: ask for --cold 0`);
    const adapter = await loadAdapter(product.adapter);
    const driver = await createDriver(host.os);
    const harness = { commit: execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim(), configHash: configHash(join(CONFIG_DIR, "products.json"), join(CONFIG_DIR, "profiles.json")) };
    const home = mkdtempSync(join(tmpdir(), "campaign-home-"));
    const ctx = { ...(a.portable ? { portable: a.portable } : {}), ...(a.exe ? { exe: a.exe } : {}), home, evidenceRoot: join(a.out, "evidence") };
    const base = { driver, adapter, product, host, harness, profile: a.profile, ctx };
    const make = async ({ kind, seq }) => {
        if (kind === "memory") return runMemory({ ...base, seq, states: a.states });
        return runLaunch({ ...base, kind, seq, ctx: { ...ctx, fresh: kind === "first" } });
    };
    const runs = await execute({ plan: planRuns({ first: a.first, cold: a.cold, warm: a.warm, memory: a.memory }), make, write: (r) => writeRun(a.out, r), capMs: a["cap-minutes"] != null ? a["cap-minutes"] * 60000 : null });
    console.log(`${runs.length} run(s) written under ${a.out}; pictures of the window at each step: ${join(a.out, "evidence")}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main().catch((e) => (console.error(e.message), process.exit(2)));
