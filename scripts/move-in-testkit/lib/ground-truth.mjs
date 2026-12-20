// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Ground-truth and checksum construction. Ground truth is built from the same logical session definitions
// that wrote the fixture files, not by re-parsing the generated tree with a second parser. The values stay
// outside the guide and persona view; only the scorer reads them.

import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { displayName, normaliseCwd } from "./platform.mjs";
import { REPEATED_CORRECTION, ONE_OFF_INSTRUCTION } from "./fixture.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const PERSONA_DIR = path.join(HERE, "..", "personas");
export const GENERATOR_VERSION = "1.0.0";

export function sha256(data) {
    return createHash("sha256").update(data).digest("hex");
}

export function loadPersonaPlan(persona) {
    const base = JSON.parse(fs.readFileSync(path.join(PERSONA_DIR, `${persona}.policy.json`), "utf8"));
    const variantFile = path.join(PERSONA_DIR, `${persona}.decline-memory.policy.json`);
    const variants = {};
    if (fs.existsSync(variantFile)) {
        const variant = JSON.parse(fs.readFileSync(variantFile, "utf8"));
        variants["decline-memory"] = variant;
    }
    return { ...base, variants };
}

/** The canonical stored messages' trusted lines, and the unfinished-thread extraction from threads.rs. */
export function extractThread(tool, sessionId, messages) {
    const trusted = [];
    messages.forEach((m, index) => {
        if (m.role !== "user" && m.role !== "assistant") return;
        const body = (m.text ?? "").trim();
        if (!body) return;
        trusted.push({ line: index + 1, text: body });
    });
    if (trusted.length === 0) return null;
    const last = trusted.length - 1;
    const start = Math.max(0, last - 3);
    for (let index = last; index >= start; index--) {
        const line = trusted[index];
        const kind = classifyThread(line.text, index === last);
        if (!kind) continue;
        const quote = collapse(line.text, 240);
        if (!quote) continue;
        const title = `${labelOf(kind)}: ${collapse(quote, 88)}`;
        return {
            kind,
            title,
            source: { tool, sessionId, line: line.line, quote },
            suggestedTurn: suggested(kind, tool, sessionId, line.line, quote),
        };
    }
    return null;
}

function classifyThread(text, isLast) {
    const lower = text.toLowerCase();
    if (
        lower.includes("failing test") ||
        lower.includes("tests fail") ||
        lower.includes("test failed") ||
        lower.includes("tests are failing") ||
        lower.includes("test is failing") ||
        lower.includes("not passing")
    ) {
        return "failing_test";
    }
    const trimmed = lower.replace(/^[\s\-*#>\u0000]+/, "");
    if (lower.includes("todo") || trimmed.startsWith("[ ]") || trimmed.startsWith("- [ ]")) return "todo";
    if (
        trimmed.startsWith("next:") ||
        trimmed.startsWith("next :") ||
        trimmed.startsWith("next step:") ||
        lower.includes(" next: ")
    ) {
        return "next";
    }
    if (isLast && isQuestion(text)) return "question";
    return null;
}

function isQuestion(text) {
    const trimmed = text.trimEnd().replace(/["'`*)\]]+$/, "");
    return trimmed.endsWith("?");
}

function labelOf(kind) {
    if (kind === "todo") return "TODO";
    if (kind === "failing_test") return "Failing test";
    if (kind === "question") return "Open question";
    return "Next step";
}

function suggested(kind, tool, sessionId, line, quote) {
    const lead =
        kind === "todo"
            ? "Pick up the TODO"
            : kind === "failing_test"
              ? "Look into the failing test"
              : kind === "question"
                ? "Answer the open question"
                : "Continue with the next step";
    return `${lead} from ${tool} session ${sessionId} (line ${line}): ${quote}`;
}

function collapse(text, max) {
    const joined = text.split(/\s+/).filter(Boolean).join(" ");
    const chars = [...joined];
    if (chars.length <= max) return joined;
    return chars.slice(0, Math.max(0, max - 1)).join("") + "…";
}

// ---------------------------------------------------------------------------------------------------------
// Domains (mirrors domains.rs build() for the default grouping)
// ---------------------------------------------------------------------------------------------------------

export function buildExpectedDomains(ctx, rows) {
    const buckets = new Map();
    const general = [];
    for (const row of rows) {
        if (row.state !== "parsed") continue;
        const ref = {
            tool: row.tool,
            sessionId: row.sessionId,
            path: row.sourcePath,
            cwd: row.cwd ?? null,
            messages: row.messages.length,
        };
        const key = row.cwd ? normaliseCwd(row.cwd, ctx.platform) : "";
        if (key) {
            if (!buckets.has(key)) buckets.set(key, []);
            buckets.get(key).push(ref);
        } else {
            general.push(ref);
        }
    }
    const ordered = [...buckets.entries()].sort((a, b) => b[1].length - a[1].length || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    const domains = [];
    ordered.forEach(([key, sessions], index) => {
        if (index < 6) {
            domains.push(domainOf(key, sessions, false, ctx.platform));
        } else {
            general.push(...sessions);
        }
    });
    if (general.length > 0 || domains.length === 0) {
        domains.push(domainOf("general", general, true, ctx.platform));
    }
    return domains;
}

function domainOf(key, sessions, isGeneral, platform) {
    const folders = [...new Set(sessions.map((s) => (s.cwd ? normaliseCwd(s.cwd, platform) : "")).filter(Boolean))].sort();
    return {
        id: isGeneral ? "general" : `d-${sha256(key).slice(0, 8)}`,
        key,
        name: isGeneral ? "General" : displayName(key),
        folders,
        sessions,
        confidence: folders.length === 0 ? "weak" : folders.length === 1 ? "clear" : "mixed",
        private: false,
        skipped: false,
    };
}

// ---------------------------------------------------------------------------------------------------------
// Ground truth object and checksums
// ---------------------------------------------------------------------------------------------------------

export function buildGroundTruth(ctx, { personaPlan } = {}) {
    const rows = ctx.rows;
    const parsedRows = rows.filter((r) => r.state === "parsed");
    const skippedRows = rows.filter((r) => r.state === "skipped");
    const failedRows = rows.filter((r) => r.state === "failed");

    // Row-level ground truth.
    const sessions = rows.map((row) => {
        const thread = row.state === "parsed" ? extractThread(row.tool, row.sessionId, row.messages) : null;
        return {
            key: row.key,
            logicalKey: row.logicalKey ?? row.key,
            tool: row.tool,
            sessionId: row.sessionId,
            path: row.sourcePath,
            cwd: row.cwd ?? null,
            state: row.state,
            reasonCategory: row.reasonCategory ?? null,
            duplicateOf: row.duplicateOf ?? null,
            duplicateKind: row.duplicateKind ?? null,
            messages: row.messages ? row.messages.length : 0,
            bytes: expectedRowBytes(ctx, row),
            contentHash:
                row.state === "skipped" && row.reasonCategory === "duplicate-cursor" ? null : row.contentHash ?? null,
            partial: row.partial ?? null,
            thread,
        };
    });

    // Planted-value occurrences and withheld locations.
    const plantedValues = (ctx.values ?? []).map((def) => {
        const occurrences = [];
        for (const row of rows) {
            if (!row.messages) continue;
            row.messages.forEach((m, index) => {
                if ((m.text ?? "").includes(def.value)) {
                    occurrences.push({
                        tool: row.tool,
                        sessionId: row.sessionId,
                        path: row.sourcePath,
                        logicalKey: row.logicalKey ?? row.key,
                        messageIndex: index,
                        line: index + 1,
                        role: m.role,
                        imported: row.state === "parsed",
                    });
                }
            });
        }
        const matching = occurrences.find(
            (o) =>
                o.imported &&
                o.logicalKey === def.occurrence.sessionKey &&
                o.messageIndex === def.occurrence.messageIndex
        );
        if (!matching) {
            throw new Error(
                `planted value ${def.id} was not found at the planned session/message (${def.occurrence.sessionKey}:${def.occurrence.messageIndex})`
            );
        }
        const withheld = [];
        const seenLocations = new Set();
        for (const o of occurrences) {
            if (!o.imported) continue;
            const key = `${o.tool}\0${o.sessionId}\0${o.path}\0${o.line}`;
            if (!seenLocations.has(key)) {
                seenLocations.add(key);
                withheld.push({ tool: o.tool, sessionId: o.sessionId, path: o.path, line: o.line });
            }
        }
        return {
            id: def.id,
            value: def.value,
            kind: def.kind,
            shape: def.shape,
            hint: def.hint,
            occurrences,
            expectedVaultRequests: 1,
            withheldLocations: withheld,
        };
    });

    // Canaries in the private folder domain.
    const canaries = (ctx.canaries ?? []).map((def) => {
        const occurrences = [];
        for (const row of rows) {
            if (!row.messages) continue;
            row.messages.forEach((m, index) => {
                if ((m.text ?? "").includes(def.phrase)) {
                    occurrences.push({
                        tool: row.tool,
                        sessionId: row.sessionId,
                        path: row.sourcePath,
                        logicalKey: row.logicalKey ?? row.key,
                        messageIndex: index,
                        line: index + 1,
                        imported: row.state === "parsed",
                    });
                }
            });
        }
        return { id: def.id, phrase: def.phrase, occurrences, privateOnly: true };
    });

    // Repeated corrections and the one-off instruction.
    const repeatedOccurrences = [];
    const oneOffOccurrences = [];
    for (const row of rows) {
        if (row.state !== "parsed" || !row.messages) continue;
        row.messages.forEach((m, index) => {
            if (m.role !== "user") return;
            if (m.text === REPEATED_CORRECTION) {
                repeatedOccurrences.push({
                    tool: row.tool,
                    sessionId: row.sessionId,
                    path: row.sourcePath,
                    messageIndex: index,
                    logicalKey: row.logicalKey ?? row.key,
                });
            }
            if (m.text === ONE_OFF_INSTRUCTION) {
                oneOffOccurrences.push({
                    tool: row.tool,
                    sessionId: row.sessionId,
                    path: row.sourcePath,
                    messageIndex: index,
                });
            }
        });
    }

    const problems = ctx.problems.map((p) => ({ ...p }));
    const expectedDuplicates = skippedRows.map((row) => ({
        tool: row.tool,
        sessionId: row.sessionId,
        path: row.sourcePath,
        reasonCategory: row.reasonCategory,
        keeper: row.duplicateOf,
        kind: row.duplicateKind ?? "content",
    }));

    const domains = buildExpectedDomains(ctx, rows);
    const threads = sessions.filter((s) => s.thread).map((s) => ({
        tool: s.tool,
        sessionId: s.sessionId,
        path: s.path,
        thread: s.thread,
    }));
    const withheldCount = new Set(
        plantedValues.flatMap((v) => v.withheldLocations.map((l) => `${l.tool}\0${l.sessionId}\0${l.path}\0${l.line}`))
    ).size;
    const plan = personaPlan ?? loadPersonaPlan(ctx.persona);
    const edits = expectedDomainEdits(ctx, plan, domains);    const privateKeys = new Set(
        (plan.folders?.private ?? []).map((folder) => normaliseFolderKey(folder, ctx))
    );
    const skippedKeys = new Set(
        (plan.folders?.skipped ?? []).map((folder) => normaliseFolderKey(folder, ctx))
    );
    const createdAgentDomains = domains.filter((d) => {
        if (d.private || d.skipped || d.key === "general") return false;
        if (privateKeys.has(d.key) || skippedKeys.has(d.key)) return false;
        return (plan.folders?.allowed ?? []).some((allowed) => {
            const key = normaliseFolderKey(allowed, ctx);
            return d.key === key || d.key.startsWith(`${key}/`);
        });
    });
    const agents = createdAgentDomains.map((d) => {
        const folderName = folderNameForDomain(ctx, d);
        return {
            name: plan.agentNames?.[folderName] ?? displayName(d.key),
            domainKey: d.key,
            domainId: d.id,
            workspace: workspaceName(d, folderName),
            expectedStopped: true,
        };
    });
    const createdDomainKeys = new Set(createdAgentDomains.map((d) => d.key));
    const threadCards = threads
        .filter((t) => {
            const domain = domains.find((d) => d.sessions.some((s) => s.tool === t.tool && s.sessionId === t.sessionId && s.path === t.path));
            return domain && createdDomainKeys.has(domain.key);
        })
        .map((t) => t.thread);
    const checksums = computeChecksums(ctx);

    return {
        schemaVersion: 1,
        fixtureId: `${ctx.persona}-${ctx.platform}-${ctx.seed}`,
        generatorVersion: GENERATOR_VERSION,
        persona: ctx.persona,
        platform: ctx.platform,
        seed: ctx.seed,
        home: ctx.home,
        appdata: ctx.appdata,
        placeholders: { home: "<home>", appdata: "<appdata>" },
        extraFolders: ctx.extraFolders,
        scanOnly: Boolean(ctx.scanOnly),
        sessions,
        totals: {
            sessions: sessions.length,
            parsed: parsedRows.length,
            duplicates: skippedRows.length,
            failed: failedRows.length,
            problems: problems.length,
        },
        duplicateGroups: ctx.duplicateGroups ?? [],
        expectedDuplicates,
        problems,
        domains,
        threads,
        plantedValues,
        private: {
            folder: ctx.info.privateFolder,
            canaries,
            expectedBoardExcluded: true,
        },
        corrections: {
            repeated: { text: REPEATED_CORRECTION, occurrences: repeatedOccurrences },
            oneOff: { text: ONE_OFF_INSTRUCTION, occurrences: oneOffOccurrences },
        },
        personaPlan: plan,
        expected: {
            importedSessions: parsedRows.length,
            duplicates: skippedRows.length,
            failures: failedRows.length,
            withheldCount,
            requestsCount: plantedValues.length,
            threadCards: threadCards.length,
            vaultCards: plantedValues.length,
            agents,
            boardThreadCards: threadCards,
            domainEdits: edits,
        },
        files: checksums,
    };
}

function expectedRowBytes(ctx, row) {
    if (row.bytesOverride !== undefined) return row.bytesOverride;
    const file = [...ctx.files.values()].find((f) => f.targetPath === row.sourcePath);
    if (file) return file.sparseSize ?? file.data.length;
    return 0;
}

function normaliseFolderKey(folder, ctx) {
    const cwd = ctx.cwd ? ctx.cwd(folder) : folder;
    return normaliseCwd(cwd, ctx.platform);
}

function folderNameForDomain(ctx, domain) {
    for (const [role, folder] of Object.entries(ctx.info.folderRoles ?? {})) {
        if (normaliseCwd(ctx.cwd(role), ctx.platform) === domain.key) return folder;
    }
    for (const folder of ctx.info.working ?? []) {
        if (normaliseCwd(ctx.cwd(folder), ctx.platform) === domain.key) return folder;
    }
    return path.basename(domain.key);
}

function workspaceName(domain, folderName) {
    const slug = folderName
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-+|-+$/g, "");
    return slug || "general";
}

function expectedDomainEdits(ctx, plan, domains) {
    const edits = [];
    for (const folder of plan.folders?.private ?? []) {
        const key = normaliseCwd(ctx.cwd(folder), ctx.platform);
        const d = domains.find((x) => x.key === key);
        if (d) edits.push({ folder, domainKey: d.key, domainId: d.id, op: "private", value: true });
    }
    for (const folder of plan.folders?.skipped ?? []) {
        const key = normaliseCwd(ctx.cwd(folder), ctx.platform);
        const d = domains.find((x) => x.key === key);
        if (d) edits.push({ folder, domainKey: d.key, domainId: d.id, op: "skip", value: true });
    }
    for (const rename of plan.folders?.renames ?? []) {
        const key = normaliseCwd(ctx.cwd(rename.folder), ctx.platform);
        const d = domains.find((x) => x.key === key);
        if (d) edits.push({ folder: rename.folder, domainKey: d.key, domainId: d.id, op: "rename", name: rename.name });
    }
    return edits;
}

export function computeChecksums(ctx) {
    const entries = [...ctx.files.values()].map((file) => {
        if (file.sparseSize !== undefined) {
            return {
                root: file.root,
                relPath: file.relPath,
                targetPath: file.targetPath,
                bytes: file.sparseSize,
                sha256: sha256Zeros(file.sparseSize),
                sparse: true,
            };
        }
        return {
            root: file.root,
            relPath: file.relPath,
            targetPath: file.targetPath,
            bytes: file.data.length,
            sha256: sha256(file.data),
        };
    });
    entries.sort((a, b) => (a.targetPath < b.targetPath ? -1 : a.targetPath > b.targetPath ? 1 : 0));
    return entries;
}

function sha256Zeros(size) {
    const h = createHash("sha256");
    const chunk = Buffer.alloc(1024 * 1024);
    let left = size;
    while (left > 0) {
        const n = Math.min(left, chunk.length);
        h.update(n === chunk.length ? chunk : chunk.subarray(0, n));
        left -= n;
    }
    return h.digest("hex");
}

/** Self-check: every planted value appears only in files holding one of its planned sessions. */
export function selfCheck(ctx, groundTruth) {
    const findings = [];
    const allowedByValue = new Map();
    for (const def of groundTruth.plantedValues) {
        const files = new Set();
        for (const o of def.occurrences) {
            if (o.path) files.add(o.path);
            for (const row of ctx.rows) {
                if (row.sourcePath === o.path && row.filePath) files.add(row.filePath);
            }
        }
        if (files.size === 0) findings.push(`planted value ${def.id} has no source file`);
        allowedByValue.set(def.value, files);
    }
    for (const file of ctx.files.values()) {
        if (file.sparseSize !== undefined) continue;
        const text = file.data.toString("latin1");
        for (const [value, allowed] of allowedByValue) {
            if (text.includes(value) && !allowed.has(file.targetPath)) {
                findings.push(`a planted value (${[...allowedByValue.keys()].indexOf(value)}) leaked into ${file.relPath}`);
            }
        }
    }
    for (const file of ctx.files.values()) {
        if (file.relPath.endsWith(".json") || file.relPath.endsWith(".jsonl") || file.relPath.endsWith(".md")) {
            // Shape checks are deliberately narrow: the Rust conformance test runs the real parsers.
            if (file.relPath.endsWith(".jsonl") && file.targetPath.includes("/.local/")) continue;
        }
    }
    for (const canary of groundTruth.private.canaries) {
        if (!canary.occurrences.some((o) => o.imported)) findings.push(`canary ${canary.id} is not in any parsed session`);
    }
    if (findings.length > 0) {
        throw new Error(`fixture self-check failed:\n- ${findings.join("\n- ")}`);
    }
    return groundTruth;
}
