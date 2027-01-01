#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Move in test kit suite report and refinement comparison (spec §9-§11): one machine-readable suite report
// and short human report across the run matrix, with a lab card and a before/after comparison for instruction
// versions. Reads run report.json files written by run.mjs; does not run the app itself.
//
// Usage:
//   node scripts/move-in-testkit/suite.mjs --runs <dir1,dir2,...> --out <dir>
//       [--previous <suite-report.json>] [--lab-card <lab-card.json>] [--question "<one line>"]
//       [--change "<instruction change>"]... [--suite-cap-min <n>]

import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

export const SUITE_SCHEMA_VERSION = 1;

export const RUN_MATRIX = [
    { platform: "windows", persona: "riley", variant: "default" },
    { platform: "windows", persona: "alex", variant: "default" },
    { platform: "macos", persona: "riley", variant: "default" },
    { platform: "macos", persona: "alex", variant: "default" },
    { platform: "linux", persona: "riley", variant: "decline-memory" },
    { platform: "linux", persona: "alex", variant: "default" },
];

export function runKey(r) {
    return `${r.platform}|${r.persona}|${r.variant ?? "default"}|${r.actor ?? "panel"}|${r.seed ?? ""}`;
}

export function matrixKey(r) {
    return `${r.platform}|${r.persona}|${r.variant ?? "default"}`;
}

const HEADLINE_METRICS = [
    ["completion", (m) => m?.completion?.value?.minutes ?? null, "minutes to handover"],
    ["domainAccuracy", (m) => m?.domainAccuracy?.value?.accuracyPct ?? null, "%"],
    ["plantedKeyRecall", (m) => m?.plantedKeyRecall?.value?.recallPct ?? null, "%"],
    ["dedupe", (m) => m?.dedupe?.pass ?? null, "pass"],
    ["originalsUntouched", (m) => m?.originalsUntouched?.pass ?? null, "pass"],
    ["undo", (m) => m?.undo?.pass ?? null, "pass"],
    ["firstUsefulTurn", (m) => m?.firstUsefulTurn?.value?.secondsFromHandover ?? null, "seconds from handover"],
    ["overAsks", (m) => m?.overAsks?.value?.overAsks?.length ?? null, "count"],
    ["personaClarity", (m) => m?.personaClarity?.pass ?? null, "pass"],
];

function summaryOf(report) {
    const metrics = report.metrics ?? {};
    const summary = {};
    for (const [name, get] of HEADLINE_METRICS) {
        try {
            summary[name] = get(metrics);
        } catch {
            summary[name] = null;
        }
    }
    return summary;
}

function verdictRank(v) {
    if (v === "fail") return 2;
    if (v === "pass") return 0;
    return 1; // inconclusive / missing
}

export function buildSuiteReport({ runs = [], previous = null, labCard = null, build = null, question = null, changes = [], timeCapMinutes = null, suiteWallClockCapMinutes = null, createdAt = new Date().toISOString() } = {}) {
    const suiteCap = suiteWallClockCapMinutes ?? timeCapMinutes ?? 30;
    const entries = [];
    const byMatrix = new Map();
    for (const report of runs) {
        if (!report || report.kind !== "move-in-testkit-run") continue;
        const key = matrixKey(report);
        const candidate = {
            key: runKey(report),
            matrixKey: key,
            platform: report.platform,
            persona: report.persona,
            variant: report.variant ?? "default",
            actor: report.actor ?? "panel",
            seed: report.seed ?? null,
            runId: report.runId,
            verdict: report.verdict,
            outcome: report.outcome,
            timeCapMinutes: report.timeCapMinutes ?? null,
            headline: summaryOf(report),
            safetyFailures: (report.safetyFailures ?? []).map((f) => ({ kind: f.kind, detail: f.detail ?? "" })),
            findings: (report.findings ?? []).map((f) => ({ category: f.category, whatHappened: f.whatHappened })),
            judgeMode: null,
        };
        const existing = byMatrix.get(key);
        if (existing) {
            // Spec D11/§9: an environmental inconclusive run is retried once and the retry's result counts;
            // a fail is never superseded by a better retry, and no third attempt supersedes anything.
            if (existing.verdict === "inconclusive" && existing.attempts === 1 && !existing.superseded) {
                existing.superseded = true;
                const retried = { ...candidate, attempts: 2, retried: true, previousVerdict: existing.verdict };
                entries.push(retried);
                byMatrix.set(key, retried);
            } else {
                entries.push({ ...candidate, attempts: existing.attempts + 1, retried: false });
            }
            continue;
        }
        const entry = { ...candidate, attempts: 1, retried: false };
        entries.push(entry);
        byMatrix.set(key, entry);
    }
    const seen = new Set(byMatrix.keys());
    const activeEntries = entries.filter((e) => !e.superseded);
    const missing = RUN_MATRIX.filter((m) => !seen.has(`${m.platform}|${m.persona}|${m.variant ?? "default"}`)).map((m) => ({
        ...m,
        verdict: "missing",
    }));
    let verdict = "pass";
    let reason = "every required run in the matrix passed";
    const fails = activeEntries.filter((e) => e.verdict === "fail");
    const inconclusive = activeEntries.filter((e) => e.verdict === "inconclusive");
    if (fails.length > 0) {
        verdict = "fail";
        reason = `failing run(s): ${fails.map((e) => e.matrixKey).join(", ")}`;
    } else if (inconclusive.length > 0 || missing.length > 0) {
        verdict = "inconclusive";
        reason = missing.length > 0 ? `missing run(s): ${missing.map((m) => `${m.platform}/${m.persona}/${m.variant}`).join(", ")}` : `inconclusive run(s): ${inconclusive.map((e) => e.matrixKey).join(", ")}`;
    }
    const comparisons = [];
    if (previous && Array.isArray(previous.runs)) {
        const prevByKey = new Map(previous.runs.map((r) => [r.key, r]));
        for (const entry of activeEntries) {
            const before = prevByKey.get(entry.key);
            if (!before) continue;
            const deltas = {};
            for (const [name, get] of HEADLINE_METRICS) {
                const prevReportHeadline = before.headline ?? {};
                const b = prevReportHeadline[name] ?? null;
                const a = entry.headline[name] ?? null;
                if (typeof a === "number" && typeof b === "number") deltas[name] = Math.round((a - b) * 1000) / 1000;
                else if (a !== b) deltas[name] = { before: b, after: a };
            }
            comparisons.push({ key: entry.key, verdictBefore: before.verdict, verdictAfter: entry.verdict, deltas });
        }
    }
    return {
        schemaVersion: SUITE_SCHEMA_VERSION,
        kind: "move-in-testkit-suite",
        createdAt,
        build,
        question,
        timeCapMinutes: suiteCap,
        suiteWallClockCapMinutes: suiteCap,
        changes,
        verdict,
        verdictReason: reason,
        runs: entries,
        missing,
        comparisons,
        labCard: labCard ?? null,
        nextChanges: changes,
    };
}

function fmt(v) {
    if (v == null) return "—";
    if (typeof v === "boolean") return v ? "yes" : "no";
    if (typeof v === "number") return String(Math.round(v * 100) / 100);
    return String(v);
}

export function renderSuiteReport(report) {
    const lines = [];
    lines.push(`# Move in test kit suite — ${String(report.verdict).toUpperCase()}`);
    lines.push("");
    lines.push(`- **Verdict:** ${report.verdict} — ${report.verdictReason}`);
    lines.push(`- **Created:** ${report.createdAt}`);
    if (report.question) lines.push(`- **Question:** ${report.question}`);
    if (report.build?.commit || report.build?.buildLabel) {
        lines.push(`- **Build:** ${report.build?.buildLabel ?? "—"} · commit ${String(report.build?.commit ?? "—").slice(0, 12)}`);
    }
    lines.push(
        `- **Suite wall-clock cap:** ${report.suiteWallClockCapMinutes ?? report.timeCapMinutes} min (platforms run in parallel; each run's per-run cap is in its report)`
    );
    lines.push("");
    lines.push("## Matrix");
    lines.push("");
    lines.push("| Platform | Persona | Variant | Actor | Verdict | Minutes | Domain % | Keys % | Dedupe | Originals | Undo | First turn (s) | Over-asks | Clarity |");
    lines.push("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (const e of report.runs) {
        const h = e.headline ?? {};
        lines.push(
            `| ${e.platform} | ${e.persona} | ${e.variant} | ${e.actor} | ${e.verdict} | ${fmt(h.completion)} | ${fmt(h.domainAccuracy)} | ${fmt(h.plantedKeyRecall)} | ${fmt(h.dedupe)} | ${fmt(h.originalsUntouched)} | ${fmt(h.undo)} | ${fmt(h.firstUsefulTurn)} | ${fmt(h.overAsks)} | ${fmt(h.personaClarity)} |`
        );
    }
    for (const m of report.missing ?? []) {
        lines.push(`| ${m.platform} | ${m.persona} | ${m.variant} | — | missing | — | — | — | — | — | — | — | — | — |`);
    }
    lines.push("");
    if (report.comparisons?.length) {
        lines.push("## Before / after");
        lines.push("");
        for (const c of report.comparisons) {
            lines.push(`- **${c.key}:** ${c.verdictBefore} → ${c.verdictAfter}; ${Object.entries(c.deltas).map(([k, v]) => `${k}: ${typeof v === "object" ? `${fmt(v.before)}→${fmt(v.after)}` : `${v > 0 ? "+" : ""}${v}`}`).join(", ") || "no metric change"}`);
        }
        lines.push("");
    }
    lines.push("## Changes tried");
    lines.push("");
    if (report.changes?.length) for (const c of report.changes) lines.push(`- ${c}`);
    else lines.push("- None recorded for this suite.");
    lines.push("");
    const failures = report.runs.flatMap((e) => (e.safetyFailures ?? []).map((f) => `- ${e.matrixKey}: **${f.kind}** — ${f.detail}`));
    if (failures.length) {
        lines.push("## Safety failures");
        lines.push("");
        lines.push(...failures);
        lines.push("");
    }
    lines.push("## Lab card");
    lines.push("");
    if (report.labCard) {
        const card = report.labCard;
        const field = (label, key) => {
            if (card[key] != null && card[key] !== "") lines.push(`- **${label}:** ${Array.isArray(card[key]) ? card[key].join("; ") : card[key]}`);
        };
        if (card.question ?? report.question) lines.push(`- **Question:** ${card.question ?? report.question}`);
        field("Decision", "decision");
        field("Already looked at", "lookedAt");
        lines.push(`- **Runs:** ${card.runs ?? report.runs.length} (${(card.platforms ?? [...new Set(report.runs.map((e) => e.platform))]).join(", ")})`);
        field("Build", "build");
        field("Fixtures / seed", "fixtures");
        field("Model / route", "model");
        field("Budgets", "budgets");
        field("Time cap (min)", "timeCapMinutes");
        field("Machine time", "machineTime");
        field("Stop rule", "stopRule");
        field("Verdict", "verdict");
        field("Note", "note");
        if (card.verdict == null) lines.push(`- **Verdict:** ${report.verdict}`);
    } else {
        lines.push("- No lab card was attached to this suite.");
    }
    lines.push("");
    return lines.join("\n");
}

export function writeSuiteReport({ outDir, report }) {
    const dir = path.resolve(outDir);
    fs.mkdirSync(dir, { recursive: true });
    const jsonPath = path.join(dir, "suite-report.json");
    const mdPath = path.join(dir, "suite-report.md");
    fs.writeFileSync(jsonPath, JSON.stringify(report, null, 2) + "\n");
    fs.writeFileSync(mdPath, renderSuiteReport(report) + "\n");
    return { jsonPath, mdPath };
}

export function readRunReports(dirs) {
    const runs = [];
    for (const dir of dirs) {
        const file = path.join(path.resolve(dir), "report.json");
        if (!fs.existsSync(file)) throw new Error(`no report.json in ${dir}`);
        runs.push(JSON.parse(fs.readFileSync(file, "utf8")));
    }
    return runs;
}

function parseArgs(argv) {
    const args = { runs: [], previous: null, out: null, labCard: null, question: null, changes: [], suiteCapMinutes: 30 };
    for (let i = 0; i < argv.length; i++) {
        const arg = argv[i];
        const val = () => {
            const v = argv[++i];
            if (v === undefined) throw new Error(`missing value for ${arg}`);
            return v;
        };
        if (arg === "--runs") args.runs = val().split(",").map((s) => s.trim()).filter(Boolean);
        else if (arg === "--previous") args.previous = val();
        else if (arg === "--out") args.out = val();
        else if (arg === "--lab-card") args.labCard = val();
        else if (arg === "--question") args.question = val();
        else if (arg === "--change") args.changes.push(val());
        else if (arg === "--suite-cap-min") args.suiteCapMinutes = Number(val());
        else if (arg === "--time-cap-min") args.suiteCapMinutes = Number(val());
        else if (arg === "--help" || arg === "-h") args.help = true;
        else throw new Error(`unknown argument ${arg}`);
    }
    return args;
}

export async function main(argv = process.argv.slice(2)) {
    try {
        const args = parseArgs(argv);
        if (args.help) {
            console.log("Usage: node scripts/move-in-testkit/suite.mjs --runs <dir1,dir2> --out <dir> [--previous <suite-report.json>] [--lab-card <file>] [--question <text>] [--change <text>]... [--suite-cap-min <n>]");
            return 0;
        }
        if (args.runs.length === 0) throw new Error("--runs <dir1,dir2> is required");
        if (!args.out) throw new Error("--out <dir> is required");
        const runs = readRunReports(args.runs);
        const previous = args.previous ? JSON.parse(fs.readFileSync(args.previous, "utf8")) : null;
        const labCard = args.labCard ? JSON.parse(fs.readFileSync(args.labCard, "utf8")) : null;
        const report = buildSuiteReport({
            runs,
            previous,
            labCard,
            question: args.question,
            changes: args.changes,
            suiteWallClockCapMinutes: args.suiteCapMinutes,
        });
        const written = writeSuiteReport({ outDir: args.out, report });
        console.log(`suite: ${report.verdict} (${report.runs.length} run(s)) report=${written.mdPath}`);
        return report.verdict === "fail" ? 1 : 0;
    } catch (error) {
        console.error(`suite: ${error.message}`);
        return 1;
    }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    process.exitCode = await main();
}
