#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The typing stress run on a build, for CI: starts a portable on a data folder of its own, runs the stress scenario
// (typing-backlog-lab.mjs's default: ten streaming panes, a hundred keys a second, then a held key) against it, and writes what
// it found as a short table to the job summary.
//
//   node scripts/perf/typing-stress-ci.mjs --portable <dir> --out <dir> [--port 9333] [--agents 10] [--lines 600]
//        [--build <label for the summary>] [--claude-version <the stand-in Claude version the build's srv looks for>]
//
// REPORT ONLY. It always exits 0: a run that could not be made says so in the summary and in the log, and no number here fails
// a build. The headline is the count of frames over 250 ms in the scenario (the number D7b of the typing spec gates on, once
// the run-to-run spread is known from enough runs); beside it the lab's own verdict figures, and whether the panes were busy
// enough for the run to count (a busy median under 90 voids the run: it is reported as void, not as a result).
import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { generateConversation } from "./memory-lab/lib/conversation.mjs";
import { launchWithSettings, portableExe } from "./memory-lab/lib/driver.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));

/** The two measured phases of the lab's result for the "before" variant, or null when it holds none. */
export function phasesOf(result) {
    const trial = result?.results?.before?.[0];
    if (!trial?.visible && !trial?.held) return null;
    return { visible: trial.visible ?? null, held: trial.held ?? null };
}

/** A phase counts when the panes were busy enough while it ran (the lab marks it `valid: 0` when they were not). */
const counts = (p) => p != null && p.valid !== 0;

/** Frames over 250 ms across the typing phases that count: the headline number. A void phase adds nothing. */
export function framesOver250(phases) {
    return [phases.visible, phases.held].filter(counts).reduce((n, p) => n + (p.loafOver250 ?? 0), 0);
}

const cell = (v) => (v == null ? "-" : String(v));

/** The job summary, as Markdown, for a finished run (`phases` from `phasesOf`) or one that could not be made (`problem`). */
export function summaryMarkdown({ phases, problem, build }) {
    const head = `### Typing stress run (report only)${build ? `: ${build}` : ""}`;
    if (!phases) return `${head}\n\nThe run could not be made: ${problem ?? "the lab left no result"}. Nothing is judged from it.\n`;
    const v = phases.visible;
    const h = phases.held;
    // Void only when no phase counts; one void phase (the held key runs after the streams have mostly ended) is left out.
    const void_ = !counts(v) && !counts(h);
    const rows = [
        "| phase | keys that waited 16 ms+ | delay p95 ms | presentation p95 ms | frames over 100 ms | frames over 250 ms | longest frame ms | slow flushes | busy median % | counts |",
        "|---|---|---|---|---|---|---|---|---|---|",
    ];
    for (const [name, p] of [["typing 100 keys/s", v], ["held key", h]]) {
        if (!p) continue;
        rows.push(
            `| ${name} | ${cell(p.slowKeys)} | ${cell(p.delayP95)} | ${cell(p.presentP95)} | ${cell(p.loafOver100)} | ${cell(p.loafOver250)} | ${cell(p.loafMax)} | ${cell(p.slowFlushes)} | ${cell(p.busyMedian)} | ${p.valid === 0 ? "void, not counted" : "yes"} |`
        );
    }
    const lines = [
        head,
        "",
        void_
            ? `**Void: the panes were not busy enough (a busy median under 90). The figures below are not a result.**`
            : `**Frames over 250 ms: ${framesOver250(phases)}**${counts(v) && counts(h) ? "" : " (the phase marked void is not counted)"}`,
        "",
        ...rows,
    ];
    if (v?.recalcsPerKey != null) lines.push("", `Style recalculations per key ${cell(v.recalcsPerKey)}, layouts per key ${cell(v.layoutsPerKey)}.`);
    if (h?.lagMax != null) lines.push("", `Held key: the composer lagged at most ${cell(h.lagMax)} keys, catching up in at most ${cell(h.catchUpMax)} ms.`);
    return `${lines.join("\n")}\n`;
}

function parse(argv) {
    const get = (k, d) => {
        const i = argv.indexOf(k);
        return i >= 0 ? argv[i + 1] : d;
    };
    return {
        portable: get("--portable", ""),
        out: resolve(get("--out", "typing-stress-out")),
        port: Number(get("--port", 9333)),
        agents: Number(get("--agents", 10)),
        lines: Number(get("--lines", 600)),
        build: get("--build", ""),
        claudeVersion: get("--claude-version", ""),
    };
}

/** Runs the lab on the instance's port; resolves with its exit code. */
function runLab(args, home, labOut) {
    return new Promise((done) => {
        const child = spawn(
            process.execPath,
            [join(here, "typing-backlog-lab.mjs"), "--home", home, "--port", String(args.port), "--agents", String(args.agents), "--lines", String(args.lines), "--out", labOut, ...(args.claudeVersion ? ["--claude-version", args.claudeVersion] : [])],
            { stdio: "inherit" }
        );
        child.on("exit", (code) => done(code ?? 1));
        child.on("error", () => done(1));
    });
}

async function main() {
    const args = parse(process.argv.slice(2));
    mkdirSync(args.out, { recursive: true });
    const finish = (md) => {
        console.log(md);
        writeFileSync(join(args.out, "typing-stress-summary.md"), md);
        if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `${md}\n`);
    };
    let instance = null;
    try {
        const exe = portableExe(resolve(args.portable));
        if (!args.portable || !existsSync(exe)) throw new Error(`no portable build at ${args.portable || "(--portable not given)"}`);
        const home = join(args.out, "home");
        const script = join(args.out, "typing-lab-conversation.json");
        writeFileSync(script, JSON.stringify(generateConversation({ turns: 40, seed: 1, realistic: true })));
        instance = await launchWithSettings({ exe, home, port: args.port, script, log: join(args.out, "instance.log") }, {});
        const labOut = join(args.out, "lab");
        const code = await runLab(args, home, labOut);
        const resultFile = join(labOut, "typing-backlog-lab.json");
        const phases = existsSync(resultFile) ? phasesOf(JSON.parse(readFileSync(resultFile, "utf8"))) : null;
        finish(summaryMarkdown({ phases, problem: phases ? null : `the lab exited ${code} without a result`, build: args.build }));
    } catch (e) {
        finish(summaryMarkdown({ phases: null, problem: e instanceof Error ? e.message : String(e), build: args.build }));
    } finally {
        if (instance) await instance.stop().catch(() => {});
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    await main();
    process.exit(0);
}
