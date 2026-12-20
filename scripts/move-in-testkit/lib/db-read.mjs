// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Read-only helpers over the captured SQLite stores (Node's built-in node:sqlite, no npm dependency): Move in
// history zones, board cards, agent definitions, memory passes and Vault entries. Missing tables/files return
// empty results with a note so a scorer check can report unknown evidence instead of crashing.

import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

function walkDbFiles(root, depth, out) {
    if (depth < 0 || !fs.existsSync(root)) return out;
    let entries;
    try {
        entries = fs.readdirSync(root, { withFileTypes: true });
    } catch {
        return out;
    }
    for (const entry of entries) {
        const full = path.join(root, entry.name);
        if (entry.isDirectory()) walkDbFiles(full, depth - 1, out);
        else if (entry.isFile() && /\.db$/i.test(entry.name)) out.push(full);
    }
    return out;
}

export function listCapturedDbs(capturedDir) {
    if (!capturedDir || !fs.existsSync(capturedDir)) return [];
    // Installed captures sit under captured/db/channels/<channel>/versions/<version>/data/db/ (6 directories
    // deep before the db folder); walk deeply enough for that layout and any extra nesting.
    return walkDbFiles(capturedDir, 14, []).map((file) => ({
        file,
        rel: path.relative(capturedDir, file).replace(/\\/g, "/"),
        basename: path.basename(file),
    }));
}

export function openCapturedDb(file) {
    try {
        return new DatabaseSync(file, { readOnly: true });
    } catch {
        try {
            return new DatabaseSync(file);
        } catch {
            return null;
        }
    }
}

export function tablesOf(db) {
    try {
        return db
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
            .all()
            .map((r) => r.name);
    } catch {
        return [];
    }
}

export function queryAll(db, sql, params = []) {
    try {
        const stmt = db.prepare(sql);
        return stmt.all(...params);
    } catch {
        return [];
    }
}

function asText(data) {
    if (data == null) return "";
    if (typeof data === "string") return data;
    try {
        return Buffer.from(data).toString("utf8");
    } catch {
        return String(data);
    }
}

/** Read every stored file in the Move in zones (`move-in:<tool>`) from captured filestore.db copies. */
export function readMoveInStore(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const result = {
        found: false,
        files: [],
        sessions: [],
        countsByTool: {},
        dbFiles: [],
        notes: [],
    };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            if (!tables.includes("db_wave_file")) continue;
            result.found = true;
            result.dbFiles.push(info.rel);
            const rows = queryAll(
                db,
                "SELECT zoneid, name, size FROM db_wave_file WHERE zoneid LIKE 'move-in:%' ORDER BY zoneid, name"
            );
            for (const row of rows) {
                const parts = queryAll(db, "SELECT partidx, data FROM db_file_data WHERE zoneid = ? AND name = ? ORDER BY partidx", [
                    row.zoneid,
                    row.name,
                ]);
                const text = parts.map((p) => asText(p.data)).join("");
                const tool = String(row.zoneid).slice("move-in:".length);
                const file = {
                    db: info.rel,
                    zone: row.zoneid,
                    tool,
                    name: row.name,
                    size: row.size,
                    actualBytes: Buffer.byteLength(text, "utf8"),
                    text,
                };
                result.files.push(file);
                const match = /^import\/([^/]+)\/([^/]+)\/transcript\.jsonl$/.exec(row.name);
                if (match) {
                    const sid = decodeURIComponent(match[1]);
                    result.sessions.push({ tool, sessionId: sid, zone: row.zoneid, name: row.name, hash: match[2] });
                    // One stored transcript file is one imported session version (a sessionId can appear twice
                    // when a tool rewrote it with distinct content; both are stored under their own hash dir).
                    result.countsByTool[tool] = (result.countsByTool[tool] ?? 0) + 1;
                }
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    if (!result.found) result.notes.push("no captured filestore.db with db_wave_file was found");
    return result;
}

/** Board and task rows from captured work stores (tables db_boards, db_work_queue, db_work_cards). */
export function readBoardState(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const out = { boards: [], tasks: [], dbFiles: [], notes: [] };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            if (!tables.includes("db_boards")) continue;
            out.dbFiles.push(info.rel);
            for (const b of queryAll(db, "SELECT id, slug, name, archived FROM db_boards")) {
                out.boards.push({ db: info.rel, id: b.id, slug: b.slug, name: b.name, archived: Boolean(b.archived) });
            }
            if (tables.includes("db_work_cards")) {
                const rows = queryAll(
                    db,
                    `SELECT q.id AS work_id, q.title AS title, q.payload AS payload, q.kind AS kind, q.state AS state,
                            c.board_id AS board_id, c.board_num AS board_num
                     FROM db_work_queue q JOIN db_work_cards c ON c.work_id = q.id`
                );
                for (const r of rows) {
                    out.tasks.push({
                        db: info.rel,
                        workId: r.work_id,
                        title: r.title,
                        payload: r.payload,
                        kind: r.kind,
                        state: r.state,
                        boardId: r.board_id,
                        boardNum: r.board_num,
                    });
                }
            } else if (tables.includes("db_work_queue")) {
                for (const r of queryAll(db, "SELECT id, title, payload, kind, state FROM db_work_queue")) {
                    out.tasks.push({ db: info.rel, workId: r.id, title: r.title, payload: r.payload, kind: r.kind, state: r.state, boardId: null });
                }
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    return out;
}

/**
 * Live layout objects (tabs, blocks, layouts, workspaces) from captured objects.db copies. Only rows that
 * exist now are returned, so a deleted tab is not seen through saga logs, WAL frames or freed pages.
 */
export function readLiveLayoutTexts(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const layoutTables = ["db_tab", "db_block", "db_layout", "db_workspace"];
    const out = { found: false, rows: [], dbFiles: [] };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            const present = layoutTables.filter((t) => tables.includes(t));
            if (present.length === 0) continue;
            out.found = true;
            out.dbFiles.push(info.rel);
            for (const table of present) {
                for (const row of queryAll(db, `SELECT oid, data FROM ${table}`)) {
                    out.rows.push({ db: info.rel, table, oid: row.oid, data: asText(row.data) });
                }
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    return out;
}

/** Agent definitions from captured stores (db_agents, legacy db_agent_definitions). */
export function readAgentDefs(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const out = { agents: [], dbFiles: [], notes: [] };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            if (tables.includes("db_agents")) {
                out.dbFiles.push(info.rel);
                for (const a of queryAll(db, "SELECT id, name, slug, provider, is_template FROM db_agents")) {
                    out.agents.push({ db: info.rel, id: a.id, name: a.name, slug: a.slug, provider: a.provider, isTemplate: Boolean(a.is_template) });
                }
            } else if (tables.includes("db_agent_definitions")) {
                out.dbFiles.push(info.rel);
                for (const a of queryAll(db, "SELECT id, name, provider, is_seeded FROM db_agent_definitions")) {
                    out.agents.push({ db: info.rel, id: a.id, name: a.name, slug: "", provider: a.provider, isTemplate: Boolean(a.is_seeded) });
                }
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    return out;
}

/** Memory passes from captured stores (db_dreams). */
export function readDreams(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const out = { dreams: [], dbFiles: [], notes: [] };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            if (!tables.includes("db_dreams")) continue;
            out.dbFiles.push(info.rel);
            for (const d of queryAll(
                db,
                "SELECT id, state, agent_id, memory_kind, input_tokens, output_tokens, cost_usd, cost_known, created_at_ms FROM db_dreams"
            )) {
                out.dreams.push({
                    db: info.rel,
                    id: d.id,
                    state: d.state,
                    agentId: d.agent_id,
                    memoryKind: d.memory_kind,
                    inputTokens: d.input_tokens,
                    outputTokens: d.output_tokens,
                    costUsd: d.cost_known ? d.cost_usd : null,
                    createdAtMs: d.created_at_ms,
                });
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    return out;
}

/** Saved Vault entries (db_vault_entries), used to prove undo kept pre-existing entries and left none behind. */
export function readVaultEntries(capturedDir) {
    const dbs = listCapturedDbs(capturedDir);
    const out = { entries: [], dbFiles: [] };
    for (const info of dbs) {
        const db = openCapturedDb(info.file);
        if (!db) continue;
        try {
            const tables = tablesOf(db);
            if (!tables.includes("db_vault_entries")) continue;
            out.dbFiles.push(info.rel);
            for (const e of queryAll(db, "SELECT id, kind, label, created_at FROM db_vault_entries")) {
                out.entries.push({ db: info.rel, id: e.id, kind: e.kind, label: e.label, createdAt: e.created_at });
            }
        } finally {
            try {
                db.close();
            } catch {
                // ignore
            }
        }
    }
    return out;
}
