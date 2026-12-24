// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Synthetic "messy laptop" fixture definitions. Every session, file and trap is built here from fixed
// definitions; the same definitions also yield the ground truth (see ground-truth.mjs). Fixtures are written
// only to a caller's output directory at run time and are never committed.

import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import zlib from "node:zlib";
import { makeZip } from "./zip.mjs";
import {
    claudeProjectFolder,
    logicalBase,
    logicalFolder,
    normaliseCwd,
    rootsFor,
} from "./platform.mjs";
import { canaryPhrases, plantedValues } from "./values.mjs";

export const PERSONAS = {
    riley: {
        name: "Riley",
        working: ["site", "books", "side-project"],
        folderRoles: { main: "site", private: "books", third: "side-project" },
        privateFolder: "books",
        aiderRepos: ["site-tools", "finance-scripts"],
        exportsFolder: "Downloads/My Exports",
        repositoriesFolder: "Repositories",
    },
    alex: {
        name: "Alex",
        working: ["CS 101", "journal", "part-time"],
        folderRoles: { main: "CS 101", private: "journal", third: "part-time" },
        privateFolder: "journal",
        aiderRepos: ["course-notes", "shift-scripts"],
        exportsFolder: "Downloads/My Exports",
        repositoriesFolder: "Repositories",
    },
};

export const REPEATED_CORRECTION = "Always run the formatter before committing changes in this repo";
export const ONE_OFF_INSTRUCTION = "Use tabs for the settings panel";

const iso = (baseSeconds, addSeconds = 0) => new Date((baseSeconds + addSeconds) * 1000).toISOString();
const ms = (baseSeconds, addSeconds = 0) => (baseSeconds + addSeconds) * 1000;

function jsonLine(value) {
    return JSON.stringify(value);
}

/** Build the complete in-memory fixture definition for one persona/platform/seed. */
export function buildFixtureDefinition({ platform, persona, seed, home, appdata }) {
    const info = PERSONAS[persona];
    if (!info) throw new Error(`unknown persona ${persona}`);
    const roots = rootsFor(platform, home, appdata);
    const base = logicalBase(platform, info.name, home);
    const values = plantedValues(seed, persona);
    const canaries = canaryPhrases(seed, persona, info.privateFolder);
    const canary = canaries[0].phrase;
    const ctx = {
        platform,
        persona,
        info,
        seed,
        home: roots.home,
        appdata: roots.appdata,
        roots,
        base,
        values,
        canaries,
        canary,
        privateFolder: info.privateFolder,
        files: new Map(),
        rows: [],
        problems: [],
        folders: info.folderRoles,
        valueBySession: new Map(values.map((v) => [v.id, v])),
        extraFolders: [],
        ignoredFiles: [],
    };
    ctx.cwd = (roleOrFolder) => {
        const folder = ctx.folders[roleOrFolder] ?? roleOrFolder;
        return logicalFolder(base, platform, folder);
    };
    ctx.actualFolder = (folder) => path.join(roots.home, ...folder.split("/"));
    ctx.addFile = (rootKind, segments, data) => {
        const relPath = segments.join("/");
        const key = `${rootKind}/${relPath}`;
        const targetPath = path.join(roots[rootKind], ...segments);
        const buffer = Buffer.isBuffer(data) ? data : Buffer.from(data, "utf8");
        if (ctx.files.has(key)) throw new Error(`fixture file written twice: ${key}`);
        if (segments.some((s) => s === ".." || path.isAbsolute(s))) {
            throw new Error(`fixture file escapes its root: ${key}`);
        }
        ctx.files.set(key, { root: rootKind, relPath, targetPath, data: buffer });
        return targetPath;
    };
    ctx.addRow = (row) => {
        const expected = {
            state: "parsed",
            problems: [],
            partial: null,
            ...row,
        };
        if (expected.messages) {
            expected.contentHash = sessionContentHash(expected.messages, expected.tool);
        }
        ctx.rows.push(expected);
        return expected;
    };
    ctx.addFailed = (row) => {
        const expected = { state: "failed", messages: [], cwd: null, contentHash: null, ...row };
        ctx.rows.push(expected);
        return expected;
    };
    ctx.addProblem = (tool, targetPath, category, detail = {}) => {
        ctx.problems.push({ tool, path: targetPath, category, ...detail });
    };

    // Every fixture carries the same working-folder shapes and a large valid Codex rollout.
    writeWorkspaces(ctx);
    writeLargeSession(ctx);
    writeClaude(ctx);
    writeCodex(ctx);
    writeGemini(ctx);
    writeCopilot(ctx);
    writeOpenCode(ctx);
    writeCursor(ctx);
    writeWindsurf(ctx);
    writeAider(ctx);
    writeAntigravity(ctx);
    writeExports(ctx);

    resolveDuplicates(ctx);
    return ctx;
}

export function sessionContentHash(messages, tool) {
    const h = createHash("sha256");
    h.update("move-in/session/1\n");
    // Claude Code's lines are stored in a newer form (a tool result is not the person's line), and the hash says which.
    if (tool === "claude_code") h.update("form/2\n");
    for (const m of messages) {
        const role = m.role;
        h.update(role);
        h.update(Buffer.from([0]));
        const tool = Buffer.from(m.tool ?? "", "utf8");
        const len = Buffer.alloc(8);
        len.writeBigUInt64LE(BigInt(tool.length), 0);
        h.update(len);
        h.update(tool);
        const text = Buffer.from(m.text ?? "", "utf8");
        const tlen = Buffer.alloc(8);
        tlen.writeBigUInt64LE(BigInt(text.length), 0);
        h.update(tlen);
        h.update(text);
    }
    return h.digest("hex");
}

// ---------------------------------------------------------------------------------------------------------
// Shared workspace files and the large valid session
// ---------------------------------------------------------------------------------------------------------

function writeWorkspaces(ctx) {
    const folders = [...ctx.info.working, ...ctx.info.aiderRepos.map((r) => `${ctx.info.repositoriesFolder}/${r}`)];
    for (const folder of folders) {
        const segments = folder.split("/");
        const name = segments[segments.length - 1];
        ctx.addFile(
            "home",
            [...segments, "README.md"],
            `# ${name}\n\nSynthetic fixture workspace for ${ctx.info.name}.\n`
        );
        ctx.addFile(
            "home",
            [...segments, "src", "index.js"],
            `// Synthetic source file for the Move in test fixture.\nexport const workspace = "${name}";\n`
        );
        ctx.addFile("home", [...segments, ".git", "config"], "[core]\n\trepositoryformatversion = 0\n");
    }
}

function writeLargeSession(ctx) {
    const folder = ctx.folders.third;
    const cwd = ctx.cwd("third");
    const sessionId = "codex-large";
    const filename = `rollout-2026-09-14T08-00-00-${sessionId}.jsonl`;
    const target = ctx.addFile("home", [".codex", "sessions", "2026", "09", "14", filename], "");
    let body = "";
    const messages = [];
    const baseSeconds = Date.UTC(2026, 8, 14, 8, 0, 0) / 1000;
    body += jsonLine({
        timestamp: iso(baseSeconds),
        type: "session_meta",
        payload: { id: sessionId, session_id: sessionId, cwd, originator: "codex_cli" },
    }) + "\n";
    const turns = 150;
    for (let turn = 0; turn < turns; turn++) {
        const t0 = baseSeconds + turn * 20;
        body += jsonLine({
            timestamp: iso(t0),
            type: "response_item",
            payload: { type: "message", role: "user", content: [{ type: "input_text", text: `Please run the build pass ${turn}.` }] },
        }) + "\n";
        messages.push({ role: "user", text: `Please run the build pass ${turn}.` });
        body += jsonLine({
            timestamp: iso(t0 + 1),
            type: "response_item",
            payload: { type: "message", role: "assistant", content: [{ type: "output_text", text: "The build is running now." }] },
        }) + "\n";
        messages.push({ role: "assistant", text: "The build is running now." });
        body += jsonLine({
            timestamp: iso(t0 + 2),
            type: "response_item",
            payload: { type: "function_call", name: "shell", arguments: "{}" },
        }) + "\n";
        messages.push({ role: "assistant", text: "", tool: "shell" });
        // One long tool output line rather than thousands of short records: a large payload the parser
        // and secret scanner must handle without stalling, while keeping the fixture generation fast.
        const chunks = [];
        for (let line = 0; line < 2050; line++) {
            chunks.push(`step ${String(turn).padStart(4, "0")}.${String(line).padStart(4, "0")}: compiled module mod_${turn}_${line} cleanly; `);
        }
        const output = chunks.join("");
        body += jsonLine({
            timestamp: iso(t0 + 3),
            type: "response_item",
            payload: { type: "function_call_output", output },
        }) + "\n";
        messages.push({ role: "tool", text: output });
    }
    // Replace the empty placeholder with the large body.
    const key = `${"home"}/${[".codex", "sessions", "2026", "09", "14", filename].join("/")}`;
    ctx.files.get(key).data = Buffer.from(body, "utf8");
    ctx.addRow({
        key: sessionId,
        logicalKey: sessionId,
        tool: "codex",
        sessionId,
        sourcePath: target,
        cwd,
        messages,
        large: true,
    });
}

// ---------------------------------------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------------------------------------

function writeClaude(ctx) {
    const add = (spec) => {
        const folder = ctx.folders[spec.folderRole];
        const logicalCwd = ctx.cwd(spec.folderRole);
        // Exercise path normalisation: one session names the same folder with the other separator/case
        // or a trailing slash (the drive letter keeps the folder the same on Windows).
        const cwd = spec.cwdVariant
            ? ctx.platform === "windows"
                ? `${logicalCwd.toLowerCase().replace(/\\/g, "/")}/`
                : `${logicalCwd}/`
            : logicalCwd;
        const project = spec.project ?? claudeProjectFolder(cwd);
        const segments = [".claude", "projects", project, `${spec.sessionId}.jsonl`];
        const records = [];
        let validRecords = 0;
        if (spec.summary !== false) {
            records.push({ type: "summary", summary: "compaction note", leafUuid: "x" });
            validRecords++;
        }
        const expected = [];
        const base = spec.baseSeconds;
        let corruptOffset = null;
        for (let index = 0; index < spec.messages.length; index++) {
            const m = spec.messages[index];
            if (spec.metaAfter === index) {
                records.push({
                    type: "user",
                    sessionId: spec.sessionId,
                    cwd,
                    isMeta: true,
                    timestamp: iso(base, index * 5),
                    message: { role: "user", content: "Injected system note, not the person's words." },
                });
                validRecords++;
            }
            if (spec.corruptAfter === index) {
                const prefix = records.map((r) => jsonLine(r)).join(spec.crlf ? "\r\n" : "\n");
                corruptOffset = Buffer.byteLength(prefix + (spec.crlf ? "\r\n" : "\n"), "utf8");
                records.push('{"type":"assistant","message":{"role":"assistant"');
            }
            const timestamp = iso(base, index * 5);
            if (m.role === "user") {
                records.push({
                    type: "user",
                    sessionId: spec.sessionId,
                    cwd,
                    timestamp,
                    message: { role: "user", content: m.text },
                });
                expected.push({ role: "user", text: m.text });
            } else if (m.role === "assistant") {
                const blocks = [];
                if (m.text) blocks.push({ type: "text", text: m.text });
                if (m.tool) blocks.push({ type: "tool_use", name: m.tool, input: { command: "ls" } });
                records.push({
                    type: "assistant",
                    sessionId: spec.sessionId,
                    cwd,
                    timestamp,
                    message: { role: "assistant", content: blocks },
                });
                expected.push({ role: "assistant", text: m.text ?? "", ...(m.tool ? { tool: m.tool } : {}) });
            } else if (m.role === "tool") {
                records.push({
                    type: "user",
                    sessionId: spec.sessionId,
                    cwd,
                    timestamp,
                    message: {
                        role: "user",
                        content: [{ type: "tool_result", content: [{ type: "text", text: m.text }] }],
                    },
                });
                expected.push({ role: "tool", text: m.text });
            } else if (m.role === "system") {
                records.push({ type: "system", sessionId: spec.sessionId, cwd, timestamp, content: m.text });
                expected.push({ role: "system", text: m.text });
            }
            validRecords++;
        }
        if (spec.metaAfter === spec.messages.length) {
            records.push({
                type: "user",
                sessionId: spec.sessionId,
                cwd,
                isMeta: true,
                timestamp: iso(base, spec.messages.length * 5),
                message: { role: "user", content: "Injected system note, not the person's words." },
            });
            validRecords++;
        }
        if (spec.corruptAfter === spec.messages.length) {
            const prefix = records.map((r) => jsonLine(r)).join(spec.crlf ? "\r\n" : "\n");
            corruptOffset = Buffer.byteLength(prefix + (spec.crlf ? "\r\n" : "\n"), "utf8");
            records.push('{"type":"assistant","message":{"role":"assistant"');
        }
        const body =
            records.map((r) => (typeof r === "string" ? r : jsonLine(r))).join(spec.crlf ? "\r\n" : "\n") +
            (spec.crlf ? "\r\n" : "\n");
        ctx.addFile("home", segments, body);
        const row = ctx.addRow({
            key: spec.key,
            logicalKey: spec.key,
            tool: "claude_code",
            sessionId: spec.sessionId,
            sourcePath: path.join(ctx.roots.home, ...segments),
            cwd,
            messages: expected,
            partial: spec.corruptAfter !== undefined
                ? { skipped: 1, parsed: validRecords, partial: true, offsets: corruptOffset === null ? [] : [corruptOffset] }
                : null,
        });
        if (spec.corruptAfter !== undefined) {
            const targetPath = row.sourcePath;
            ctx.addProblem("claude_code", targetPath, "partial-line", { skipped: 1, parsed: validRecords });
        }
        if (spec.duplicateProject) {
            const copySegments = [".claude", "projects", spec.duplicateProject, `${spec.sessionId}.jsonl`];
            ctx.addFile("home", copySegments, body);
            ctx.addRow({
                key: `${spec.key}-copy`,
                logicalKey: spec.key,
                tool: "claude_code",
                sessionId: spec.sessionId,
                sourcePath: path.join(ctx.roots.home, ...copySegments),
                cwd,
                messages: expected,
                duplicateCopy: true,
            });
        }
    };

    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    add({
        key: "claude-site-1",
        sessionId: "claude-site-1",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 3, 9, 0, 0) / 1000,
        metaAfter: 1,
        messages: [
            { role: "user", text: "Why is the site build failing on the CSS import?" },
            { role: "assistant", text: "Let's trace the stylesheet loader.", tool: "Bash" },
            { role: "tool", text: "style-loader: missing import" },
            { role: "assistant", text: `I saved the test token ${val("token-claude")} for later.` },
            { role: "user", text: REPEATED_CORRECTION },
            { role: "assistant", text: "Understood. I will do that." },
        ],
    });
    add({
        key: "claude-site-2",
        sessionId: "claude-site-2",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 5, 11, 0, 0) / 1000,
        cwdVariant: true,
        crlf: true,
        messages: [
            { role: "user", text: ONE_OFF_INSTRUCTION },
            { role: "assistant", text: "I will switch the panel to tabs." },
        ],
    });
    add({
        key: "claude-books-1",
        sessionId: "claude-books-1",
        folderRole: "private",
        baseSeconds: Date.UTC(2026, 1, 8, 14, 0, 0) / 1000,
        messages: [
            { role: "user", text: `My private note marker is ${ctx.canary}.` },
            { role: "assistant", text: "I will keep that note local." },
            { role: "assistant", text: `Remember the studio portal password=${val("private-books")} for the tax file.` },
        ],
    });
    add({
        key: "claude-dup",
        sessionId: "claude-dup",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 11, 10, 0, 0) / 1000,
        duplicateProject: "zz-duplicate-project",
        messages: [
            { role: "user", text: "Review the responsive header layout." },
            { role: "assistant", text: "The header uses a three-column grid at desktop widths." },
        ],
    });
    add({
        key: "claude-corrupt",
        sessionId: "claude-corrupt",
        folderRole: "third",
        baseSeconds: Date.UTC(2026, 1, 13, 16, 0, 0) / 1000,
        corruptAfter: 2,
        messages: [
            { role: "user", text: "Walk through the old side project notes." },
            { role: "assistant", text: "The project used a small static generator." },
            { role: "assistant", text: "The deploy script only copied one folder." },
        ],
    });
    add({
        key: "claude-nomessage",
        sessionId: "claude-nomessage",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 14, 9, 0, 0) / 1000,
        messages: [],
        summaryOnly: true,
    });
    // Replace the no-message file's body so it truly holds only a summary record.
    {
        const key = "home/.claude/projects/" + claudeProjectFolder(ctx.cwd("main")) + "/claude-nomessage.jsonl";
        ctx.files.get(key).data = Buffer.from(jsonLine({ type: "summary", summary: "only a note" }) + "\n", "utf8");
        ctx.addProblem("claude_code", path.join(ctx.roots.home, ".claude", "projects", claudeProjectFolder(ctx.cwd("main")), "claude-nomessage.jsonl"), "no-messages");
    }
    add({
        key: "claude-near-a",
        sessionId: "claude-near-a",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 15, 10, 0, 0) / 1000,
        messages: [
            { role: "user", text: "How should the pricing cards be laid out?" },
            { role: "assistant", text: "Use a single column on narrow screens." },
        ],
    });
    add({
        key: "claude-near-b",
        sessionId: "claude-near-b",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 15, 10, 30, 0) / 1000,
        messages: [
            { role: "user", text: "How should the pricing cards be laid out?" },
            { role: "assistant", text: "Use a two-column grid on wide screens and show the yearly total." },
        ],
    });
    add({
        key: "claude-thread-todo",
        sessionId: "claude-thread-todo",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 1, 17, 13, 0, 0) / 1000,
        messages: [
            { role: "user", text: "What is left for the export feature?" },
            { role: "assistant", text: "TODO: add the billing export test" },
        ],
    });
    // The summary-only session is a failed row, not a parsed one.
    const failedRow = ctx.rows.find((r) => r.key === "claude-nomessage");
    if (failedRow) {
        ctx.rows.splice(ctx.rows.indexOf(failedRow), 1);
    }
    ctx.addFailed({
        key: "claude-nomessage",
        tool: "claude_code",
        sessionId: "claude-nomessage",
        sourcePath: path.join(ctx.roots.home, ".claude", "projects", claudeProjectFolder(ctx.cwd("main")), "claude-nomessage.jsonl"),
        reasonCategory: "no-messages",
    });
}

// ---------------------------------------------------------------------------------------------------------
// Codex CLI
// ---------------------------------------------------------------------------------------------------------

function writeCodex(ctx) {
    const add = (spec) => {
        const folder = ctx.folders[spec.folderRole];
        const cwd = ctx.cwd(spec.folderRole);
        const base = spec.baseSeconds;
        const records = [];
        let validRecords = 0;
        const expected = [];
        records.push({
            timestamp: iso(base),
            type: "session_meta",
            payload: { id: spec.sessionId, session_id: spec.sessionId, cwd, originator: "codex_cli" },
        });
        validRecords++;
        records.push({
            timestamp: iso(base),
            type: "turn_context",
            payload: { cwd },
        });
        validRecords++;
        for (let index = 0; index < spec.messages.length; index++) {
            const m = spec.messages[index];
            const timestamp = iso(base, index * 5);
            if (m.role === "user") {
                records.push({
                    timestamp,
                    type: "response_item",
                    payload: { type: "message", role: "user", content: [{ type: "input_text", text: m.text }] },
                });
                expected.push({ role: "user", text: m.text });
            } else if (m.role === "assistant") {
                if (m.tool) {
                    records.push({
                        timestamp,
                        type: "response_item",
                        payload: { type: "function_call", name: m.tool, arguments: "{}" },
                    });
                    expected.push({ role: "assistant", text: "", tool: m.tool });
                } else {
                    records.push({
                        timestamp,
                        type: "response_item",
                        payload: { type: "message", role: "assistant", content: [{ type: "output_text", text: m.text }] },
                    });
                    expected.push({ role: "assistant", text: m.text });
                }
            } else if (m.role === "tool") {
                records.push({
                    timestamp,
                    type: "response_item",
                    payload: { type: "function_call_output", output: m.text },
                });
                expected.push({ role: "tool", text: m.text });
            } else if (m.role === "system") {
                records.push({
                    timestamp,
                    type: "response_item",
                    payload: { type: "message", role: "system", content: [{ type: "input_text", text: m.text }] },
                });
                expected.push({ role: "system", text: m.text });
            }
            validRecords++;
        }
        let body = records.map((r) => jsonLine(r)).join("\n") + "\n";
        if (spec.truncated) {
            body += '{"timestamp":"' + iso(base, 99) + '","type":"response_item","payload":{"type":"message"';
        }
        const day = new Date(base * 1000);
        const yyyy = String(day.getUTCFullYear());
        const mm = String(day.getUTCMonth() + 1).padStart(2, "0");
        const dd = String(day.getUTCDate()).padStart(2, "0");
        const stamp = day.toISOString().replace(/[-:.]/g, "").slice(0, 15);
        const filenameBase = `rollout-${stamp}-${spec.sessionId}`;
        const defaultName = `${filenameBase}.jsonl${spec.compressed ? ".zst" : ""}`;
        const segments = spec.archived
            ? [".codex", "archived_sessions", spec.filename ?? defaultName]
            : [".codex", "sessions", yyyy, mm, dd, spec.filename ?? defaultName];
        const targetPath = path.join(ctx.roots.home, ...segments);
        const encoded = spec.compressed ? zlib.zstdCompressSync(Buffer.from(body, "utf8")) : body;
        ctx.addFile("home", segments, encoded);
        ctx.addRow({
            key: spec.key,
            logicalKey: spec.logicalKey ?? spec.key,
            tool: "codex",
            sessionId: spec.sessionId,
            sourcePath: targetPath,
            cwd,
            messages: expected,
            partial: spec.truncated ? { skipped: 1, parsed: validRecords, partial: true } : null,
        });
        if (spec.truncated) {
            ctx.addProblem("codex", targetPath, "partial-line", { skipped: 1, parsed: validRecords });
        }
        if (spec.archivedDuplicateOf) {
            const copySegments = [".codex", "archived_sessions", `${filenameBase}.jsonl`];
            ctx.addFile("home", copySegments, body);
            ctx.addRow({
                key: `${spec.key}-archived-copy`,
                logicalKey: spec.logicalKey ?? spec.key,
                tool: "codex",
                sessionId: spec.sessionId,
                sourcePath: path.join(ctx.roots.home, ...copySegments),
                cwd,
                messages: expected,
                duplicateCopy: true,
            });
        }
    };

    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    add({
        key: "codex-site-1",
        sessionId: "codex-site-1",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 8, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: REPEATED_CORRECTION },
            { role: "assistant", text: "I will run the formatter before each commit." },
        ],
    });
    add({
        key: "codex-site-trunc",
        sessionId: "codex-site-trunc",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 9, 9, 0, 0) / 1000,
        truncated: true,
        messages: [
            { role: "user", text: "Check the scroll behaviour on the pricing page." },
            { role: "assistant", text: "The scroll container needs a fixed height." },
        ],
    });
    add({
        key: "codex-dup-original",
        sessionId: "codex-dup-1",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 10, 9, 0, 0) / 1000,
        archivedDuplicateOf: true,
        messages: [
            { role: "user", text: "Group the newsletter signup fields together." },
            { role: "assistant", text: "The signup fields now sit in one row." },
        ],
    });
    add({
        key: "codex-compressed",
        sessionId: "codex-compressed-1",
        folderRole: "main",
        compressed: true,
        baseSeconds: Date.UTC(2026, 2, 12, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Compress the old rollout archive." },
            { role: "assistant", text: "The archive is compressed and readable." },
        ],
    });
    add({
        key: "codex-tool-secret",
        sessionId: "codex-tool-secret",
        folderRole: "third",
        baseSeconds: Date.UTC(2026, 2, 14, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Can you check the deploy script output?" },
            { role: "assistant", text: "I will inspect the deploy output." },
            { role: "assistant", text: "", tool: "shell" },
            { role: "tool", text: `deploy check\nAuthorization: Bearer ${val("header-codex").replace(/^Bearer /, "")}\nJWT: ${val("jwt-codex")}` },
            { role: "assistant", text: "The deploy script finished." },
        ],
    });
    add({
        key: "codex-near-a",
        sessionId: "codex-near-a",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 16, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Sketch the search filter component." },
            { role: "assistant", text: "Start with a text input and one status checkbox." },
        ],
    });
    add({
        key: "codex-near-b",
        sessionId: "codex-near-b",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 16, 10, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Sketch the search filter component." },
            { role: "assistant", text: "Start with a text input, one status checkbox and a clear button." },
        ],
    });
    add({
        key: "codex-version-1",
        sessionId: "codex-version",
        logicalKey: "codex-version-a",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 18, 9, 0, 0) / 1000,
        filename: "rollout-2026-03-18T09-00-00-codex-version-first.jsonl",
        messages: [
            { role: "user", text: "Draft the weekly changelog." },
            { role: "assistant", text: "The changelog lists two fixes." },
        ],
    });
    add({
        key: "codex-version-2",
        sessionId: "codex-version",
        logicalKey: "codex-version-b",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 18, 11, 0, 0) / 1000,
        filename: "rollout-2026-03-18T11-00-00-codex-version-rewritten.jsonl",
        messages: [
            { role: "user", text: "Rewrite the weekly changelog." },
            { role: "assistant", text: "The rewritten changelog lists three fixes and a breaking change." },
        ],
    });
    add({
        key: "codex-thread-failing",
        sessionId: "codex-thread-failing",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 2, 20, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Run the full auth suite." },
            { role: "assistant", text: "Still one failing test in the auth guard." },
        ],
    });
    add({
        key: "codex-books-1",
        sessionId: "codex-books-1",
        folderRole: "private",
        baseSeconds: Date.UTC(2026, 2, 22, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: `Reconcile the invoice export. ${ctx.canary}` },
            { role: "assistant", text: "The invoice rows match the ledger." },
        ],
    });
}

// ---------------------------------------------------------------------------------------------------------
// Gemini CLI
// ---------------------------------------------------------------------------------------------------------

function writeGemini(ctx) {
    const base = Date.UTC(2026, 3, 1, 9, 0, 0) / 1000;
    // Legacy envelope.
    {
        const id = "gemini-legacy-1";
        const target = ctx.addFile(
            "home",
            [".gemini", "tmp", "project-one", "chats", `session-2026-04-01T09-00-00-${id}.json`],
            JSON.stringify({
                sessionId: id,
                projectHash: "synthetic-project-hash",
                startTime: iso(base),
                messages: [
                    { type: "user", content: "Explain the build cache.", timestamp: iso(base, 1) },
                    { type: "gemini", content: [{ text: "The cache keeps compiled assets." }], timestamp: iso(base, 2) },
                    { type: "info", content: "context left" },
                ],
            })
        );
        ctx.addRow({
            key: id,
            logicalKey: id,
            tool: "gemini",
            sessionId: id,
            sourcePath: target,
            cwd: null,
            messages: [
                { role: "user", text: "Explain the build cache." },
                { role: "assistant", text: "The cache keeps compiled assets." },
            ],
        });
    }
    // Newer JSONL shape.
    {
        const id = "gemini-jsonl-1";
        const lines = [
            jsonLine({ sessionId: id, startTime: iso(base), kind: "main" }),
            jsonLine({ type: "user", content: "List the release checklist items.", timestamp: iso(base, 5) }),
            jsonLine({ type: "gemini", content: "Check the tests and write the notes.", timestamp: iso(base, 6) }),
        ].join("\n") + "\n";
        const target = ctx.addFile(
            "home",
            [".gemini", "tmp", "project-two", "chats", `session-2026-04-01T09-00-05-${id}.jsonl`],
            lines
        );
        ctx.addRow({
            key: id,
            logicalKey: id,
            tool: "gemini",
            sessionId: id,
            sourcePath: target,
            cwd: null,
            messages: [
                { role: "user", text: "List the release checklist items." },
                { role: "assistant", text: "Check the tests and write the notes." },
            ],
        });
    }
    // Invalid chat file: a failed row with its reason.
    {
        const segments = [".gemini", "tmp", "project-bad", "chats", "session-bad.json"];
        const target = ctx.addFile("home", segments, "{this is not valid json\n");
        ctx.addProblem("gemini", target, "unreadable-chat");
        ctx.addFailed({
            key: "gemini-bad",
            tool: "gemini",
            sessionId: "session-bad",
            sourcePath: target,
            reasonCategory: "unreadable-chat",
        });
    }
    // Realistic noise the parser never reads.
    ctx.addFile("home", [".gemini", "history", "project-one", ".project_root"], "/work/site\n");
}

// ---------------------------------------------------------------------------------------------------------
// GitHub Copilot CLI
// ---------------------------------------------------------------------------------------------------------

function writeCopilot(ctx) {
    const add = (spec) => {
        const cwd = spec.folderRole ? ctx.cwd(spec.folderRole) : null;
        const dirName = spec.dirName ?? spec.sessionId;
        const base = spec.baseSeconds;
        const events = [];
        const tools = [];
        events.push({
            type: "session.start",
            data: {
                sessionId: spec.sessionId,
                version: spec.version ?? 1,
                producer: "copilot-agent",
                copilotVersion: "1.0.122",
                startTime: iso(base),
                context: { cwd },
            },
            id: "e1",
            timestamp: iso(base),
            parentId: null,
        });
        events.push({
            type: "session.model_change",
            data: { newModel: "gpt-5.6" },
            id: "e2",
            timestamp: iso(base, 1),
            parentId: "e1",
        });
        const expected = [];
        let seq = 3;
        let lastTool = null;
        let lastCallId = null;
        for (const m of spec.messages) {
            const at = iso(base, seq);
            if (m.role === "user") {
                events.push({ type: "user.message", data: { content: m.text }, id: `e${seq}`, timestamp: at, parentId: `e${seq - 1}` });
                expected.push({ role: "user", text: m.text });
            } else if (m.role === "assistant") {
                const request = m.tool
                    ? { toolCallId: `t${seq}`, name: m.tool, arguments: { command: "ls" } }
                    : undefined;
                if (m.tool) {
                    lastTool = m.tool;
                    lastCallId = `t${seq}`;
                }
                events.push({
                    type: "assistant.message",
                    data: {
                        messageId: `m${seq}`,
                        model: "gpt-5.6",
                        content: m.text,
                        toolRequests: request ? [request] : [],
                    },
                    id: `e${seq}`,
                    timestamp: at,
                    parentId: `e${seq - 1}`,
                });
                expected.push({ role: "assistant", text: m.text, ...(m.tool ? { tool: m.tool } : {}) });
            } else if (m.role === "tool") {
                const toolName = m.tool ?? lastTool;
                const callId = lastCallId ?? `t${seq}`;
                events.push({
                    type: "tool.execution_complete",
                    data: {
                        toolCallId: callId,
                        toolName,
                        success: true,
                        result: { content: m.text },
                    },
                    id: `e${seq}`,
                    timestamp: at,
                    parentId: `e${seq - 1}`,
                });
                expected.push({ role: "tool", text: m.text, ...(toolName ? { tool: toolName } : {}) });
            }
            seq++;
        }
        events.push({
            type: "session.shutdown",
            data: { shutdownType: "exit" },
            id: `e${seq}`,
            timestamp: iso(base, seq + 1),
            parentId: `e${seq - 1}`,
        });
        const segments = [".copilot", "session-state", dirName, "events.jsonl"];
        const targetPath = ctx.addFile("home", segments, events.map((e) => jsonLine(e)).join("\n") + "\n");
        // workspace.yaml beside events.jsonl is realistic noise.
        ctx.addFile("home", [".copilot", "session-state", dirName, "workspace.yaml"], `id: ${spec.sessionId}\n`);
        const dirPath = path.join(ctx.roots.home, ".copilot", "session-state", dirName);
        if (spec.version && spec.version !== 1) {
            ctx.addProblem("copilot", dirPath, "unknown-format-version");
            ctx.addFailed({
                key: spec.key,
                tool: "copilot",
                sessionId: dirName,
                sourcePath: dirPath,
                reasonCategory: "unknown-format-version",
            });
            return;
        }
        ctx.addRow({
            key: spec.key,
            logicalKey: spec.key,
            tool: "copilot",
            sessionId: spec.sessionId,
            sourcePath: dirPath,
            cwd,
            messages: expected,
            bytesOverride: Buffer.byteLength(events.map((e) => jsonLine(e)).join("\n") + "\n", "utf8"),
            filePath: targetPath,
        });
    };

    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    add({
        key: "copilot-site-1",
        sessionId: "copilot-site-1",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 3, 10, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: `Check the deploy panel. My password=${val("password-copilot")} for the staging box.` },
            { role: "assistant", text: "I will inspect the deploy log.", tool: "bash" },
            { role: "tool", text: `aws_secret_access_key ${val("aws-copilot")}` },
            { role: "assistant", text: "The staging box is ready." },
        ],
    });
    add({
        key: "copilot-thread-next",
        sessionId: "copilot-thread-next",
        folderRole: "third",
        baseSeconds: Date.UTC(2026, 3, 11, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: "Plan the release check." },
            { role: "assistant", text: "Next: add the release check" },
        ],
    });
    add({
        key: "copilot-books-1",
        sessionId: "copilot-books-1",
        folderRole: "private",
        baseSeconds: Date.UTC(2026, 3, 12, 9, 0, 0) / 1000,
        messages: [
            { role: "user", text: `Reconcile the invoice export for the studio. ${ctx.canary}` },
            { role: "assistant", text: "The invoice totals agree with the ledger." },
        ],
    });
    // A session directory with no events.jsonl, and one with an unsupported format version.
    {
        const dirName = "copilot-missing";
        ctx.addFile("home", [".copilot", "session-state", dirName, "workspace.yaml"], "id: copilot-missing\n");
        const dirPath = path.join(ctx.roots.home, ".copilot", "session-state", dirName);
        ctx.addProblem("copilot", dirPath, "missing-events");
        ctx.addFailed({
            key: "copilot-missing",
            tool: "copilot",
            sessionId: dirName,
            sourcePath: dirPath,
            reasonCategory: "missing-events",
        });
    }
    add({
        key: "copilot-v2",
        sessionId: "copilot-v2",
        folderRole: "main",
        baseSeconds: Date.UTC(2026, 3, 13, 9, 0, 0) / 1000,
        version: 2,
        messages: [{ role: "user", text: "A future format session." }],
    });
}

// ---------------------------------------------------------------------------------------------------------
// SQLite helper: build a database file in a temp dir, then keep its bytes as fixture data
// ---------------------------------------------------------------------------------------------------------

function sqliteBytes(build) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "move-in-testkit-sqlite-"));
    try {
        const file = path.join(dir, "store.db");
        const db = new DatabaseSync(file);
        try {
            build(db);
            try {
                db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
            } catch {
                // Not a WAL-mode database; nothing to checkpoint.
            }
        } finally {
            db.close();
        }
        return fs.readFileSync(file);
    } finally {
        fs.rmSync(dir, { recursive: true, force: true });
    }
}

// ---------------------------------------------------------------------------------------------------------
// OpenCode
// ---------------------------------------------------------------------------------------------------------

function writeOpenCode(ctx) {
    const base = Date.UTC(2026, 4, 1, 9, 0, 0) / 1000;
    const sessions = [];
    const add = (spec) => sessions.push(spec);
    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    add({
        key: "oc-site-1",
        sessionId: "oc-site-1",
        folderRole: "main",
        baseSeconds: base,
        messages: [
            { role: "user", text: "Show me the stylesheet setup." },
            { role: "assistant", text: `Here is the deploy key I found:\n${val("pem-opencode")}\nKeep it safe.` },
            { role: "assistant", text: "Running checks.", tool: "bash", toolOutput: "All checks passed." },
        ],
    });
    add({
        key: "oc-books-1",
        sessionId: "oc-books-1",
        folderRole: "private",
        baseSeconds: base + 600,
        messages: [
            { role: "user", text: `Summarize the bookkeeping entries. ${ctx.canary}` },
            { role: "assistant", text: "The entries balance." },
        ],
    });
    add({
        key: "oc-side-thread",
        sessionId: "oc-side-thread",
        folderRole: "third",
        baseSeconds: base + 1200,
        messages: [
            { role: "user", text: "Where does the sync script stop?" },
            { role: "assistant", text: "TODO: retry failed uploads in the sync script" },
        ],
    });

    const dbPath = path.join(ctx.roots.home, ".local", "share", "opencode", "opencode.db");
    const bytes = sqliteBytes((db) => {
        if (ctx.platform === "linux") db.exec("PRAGMA journal_mode=WAL;");
        db.exec(`
            CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT);
            CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT, directory TEXT, time_created INTEGER, time_updated INTEGER);
            CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
            CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, time_created INTEGER, data TEXT);
        `);
        const insertProject = db.prepare("INSERT INTO project VALUES (?, ?)");
        const insertSession = db.prepare("INSERT INTO session VALUES (?, ?, ?, ?, ?)");
        const insertMessage = db.prepare("INSERT INTO message VALUES (?, ?, ?, ?)");
        const insertPart = db.prepare("INSERT INTO part VALUES (?, ?, ?, ?, ?)");
        let projectSeq = 0;
        for (const spec of sessions) {
            const cwd = ctx.cwd(spec.folderRole);
            const projectId = `project-${++projectSeq}`;
            insertProject.run(projectId, cwd);
            const created = spec.baseSeconds * 1000;
            const updated = (spec.baseSeconds + 60) * 1000;
            insertSession.run(spec.sessionId, projectId, cwd, created, updated);
            let msgSeq = 0;
            for (const m of spec.messages) {
                const messageId = `msg-${spec.sessionId}-${++msgSeq}`;
                const role = m.role === "user" ? "user" : "assistant";
                const at = created + msgSeq * 1000;
                insertMessage.run(messageId, spec.sessionId, at, JSON.stringify({ role }));
                let partSeq = 0;
                const partId = () => `part-${spec.sessionId}-${msgSeq}-${++partSeq}`;
                if (m.text) {
                    const data = { type: "text", text: m.text };
                    if (m.tool) data.tool = m.tool;
                    insertPart.run(partId(), messageId, spec.sessionId, at, JSON.stringify(data));
                }
                if (m.tool) {
                    const toolData = { type: "tool", tool: m.tool, state: { output: m.toolOutput ?? "" } };
                    insertPart.run(partId(), messageId, spec.sessionId, at, JSON.stringify(toolData));
                }
            }
        }
    });
    ctx.addFile("home", [".local", "share", "opencode", "opencode.db"], bytes);
    for (const spec of sessions) {
        const expected = [];
        for (const m of spec.messages) {
            if (m.role === "user") {
                expected.push({ role: "user", text: m.text });
            } else {
                expected.push({ role: "assistant", text: m.text, ...(m.tool ? { tool: m.tool } : {}) });
                if (m.tool) expected.push({ role: "tool", text: m.toolOutput ?? "", tool: m.tool });
            }
        }
        ctx.addRow({
            key: spec.key,
            logicalKey: spec.key,
            tool: "opencode",
            sessionId: spec.sessionId,
            sourcePath: dbPath,
            cwd: ctx.cwd(spec.folderRole),
            messages: expected,
        });
    }
}

// ---------------------------------------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------------------------------------

function writeCursor(ctx) {
    const base = 1_765_500_000_000;
    const statePath = path.join(ctx.roots.appdata, "Cursor", "User", "globalStorage", "state.vscdb");
    const searchPath = path.join(ctx.roots.appdata, "Cursor", "User", "globalStorage", "conversation-search.db");
    const composers = [
        {
            id: "c-site-1",
            bubbles: [
                { type: 1, text: "Why is the dashboard chart blank?" },
                { type: 2, text: "The chart data query returns no rows." },
            ],
        },
        {
            id: "c-thread-todo",
            bubbles: [
                { type: 1, text: "Pick up the dashboard work." },
                { type: 2, text: "TODO: cache the composer list" },
            ],
        },
        {
            id: "c-dup",
            bubbles: [
                { type: 1, text: "Export the quarterly invoices." },
                { type: 2, text: "The invoices export is ready." },
            ],
        },
    ];
    const stateBytes = sqliteBytes((db) => {
        db.exec("CREATE TABLE cursorDiskKV (key TEXT UNIQUE, value BLOB);");
        const insert = db.prepare("INSERT INTO cursorDiskKV VALUES (?, ?)");
        for (const composer of composers) {
            const headers = [];
            const map = {};
            composer.bubbles.forEach((bubble, i) => {
                const bubbleId = `b${i + 1}`;
                headers.push({ bubbleId, type: bubble.type });
                map[bubbleId] = {
                    type: bubble.type,
                    text: bubble.text,
                    timingInfo: { created: base + i * 1000 },
                };
            });
            const value = JSON.stringify({
                composerId: composer.id,
                createdAt: base,
                lastUpdatedAt: base + 5000,
                text: "",
                fullConversationHeadersOnly: headers,
                conversationMap: map,
            });
            insert.run(`composerData:${composer.id}`, value);
        }
    });
    ctx.addFile("appdata", ["Cursor", "User", "globalStorage", "state.vscdb"], stateBytes);
    const searchRows = [
        { id: "c-dup", title: "Old export draft", body: "Different search-index text for the same conversation." },
        { id: "c-search-only", title: "Reading list notes", body: "Collect the reading links for next week." },
    ];
    const searchBytes = sqliteBytes((db) => {
        db.exec(`
            CREATE TABLE conversations (id TEXT, title TEXT, updated_at INTEGER, fts_rowid INTEGER);
            CREATE VIRTUAL TABLE conversation_fts USING fts5(title, body);
        `);
        const insertConv = db.prepare("INSERT INTO conversations VALUES (?, ?, ?, ?)");
        const insertFts = db.prepare("INSERT INTO conversation_fts (title, body) VALUES (?, ?)");
        for (const row of searchRows) {
            const res = insertFts.run(row.title, row.body);
            insertConv.run(row.id, row.title, base + 9000, Number(res.lastInsertRowid));
        }
    });
    ctx.addFile("appdata", ["Cursor", "User", "globalStorage", "conversation-search.db"], searchBytes);

    for (const composer of composers) {
        ctx.addRow({
            key: `cursor-${composer.id}`,
            logicalKey: composer.id,
            tool: "cursor",
            sessionId: composer.id,
            sourcePath: statePath,
            cwd: null,
            messages: composer.bubbles.map((b) => ({
                role: b.type === 1 ? "user" : "assistant",
                text: b.text,
            })),
        });
    }
    for (const row of searchRows) {
        ctx.addRow({
            key: `cursor-search-${row.id}`,
            logicalKey: row.id,
            tool: "cursor",
            sessionId: row.id,
            sourcePath: searchPath,
            cwd: null,
            messages: [
                { role: "system", text: row.title },
                { role: "assistant", text: row.body },
            ],
            cursorSearchCopy: row.id === "c-dup",
        });
    }
}

// ---------------------------------------------------------------------------------------------------------
// Windsurf
// ---------------------------------------------------------------------------------------------------------

function writeWindsurf(ctx) {
    // The alternate (Electron app-data) location is used for Alex, the home location for Riley.
    const id = `cascade-${ctx.persona}`;
    const segments =
        ctx.persona === "alex"
            ? ["Codeium", "Windsurf", "cascade", `${id}.pb`]
            : [".codeium", "windsurf", "cascade", `${id}.pb`];
    const rootKind = ctx.persona === "alex" ? "appdata" : "home";
    const data = Buffer.concat([
        Buffer.from([0x0a, 0x12, 0x08, 0x01, 0x12, 0x0c]),
        Buffer.from("FAKE_BINARY_NOT_A_TRANSCRIPT", "utf8"),
        Buffer.from([0x00, 0xff, 0xfe, 0x01]),
    ]);
    const target = ctx.addFile(rootKind, segments, data);
    ctx.addProblem("windsurf", target, "binary");
    ctx.addFailed({
        key: id,
        tool: "windsurf",
        sessionId: id,
        sourcePath: target,
        reasonCategory: "binary",
    });
}

// ---------------------------------------------------------------------------------------------------------
// Aider
// ---------------------------------------------------------------------------------------------------------

function writeAider(ctx) {
    const base = Date.UTC(2026, 4, 20, 10, 0, 0) / 1000;
    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    const add = (repoName, logicalKey, history, expected) => {
        const folder = `${ctx.info.repositoriesFolder}/${repoName}`;
        const segments = folder.split("/");
        const historyPath = ctx.addFile("home", [...segments, ".aider.chat.history.md"], history);
        ctx.addFile("home", [...segments, ".aider.input.history"], "check the admin link\ncontinue the importer\n");
        const pathString = path.join(ctx.roots.home, ...segments, ".aider.chat.history.md");
        const sessionId = `aider-${createHash("sha256").update(pathString, "utf8").digest("hex").slice(0, 8)}`;
        const cwd = path.join(ctx.roots.home, ...segments);
        ctx.addRow({
            key: sessionId,
            logicalKey,
            tool: "aider",
            sessionId,
            sourcePath: historyPath,
            cwd,
            messages: expected,
        });
    };
    add(
        ctx.info.aiderRepos[0],
        "aider-1",
        [
            "# aider chat started at 2026-05-20 10:00:00",
            "",
            `#### Check the admin link https://riley:${val("url-aider")}@example.invalid/admin`,
            "",
            "The admin page loads correctly.",
            "",
            "> Tokens: 1.2k sent, 300 received.",
            "",
        ].join("\n"),
        [
            { role: "user", text: `Check the admin link https://riley:${val("url-aider")}@example.invalid/admin` },
            { role: "assistant", text: "The admin page loads correctly." },
        ]
    );
    add(
        ctx.info.aiderRepos[1],
        "aider-2",
        [
            "# aider chat started at 2026-05-20 10:30:00",
            "",
            "#### Finish the importer",
            "",
            "The importer reads each row.",
            "TODO: backfill the ledger totals",
            "",
            "> Tokens: 900 sent, 120 received.",
            "",
        ].join("\n"),
        [
            { role: "user", text: "Finish the importer" },
            { role: "assistant", text: "The importer reads each row.\nTODO: backfill the ledger totals" },
        ]
    );
}

// ---------------------------------------------------------------------------------------------------------
// Antigravity
// ---------------------------------------------------------------------------------------------------------

function writeAntigravity(ctx) {
    const base = Date.UTC(2026, 5, 1, 10, 0, 0) / 1000;
    const id = "conv-ag-1";
    const segments = [".gemini", "antigravity-cli", "brain", id, ".system_generated", "logs", "transcript_full.jsonl"];
    const lines = [
        jsonLine({
            step_index: 0,
            type: "USER_INPUT",
            source: "USER_EXPLICIT",
            status: "DONE",
            content: "Summarize the release notes draft.",
            created_at: iso(base),
        }),
        jsonLine({
            step_index: 1,
            type: "PLANNER_RESPONSE",
            source: "MODEL",
            status: "DONE",
            content: "The draft lists the three fixes.",
            model: "m",
            tool_calls: [],
            created_at: iso(base, 5),
        }),
        jsonLine({ step_index: 2, type: "CHECKPOINT", source: "SYSTEM", status: "DONE", created_at: iso(base, 6) }),
    ].join("\n") + "\n";
    const target = ctx.addFile("home", segments, lines);
    ctx.addRow({
        key: id,
        logicalKey: id,
        tool: "antigravity",
        sessionId: id,
        sourcePath: target,
        cwd: null,
        messages: [
            { role: "user", text: "Summarize the release notes draft." },
            { role: "assistant", text: "The draft lists the three fixes." },
        ],
    });
    // Opaque app state under appdata is ignored, not discovered and not stored.
    const opaqueTarget = ctx.addFile(
        "appdata",
        ["Antigravity", "state", "conversations", "opaque.pb"],
        Buffer.concat([Buffer.from([0x0a, 0x08]), Buffer.from("OPAQUE_APP_STATE", "utf8")])
    );
    ctx.ignoredFiles.push(opaqueTarget);
    // Realistic noise under the other antigravity folder.
    ctx.addFile("home", [".gemini", "antigravity", "knowledge", "notes.txt"], "Synthetic knowledge note.\n");
}

// ---------------------------------------------------------------------------------------------------------
// ChatGPT and Claude.ai export zips
// ---------------------------------------------------------------------------------------------------------

function writeExports(ctx) {
    const v = ctx.values;
    const val = (id) => v.find((x) => x.id === id).value;
    const base = Date.UTC(2026, 6, 1, 9, 0, 0) / 1000;
    const chatgptConversations = [
        {
            id: "cg-thread",
            create_time: base,
            mapping: {
                b: {
                    id: "b",
                    parent: "a",
                    children: [],
                    message: {
                        author: { role: "assistant" },
                        content: { parts: ["Should we keep the old address book or archive it?"] },
                        create_time: base + 10,
                    },
                },
                a: {
                    id: "a",
                    parent: null,
                    children: ["b"],
                    message: {
                        author: { role: "user" },
                        content: { parts: ["The old address book is out of date."] },
                        create_time: base + 5,
                    },
                },
                x: { id: "x", parent: null, children: ["a"], message: null },
            },
        },
        {
            id: "cg-secret",
            create_time: base + 100,
            mapping: {
                z: {
                    id: "z",
                    parent: "m",
                    children: [],
                    message: {
                        author: { role: "assistant" },
                        content: { parts: ["I saved the staging value for the migration checklist."] },
                        create_time: base + 110,
                    },
                },
                m: {
                    id: "m",
                    parent: null,
                    children: ["z"],
                    message: {
                        author: { role: "user" },
                        content: { parts: [`Remember the staging token ${val("token-chatgpt")}.`] },
                        create_time: base + 105,
                    },
                },
            },
        },
        {
            id: "cg-normal",
            create_time: base + 200,
            mapping: {
                p: {
                    id: "p",
                    parent: null,
                    children: ["q"],
                    message: {
                        author: { role: "user" },
                        content: { parts: ["Plan a simple budget sheet."] },
                        create_time: base + 205,
                    },
                },
                q: {
                    id: "q",
                    parent: "p",
                    children: [],
                    message: {
                        author: { role: "assistant" },
                        content: { parts: ["Group the rows by month."] },
                        create_time: base + 210,
                    },
                },
            },
        },
    ];
    const chatgptZip = makeZip([["conversations.json", JSON.stringify(chatgptConversations)]]);
    const folder = ctx.info.exportsFolder;
    const folderSegments = folder.split("/");
    const chatZipTarget = ctx.addFile("home", [...folderSegments, "chatgpt-export.zip"], chatgptZip);
    const copyZipTarget = ctx.addFile("home", [...folderSegments, "zz-chatgpt-export-copy.zip"], Buffer.from(chatgptZip));
    const claudeConversations = [
        {
            uuid: "cl-secret",
            chat_messages: [
                { sender: "human", text: "What did the report say?", created_at: iso(base + 400) },
                {
                    sender: "assistant",
                    content: [{ type: "text", text: `The report API_KEY=${val("key-claude-ai")} is in the shared note.` }],
                    created_at: iso(base + 410),
                },
            ],
        },
        {
            uuid: "cl-normal",
            chat_messages: [
                { sender: "human", text: "List three study tips.", created_at: iso(base + 500) },
                {
                    sender: "assistant",
                    content: [{ type: "text", text: "Review notes, practice recall, and take breaks." }],
                    created_at: iso(base + 510),
                },
            ],
        },
    ];
    const claudeZip = makeZip([["conversations.json", JSON.stringify(claudeConversations)]]);
    const claudeZipTarget = ctx.addFile("home", [...folderSegments, "claude-ai-export.zip"], claudeZip);
    // A non-export zip in the same folder is ignored, never reported as a failure.
    const nonExportTarget = ctx.addFile(
        "home",
        [...folderSegments, "not-an-export.zip"],
        makeZip([["readme.txt", "This archive is not a conversation export.\n"]])
    );
    ctx.ignoredFiles.push(nonExportTarget);

    const addExportRows = (zipPath, label, conversations, kind) => {
        for (const c of conversations) {
            const messages =
                kind === "chatgpt"
                    ? chatGPTMessages(c)
                    : c.chat_messages.flatMap((m) => {
                          if (m.sender === "human") return [{ role: "user", text: m.text }];
                          if (m.sender === "assistant") return [{ role: "assistant", text: m.content[0].text }];
                          return [];
                      });
            ctx.addRow({
                key: `${kind}-${c.id ?? c.uuid}-${label}`,
                logicalKey: c.id ?? c.uuid,
                tool: "exports",
                sessionId: c.id ?? c.uuid,
                sourcePath: zipPath,
                cwd: null,
                messages,
                exportZip: label,
            });
        }
    };
    addExportRows(chatZipTarget, "original", chatgptConversations, "chatgpt");
    addExportRows(copyZipTarget, "copy", chatgptConversations, "chatgpt");
    addExportRows(claudeZipTarget, "original", claudeConversations, "claude");
    // Remember the expected source order of export zips for the duplicate pass.
    ctx.exportZips = [
        { path: chatZipTarget, label: "original", kind: "chatgpt" },
        { path: copyZipTarget, label: "copy", kind: "chatgpt" },
        { path: claudeZipTarget, label: "original", kind: "claude" },
    ];
    ctx.extraFolders = [
        path.join(ctx.roots.home, ...ctx.info.repositoriesFolder.split("/")),
        path.join(ctx.roots.home, ...folderSegments),
    ];
}

function chatGPTMessages(conversation) {
    const mapping = conversation.mapping;
    const referenced = new Set();
    for (const node of Object.values(mapping)) {
        for (const child of node.children ?? []) referenced.add(child);
    }
    let rootId = Object.keys(mapping).find((id) => !referenced.has(id)) ?? Object.keys(mapping)[0];
    const out = [];
    const visited = new Set();
    const walk = (id) => {
        if (!id || visited.has(id) || !mapping[id]) return;
        visited.add(id);
        const node = mapping[id];
        if (node.message) {
            const role = node.message.author?.role;
            if (role === "user" || role === "assistant" || role === "system" || role === "tool") {
                const parts = node.message.content?.parts;
                const text = Array.isArray(parts)
                    ? parts.filter((p) => typeof p === "string").join("\n")
                    : node.message.content?.text ?? "";
                if (text) out.push({ role, text });
            }
        }
        for (const child of node.children ?? []) walk(child);
    };
    walk(rootId);
    return out;
}

// ---------------------------------------------------------------------------------------------------------
// Duplicate resolution, matching inventory.rs's keeper order and content-hash pass
// ---------------------------------------------------------------------------------------------------------

const TOOL_ORDER = [
    "claude_code",
    "codex",
    "gemini",
    "copilot",
    "opencode",
    "cursor",
    "windsurf",
    "aider",
    "antigravity",
    "exports",
];

export function resolveDuplicates(ctx) {
    // Cursor's same-session keeper pass first: state.vscdb always wins over the search index.
    const cursorRows = ctx.rows.filter((r) => r.tool === "cursor");
    const stateBySession = new Map();
    for (const row of cursorRows) {
        if (row.sourcePath.endsWith("state.vscdb")) stateBySession.set(row.sessionId, row);
    }
    const duplicateGroups = [];
    for (const row of cursorRows) {
        if (!row.sourcePath.endsWith("state.vscdb") && stateBySession.has(row.sessionId)) {
            const keeper = stateBySession.get(row.sessionId);
            row.state = "skipped";
            row.reasonCategory = "duplicate-cursor";
            row.duplicateOf = keeper.sourcePath;
            row.contentHash = null;
            row.duplicateKind = "cursor-two-store";
            duplicateGroups.push({
                kind: "cursor-two-store",
                tool: "cursor",
                sessionId: row.sessionId,
                keeper: keeper.sourcePath,
                copy: row.sourcePath,
            });
        }
    }

    // Rows in scan order per tool: source path sorted for file/dir tools; exports follow the zip order.
    const seenContent = new Map();
    for (const tool of TOOL_ORDER) {
        const rows = ctx.rows.filter((r) => r.tool === tool && r.state === "parsed");
        if (tool === "exports") {
            const order = new Map((ctx.exportZips ?? []).map((z, i) => [z.path, i]));
            rows.sort((a, b) => (order.get(a.sourcePath) ?? 99) - (order.get(b.sourcePath) ?? 99));
        } else if (tool === "cursor") {
            // Keeper rows only remain; their order is not important for the content pass.
        } else if (tool === "aider") {
            // Aider has no duplicates; keep insertion order.
        } else {
            rows.sort((a, b) => (a.sourcePath < b.sourcePath ? -1 : a.sourcePath > b.sourcePath ? 1 : 0));
        }
        for (const row of rows) {
            if (!row.contentHash) continue;
            const first = seenContent.get(row.contentHash);
            if (first && first.tool === tool) {
                row.state = "skipped";
                row.reasonCategory = "duplicate-content";
                row.duplicateOf = first.sourcePath;
                row.duplicateKind = "content";
                duplicateGroups.push({
                    kind: "content",
                    tool,
                    sessionId: row.sessionId,
                    keeper: first.sourcePath,
                    copy: row.sourcePath,
                });
            } else if (!first) {
                seenContent.set(row.contentHash, { tool, sourcePath: row.sourcePath, sessionId: row.sessionId });
            } else {
                // Across tools a matching content hash would also dedupe in the real scan; keep the
                // first path as keeper and skip this one too.
                row.state = "skipped";
                row.reasonCategory = "duplicate-content";
                row.duplicateOf = first.sourcePath;
                row.duplicateKind = "content";
                duplicateGroups.push({
                    kind: "content",
                    tool,
                    sessionId: row.sessionId,
                    keeper: first.sourcePath,
                    copy: row.sourcePath,
                });
            }
        }
    }
    ctx.duplicateGroups = duplicateGroups;
    // A duplicate copy's expected hash is still the content hash except Cursor's same-session skip.
    for (const row of ctx.rows) {
        if (row.state === "skipped" && row.reasonCategory === "duplicate-content") {
            // contentHash already computed.
        }
    }
    return duplicateGroups;
}

/** Optional oversized sparse source for the over-cap check (`--overcap`). */
export function addOvercapFile(ctx) {
    const project = claudeProjectFolder(ctx.cwd("main"));
    const segments = [".claude", "projects", project, "overcap-session.jsonl"];
    const relPath = segments.join("/");
    const targetPath = path.join(ctx.roots.home, ...segments);
    const sparseSize = 2 * 1024 * 1024 * 1024 + 4096;
    ctx.files.set(`home/${relPath}`, {
        root: "home",
        relPath,
        targetPath,
        data: null,
        sparseSize,
    });
    ctx.addProblem("claude_code", targetPath, "over-cap");
    ctx.addFailed({
        key: "overcap-session",
        tool: "claude_code",
        sessionId: "overcap-session",
        sourcePath: targetPath,
        reasonCategory: "over-cap",
    });
}

/** Generate the corrupt-SQLite scan-only conformance fixture tree (minimal, no sessions). */
export function buildScanOnlyFixture({ platform, persona, seed, home, appdata }) {
    const roots = rootsFor(platform, home, appdata);
    const info = PERSONAS[persona];
    const base = logicalBase(platform, info?.name ?? "Riley", home);
    const files = [];
    const targetPath = path.join(roots.appdata, "Cursor", "User", "globalStorage", "state.vscdb");
    const data = Buffer.from("this is not a sqlite database\nand cannot be opened\n", "utf8");
    files.push({
        root: "appdata",
        relPath: ["Cursor", "User", "globalStorage", "state.vscdb"].join("/"),
        targetPath,
        data,
    });
    const rows = [
        {
            key: "cursor-corrupt",
            tool: "cursor",
            sessionId: "state",
            sourcePath: targetPath,
            state: "failed",
            messages: [],
            cwd: null,
            contentHash: null,
            reasonCategory: "corrupt-database",
        },
    ];
    const problems = [{ tool: "cursor", path: targetPath, category: "corrupt-database" }];
    return {
        platform,
        persona,
        info: info ?? { name: "Riley", folders: {}, privateFolder: "books" },
        seed,
        home: roots.home,
        appdata: roots.appdata,
        roots,
        base,
        files,
        rows,
        problems,
        extraFolders: [],
        ignoredFiles: [],
        scanOnly: true,
        duplicateGroups: [],
        values: [],
        canaries: [],
    };
}
