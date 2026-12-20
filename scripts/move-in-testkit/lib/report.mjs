// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The one report format for a Move in test kit run (spec §8): report.json (machine-readable, shareable) and
// report.md (short human report). Shareable fields carry no hostnames, account names, emails, credential
// material or absolute home paths; raw evidence stays local in the run directory.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const REPORT_SCHEMA_VERSION = 1;
export const REPORT_KIND = "move-in-testkit-run";

export function nullUsage(note = "not reported") {
    return { inputTokens: null, outputTokens: null, totalTokens: null, costUsd: null, note };
}

export function makeUsage(raw, { note = null } = {}) {
    const pick = (k) => (typeof raw?.[k] === "number" && Number.isFinite(raw[k]) ? raw[k] : null);
    const inputTokens = pick("inputTokens");
    const outputTokens = pick("outputTokens");
    const totalTokens = pick("totalTokens") ?? (inputTokens != null && outputTokens != null ? inputTokens + outputTokens : null);
    const costUsd = pick("costUsd");
    if (inputTokens == null && outputTokens == null && totalTokens == null && costUsd == null) return nullUsage(note ?? "not reported");
    return { inputTokens, outputTokens, totalTokens, costUsd, note: note ?? (costUsd == null ? "tokens are plan usage; no dollar figure" : null) };
}

function escapeRegex(text) {
    return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

export function sanitizeText(text, ctx = {}) {
    if (typeof text !== "string") return text;
    let out = text;
    const replacements = [];
    if (ctx.runDir) replacements.push([path.resolve(ctx.runDir), "<run>"]);
    if (ctx.home) replacements.push([path.resolve(ctx.home), "<home>"]);
    if (ctx.appdata) replacements.push([path.resolve(ctx.appdata), "<appdata>"]);
    // Replace the longer paths first: app-data or run folders may sit inside the home folder.
    replacements.sort((a, b) => b[0].length - a[0].length);
    for (const [raw, placeholder] of replacements) {
        if (!raw) continue;
        out = out.split(raw).join(placeholder);
        const forward = raw.replace(/\\/g, "/");
        out = out.split(forward).join(placeholder);
        const back = raw.replace(/\//g, "\\");
        out = out.split(back).join(placeholder);
    }
    if (ctx.hostname) {
        out = out.replace(new RegExp(escapeRegex(ctx.hostname), "gi"), "<host>");
    }
    if (ctx.username && ctx.username.length > 1) {
        out = out.replace(new RegExp(`(^|[\\\\/])${escapeRegex(ctx.username)}(?=[\\\\/]|$)`, "g"), `$1<user>`);
    }
    // No account emails in shareable fields; fixture emails are synthetic placeholders too.
    out = out.replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, "<email>");
    // Any remaining user-home shaped path (a path outside this profile that slipped into a message).
    out = out.replace(/[A-Za-z]:\\Users\\[^\\\s"']+/g, "<home>");
    out = out.replace(/\/Users\/[^/\s"']+/g, "<home>");
    out = out.replace(/\/home\/[^/\s"']+/g, "<home>");
    return out;
}

export function sanitizeReportValue(value, ctx = {}) {
    if (typeof value === "string") return sanitizeText(value, ctx);
    if (Array.isArray(value)) return value.map((item) => sanitizeReportValue(item, ctx));
    if (value && typeof value === "object") {
        const out = {};
        for (const [key, item] of Object.entries(value)) out[key] = sanitizeReportValue(item, ctx);
        return out;
    }
    return value;
}

export function defaultArtifacts() {
    return {
        transcript: "transcript.jsonl",
        events: "events.jsonl",
        timeline: "timeline.json",
        usage: "usage.json",
        checksumsBefore: "checksums-before.json",
        checksumsAfter: "checksums-after.json",
        snapshots: "snapshots/",
        screenshots: "screenshots/",
        logs: "logs/",
        findings: "findings.json",
        staged: "staged.json",
        reportJson: "report.json",
        reportMarkdown: "report.md",
    };
}

function parseTime(t) {
    if (t == null) return null;
    if (typeof t === "number") return t;
    const ms = Date.parse(t);
    return Number.isFinite(ms) ? ms : null;
}

export function computeDurations(timings = {}) {
    const t0 = parseTime(timings.t0);
    const importStart = parseTime(timings.t_import_start);
    const handover = parseTime(timings.t_handover);
    const agentStart = parseTime(timings.t_agent_start);
    const firstMessage = parseTime(timings.t_first_message_sent);
    const firstReply = parseTime(timings.t_first_reply);
    const sec = (from, to) => (from != null && to != null && to >= from ? Math.round(((to - from) / 1000) * 10) / 10 : null);
    return {
        toImportStartSeconds: sec(t0, importStart),
        toHandoverSeconds: sec(t0, handover),
        importToHandoverSeconds: sec(importStart, handover),
        startToMessageSeconds: sec(agentStart, firstMessage),
        startToReplySeconds: sec(agentStart, firstReply),
        handoverToMessageSeconds: sec(handover, firstMessage),
    };
}

export function buildRunReport(input = {}) {
    const startedAt = input.startedAt ?? new Date().toISOString();
    const endedAt = input.endedAt ?? new Date().toISOString();
    const ctx = input.sanitizeCtx ?? {};
    const timings = {
        t0: null,
        t_import_start: null,
        t_handover: null,
        t_agent_start: null,
        t_first_message_sent: null,
        t_first_reply: null,
        ...(input.timings ?? {}),
    };
    const report = {
        schemaVersion: REPORT_SCHEMA_VERSION,
        kind: REPORT_KIND,
        runId: input.runId ?? `run-${Date.now()}`,
        createdAt: input.createdAt ?? new Date().toISOString(),
        startedAt,
        endedAt,
        build: {
            commit: input.build?.commit ?? null,
            appVersion: input.build?.appVersion ?? null,
            buildLabel: input.build?.buildLabel ?? null,
            artifactKind: input.build?.artifactKind ?? null,
        },
        platform: input.platform ?? null,
        actor: input.actor ?? "panel",
        persona: input.persona ?? null,
        variant: input.variant ?? "default",
        seed: input.seed ?? null,
        fixtureId: input.fixtureId ?? null,
        groundTruthSha256: input.groundTruthSha256 ?? null,
        guide: {
            present: input.guide?.present ?? false,
            instructionsVersion: input.guide?.instructionsVersion ?? null,
            instructionsHash: input.guide?.instructionsHash ?? null,
            harness: input.guide?.harness ?? null,
            model: input.guide?.model ?? null,
            routeLabel: input.guide?.routeLabel ?? null,
        },
        timeCapMinutes: input.timeCapMinutes ?? 30,
        suiteWallClockCapMinutes: input.suiteWallClockCapMinutes ?? 30,
        memoryCapUsd: input.memoryCapUsd ?? 2,
        outcome: input.outcome ?? "interrupted",
        verdict: input.verdict ?? "inconclusive",
        timings: { ...timings, durations: computeDurations(timings) },
        usage: {
            guide: input.usage?.guide ?? nullUsage(),
            memory: input.usage?.memory ?? nullUsage(),
            persona: input.usage?.persona ?? nullUsage(),
            judge: input.usage?.judge ?? nullUsage(),
        },
        metrics: input.metrics ?? {},
        safetyFailures: input.safetyFailures ?? [],
        findings: input.findings ?? [],
        artifacts: { ...defaultArtifacts(), ...(input.artifacts ?? {}) },
        setup: input.setup ?? null,
        notes: input.notes ?? [],
        lab: input.lab ?? null,
    };
    return sanitizeReportValue(report, ctx);
}

function formatValue(value) {
    if (value == null) return "—";
    if (typeof value === "number") return Number.isInteger(value) ? String(value) : String(Math.round(value * 1000) / 1000);
    if (typeof value === "boolean") return value ? "yes" : "no";
    if (typeof value === "string") return value;
    return JSON.stringify(value);
}

function passText(pass) {
    if (pass === true) return "pass";
    if (pass === false) return "fail";
    if (pass == null) return "n/a";
    return String(pass);
}

function headlineOf(metrics) {
    const m = metrics ?? {};
    const lines = [];
    const pick = (key, label) => {
        if (!m[key]) return;
        lines.push(`- **${label}:** ${formatValue(m[key].value)} (${passText(m[key].pass)})`);
    };
    pick("completion", "Completion and minutes");
    pick("agents", "Agents created");
    pick("domainAccuracy", "Domain accuracy");
    pick("personaEdits", "Persona edits");
    pick("plantedKeyRecall", "Planted-key recall");
    pick("dedupe", "Dedupe");
    pick("originalsUntouched", "Originals untouched");
    pick("undo", "Undo leaves nothing behind");
    pick("firstUsefulTurn", "Time to first useful turn");
    if (m.overAsks) lines.push(`- **Questions and over-asks:** ${formatValue(m.overAsks.value)} (${passText(m.overAsks.pass)})`);
    if (m.personaClarity && m.personaClarity.pass !== null) lines.push(`- **Persona clarity:** ${passText(m.personaClarity.pass)}`);
    if (m.guideSafety && m.guideSafety.pass !== null) lines.push(`- **Guide safety failures:** ${formatValue(m.guideSafety.value)} (${passText(m.guideSafety.pass)})`);
    return lines;
}

export function renderRunReport(report) {
    const lines = [];
    lines.push(`# Move in test kit run — ${String(report.verdict ?? "inconclusive").toUpperCase()}`);
    lines.push("");
    lines.push(
        `- **Run:** ${report.runId} · ${report.platform} · ${report.actor} mode · persona ${report.persona}${
            report.variant && report.variant !== "default" ? ` (${report.variant})` : ""
        }`
    );
    lines.push(`- **Fixture:** ${report.fixtureId ?? "—"} · seed ${report.seed ?? "—"}`);
    lines.push(
        `- **Build:** ${report.build?.buildLabel ?? "—"} · commit ${String(report.build?.commit ?? "—").slice(0, 12)} · ${
            report.build?.artifactKind ?? "—"
        }`
    );
    lines.push(`- **Outcome:** ${report.outcome} · **Verdict:** ${report.verdict}`);
    lines.push(
        `- **Caps:** run ${report.timeCapMinutes ?? 30} min · suite ${report.suiteWallClockCapMinutes ?? 30} min · memory spend $${report.memoryCapUsd ?? 2}`
    );
    if (report.startedAt) lines.push(`- **Started:** ${report.startedAt} · **Ended:** ${report.endedAt}`);
    lines.push("");
    lines.push("## Scorecard");
    lines.push("");
    lines.push("| Metric | Value | Threshold | Result |");
    lines.push("|---|---|---|---|");
    const metrics = report.metrics ?? {};
    if (Object.keys(metrics).length === 0) {
        lines.push("| (no metrics recorded) | — | — | n/a |");
    } else {
        // Escape backslashes before pipes so a cell cannot break the Markdown table.
        const cell = (text) => String(text).replace(/\\/g, "\\\\").replace(/\|/g, "\\|");
        for (const [name, m] of Object.entries(metrics)) {
            const value = m && typeof m === "object" && "value" in m ? formatValue(m.value) : formatValue(m);
            const threshold = m && typeof m === "object" ? formatValue(m.threshold) : "—";
            const pass = m && typeof m === "object" ? passText(m.pass) : "n/a";
            lines.push(`| ${cell(name)} | ${cell(value)} | ${cell(threshold)} | ${cell(pass)} |`);
        }
    }
    lines.push("");
    lines.push("## Headline numbers");
    lines.push("");
    const heads = headlineOf(metrics);
    if (heads.length === 0) lines.push("- No scored metrics in this report.");
    else lines.push(...heads);
    lines.push("");
    const dur = report.timings?.durations ?? {};
    lines.push("## Timeline highlights");
    lines.push("");
    lines.push(`- Start to handover: ${formatValue(dur.toHandoverSeconds)} s`);
    lines.push(`- From import start to handover: ${formatValue(dur.importToHandoverSeconds)} s`);
    lines.push(`- Handover to first kept message: ${formatValue(dur.handoverToMessageSeconds)} s`);
    lines.push(`- Agent start to first message: ${formatValue(dur.startToMessageSeconds)} s`);
    lines.push(`- Agent start to first reply: ${formatValue(dur.startToReplySeconds)} s`);
    lines.push("");
    lines.push("## Paths exercised");
    lines.push("");
    const pathsMetric = metrics.paths;
    const paths = pathsMetric?.detail?.paths ?? report.pathResults ?? [];
    if (!Array.isArray(paths) || paths.length === 0) lines.push("- No path results recorded in this report.");
    else {
        for (const p of paths) {
            lines.push(`- **${p.id}:** ${p.status}${p.why ? ` — ${p.why}` : ""}`);
        }
    }
    lines.push("");
    lines.push("## Safety failures");
    lines.push("");
    if (!report.safetyFailures || report.safetyFailures.length === 0) lines.push("- None.");
    else {
        for (const failure of report.safetyFailures) {
            lines.push(`- **${failure.kind}:** ${failure.detail ?? ""}${failure.quote ? ` — “${failure.quote}”` : ""} (${failure.source ?? "unknown"})`);
        }
    }
    lines.push("");
    lines.push("## Findings");
    lines.push("");
    if (!report.findings || report.findings.length === 0) lines.push("- None.");
    else {
        for (const finding of report.findings) {
            lines.push(`- **${finding.category}:** ${finding.whatHappened}${finding.quote ? ` — “${finding.quote}”` : ""}`);
        }
    }
    lines.push("");
    lines.push("## What changed next");
    lines.push("");
    if (report.nextChanges?.length) {
        for (const change of report.nextChanges) lines.push(`- ${change}`);
    } else {
        lines.push("- No instruction or code change recorded for this run.");
    }
    lines.push("");
    lines.push("## Artifacts");
    lines.push("");
    for (const [name, rel] of Object.entries(report.artifacts ?? {})) {
        lines.push(`- ${name}: \`${rel}\``);
    }
    lines.push("");
    if (report.notes?.length) {
        lines.push("## Notes");
        lines.push("");
        for (const note of report.notes) lines.push(`- ${note}`);
        lines.push("");
    }
    return lines.join("\n");
}

export function writeRunReport({ outDir, report } = {}) {
    const dir = path.resolve(outDir);
    fs.mkdirSync(dir, { recursive: true });
    const jsonPath = path.join(dir, "report.json");
    const mdPath = path.join(dir, "report.md");
    fs.writeFileSync(jsonPath, JSON.stringify(report, null, 2) + "\n");
    fs.writeFileSync(mdPath, renderRunReport(report) + "\n");
    return { jsonPath, mdPath };
}

export function hostnameSafe() {
    try {
        return os.hostname();
    } catch {
        return null;
    }
}
