// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The landing scenes' data (agents.mjs, scenes.mjs, site.mjs): that each scripted agent is played by its own prompt and no
// other, that every layout is well formed, that nothing in them can name a real host, account or person, and that the demo
// site and project files come out as written.

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { AGENTS, AUDIT_OUTPUT, TEST_OUTPUT, agentsOf, scenesScript } from "./agents.mjs";
import { DEFAULT_PANES, PANE_OPEN_VIEWS, SCENES, SITE_PORT, WIDGETS, paneCount, siteUrl, withRoot } from "./scenes.mjs";
import { PROJECT_FILES, SITE, serveSite, writeSceneProjects } from "./site.mjs";
import { shots } from "./shots.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const CLI = join(here, "..", "fake-claude", "cli.mjs");
const ROOT = "D:/demo";

/** fake-claude's rule: the first unplayed turn whose `match` the prompt contains. */
const playedBy = (script, prompt) => script.turns.filter((t) => prompt.includes(t.match)).map((t) => t.match);

describe("the scripted agents", () => {
    it("every scene lists agents that exist, each in that scene, with distinct names", () => {
        const names = AGENTS.map((a) => a.name);
        expect(new Set(names).size).toBe(names.length);
        for (const scene of SCENES) {
            expect(scene.agents).toEqual(agentsOf(scene.id).map((a) => a.name));
            expect(scene.agents.length).toBeGreaterThanOrEqual(3);
        }
        expect(AGENTS.every((a) => SCENES.some((s) => s.id === a.scene))).toBe(true);
    });

    it("each prompt is played by its own turn and by no other (a prompt that contains another agent's phrase would be played wrongly)", () => {
        const script = scenesScript(ROOT);
        for (const a of AGENTS) {
            expect(a.prompt.includes(a.match), `${a.name}: its prompt contains its own match`).toBe(true);
            expect(playedBy(script, a.prompt), `${a.name}: exactly one turn matches`).toEqual([a.match]);
        }
    });

    it("builds a script of known steps only, with every {ROOT} replaced", () => {
        const script = scenesScript(`${ROOT}/`);
        expect(script.turns).toHaveLength(AGENTS.length);
        const known = new Set(["thinking", "text", "tool", "ask", "wait", "limit", "holdMs", "input", "result", "extra", "runMs"]);
        for (const turn of script.turns) {
            expect(turn.steps.length).toBeGreaterThan(0);
            for (const step of turn.steps) {
                expect(Object.keys(step).every((k) => known.has(k)), JSON.stringify(Object.keys(step))).toBe(true);
                if (step.tool) {
                    expect(step.input).toBeTypeOf("object");
                    expect(step.result).toBeTypeOf("string");
                }
            }
        }
        const text = JSON.stringify(script);
        expect(text).not.toContain("{ROOT}");
        expect(text).toContain(`${ROOT}/acme-web/`);
        expect(text).not.toContain(`${ROOT}//`);
    });

    it("each turn ends the way its scene needs: working, done, or asking", () => {
        const ends = Object.fromEntries(AGENTS.map((a) => [a.name, a.steps.at(-1)]));
        const asking = AGENTS.filter((a) => a.steps.some((s) => s.ask)).map((a) => a.name);
        expect(asking).toEqual(["fix-writer"]);
        for (const a of AGENTS) {
            const held = a.steps.some((s) => s.holdMs);
            const done = !held && !a.steps.some((s) => s.ask);
            // Every scene has agents caught mid-turn, and every scene but the security one an agent that has finished.
            expect(held || done || asking.includes(a.name), a.name).toBe(true);
        }
        for (const scene of SCENES) {
            const mine = agentsOf(scene.id);
            expect(mine.some((a) => a.steps.some((s) => s.holdMs)), `${scene.id} has an agent working`).toBe(true);
        }
        expect(ends["readme-writer"].text).toMatch(/^Done/);
    });

    it("the real stand-in plays a finished agent's turn through its tools to a result", async () => {
        const dir = mkdtempSync(join(tmpdir(), "scenes-script-"));
        const path = join(dir, "conversation.json");
        writeFileSync(path, JSON.stringify({ ...scenesScript(ROOT), msPerChunk: 0 }));
        const docs = AGENTS.find((a) => a.name === "readme-writer");
        const lines = await new Promise((resolve, reject) => {
            const child = spawn(process.execPath, [CLI, "--input-format", "stream-json", "--output-format", "stream-json"], { env: { ...process.env, FAKE_CLAUDE_SCRIPT: path } });
            const out = [];
            let buf = "";
            const timer = setTimeout(() => {
                child.kill();
                reject(new Error(`timed out with ${out.length} lines`));
            }, 15000);
            child.stdout.on("data", (d) => {
                buf += d;
                let i;
                while ((i = buf.indexOf("\n")) >= 0) {
                    const obj = JSON.parse(buf.slice(0, i));
                    buf = buf.slice(i + 1);
                    out.push(obj);
                    if (obj.type === "result") {
                        clearTimeout(timer);
                        child.stdin.end();
                        resolve(out);
                    }
                }
            });
            child.stdin.write(JSON.stringify({ type: "user", message: { role: "user", content: docs.prompt } }) + "\n");
        });
        const tools = lines.flatMap((l) => (l.message?.content ?? []).filter((c) => c.type === "tool_use").map((c) => c.name));
        expect(tools).toEqual(["Read", "Edit"]);
        expect(lines.at(-1)).toMatchObject({ type: "result", is_error: false });
    }, 30000);
});

describe("the scenes", () => {
    it("are the four modes of work, each with a shot id, a project, a scenario and eight panes", () => {
        expect(SCENES.map((s) => s.id)).toEqual(["development", "research", "security", "migration"]);
        for (const s of SCENES) {
            expect(s.shot).toBe(`landing-scene-${s.id}`);
            expect(["acme-web", "acme-orders", "acme-ledger"]).toContain(s.project);
            expect(s.scenario.length).toBeGreaterThan(120);
            // Agent panes, default panes kept and panes opened: eight read at the capture's zoom.
            expect(paneCount(s), s.id).toBe(8);
            for (const k of s.keep) expect(Object.keys(DEFAULT_PANES), `${s.id} keeps ${k}`).toContain(k);
        }
        // Only the research scene shows a picker, and each further agent needs a picker of its own to be started from.
        expect(SCENES.filter((s) => s.picker).map((s) => s.id)).toEqual(["research"]);
    });

    it("open each pane a way srv accepts: pane.open for its views (against a pane opened before), the widget route for the rest", () => {
        for (const s of SCENES) {
            const seen = new Set(["agents", ...s.agents]);
            for (const p of s.panes) {
                expect(seen.has(p.key), `${s.id}: ${p.key} twice`).toBe(false);
                if (PANE_OPEN_VIEWS.has(p.view)) {
                    // srv's pane.open takes only these views; anything else is refused with INVALID_VIEW.
                    expect(seen.has(p.split?.of), `${s.id}/${p.key} splits ${p.split?.of}, not opened yet`).toBe(true);
                    expect(["right", "down"]).toContain(p.split.dir);
                } else {
                    expect(WIDGETS[p.view], `${s.id}/${p.key}: ${p.view} is neither a pane.open view nor a known widget`).toBeDefined();
                    expect(p.split, `${s.id}/${p.key}: a widget is placed by the layout, not split`).toBeUndefined();
                }
                seen.add(p.key);
            }
        }
        // The views the scenes use that pane.open refuses are exactly the widgets.
        const used = new Set(SCENES.flatMap((s) => s.panes.map((p) => p.view)));
        expect([...used].filter((v) => !PANE_OPEN_VIEWS.has(v)).sort()).toEqual(["audit", "connectors", "kanban"]);
        expect(Object.keys(WIDGETS).sort()).toEqual(["audit", "connectors", "kanban", "picker"]);
        // Memory shows token counts and Operator Config entries, Tower the host's own processes and memory: never in a public frame.
        expect(used.has("memory") || used.has("tower")).toBe(false);
    });

    it("fill the paths in, and every file an editor opens or a terminal works in is one the projects write or demo-env makes", () => {
        const demoEnv = new Set(["acme-web/src/components/Header.tsx"]);
        for (const s of SCENES) {
            for (const p of s.panes) {
                const args = withRoot(p.open ?? {}, ROOT);
                expect(JSON.stringify(args)).not.toContain("{ROOT}");
                if (args.file) {
                    const rel = args.file.slice(ROOT.length + 1);
                    expect(PROJECT_FILES[rel] !== undefined || demoEnv.has(rel), `${s.id}: ${rel} exists`).toBe(true);
                }
                if (args.url) expect(args.url).toMatch(new RegExp(`^http://127\\.0\\.0\\.1:${SITE_PORT}/[a-z-]+\\.html$`));
                if (args.url) expect(SITE[args.url.split("/").at(-1)], `${s.id}: ${args.url} is a served page`).toBeDefined();
            }
        }
    });

    it("the security and migration boards have cards, with agents from the scene", () => {
        for (const id of ["security", "migration"]) {
            const s = SCENES.find((x) => x.id === id);
            expect(s.kanban.length).toBeGreaterThanOrEqual(4);
            for (const card of s.kanban) expect(s.agents).toContain(card.agent);
            // A card that starts after another names a card made before it.
            s.kanban.forEach((card, i) => {
                if (card.after !== undefined) expect(card.after).toBeLessThan(i);
            });
        }
        expect(siteUrl("shop.html")).toBe(`http://127.0.0.1:${SITE_PORT}/shop.html`);
    });
});

describe("nothing in the scenes can name anything real", () => {
    const corpus = () =>
        JSON.stringify({ agents: AGENTS, scenes: SCENES, site: SITE, files: PROJECT_FILES });

    it("uses only localhost, .example and .test addresses, and no email but one at acme.example", () => {
        const text = corpus();
        const hosts = [...text.matchAll(/https?:\/\/([a-z0-9.-]+)/gi)].map((m) => m[1].toLowerCase());
        for (const h of hosts) expect(/^(127\.0\.0\.1|localhost)$|\.(example|test)$/.test(h), `host ${h}`).toBe(true);
        // An address: a domain with a letter-only last label (a package at a version, `acme-web@1.4.2`, is not one).
        for (const m of text.matchAll(/[\w.+-]+@([\w-]+(?:\.[\w-]+)*\.[a-z]{2,})/gi)) expect(m[1].toLowerCase(), m[0]).toBe("acme.example");
    });

    it("has no machine path, user folder or secret-shaped value", () => {
        const text = corpus();
        expect(text).not.toMatch(/C:\\\\?Users|\/home\/|\/Users\/|\.agentmux|AGENTMUX_/i);
        expect(text).not.toMatch(/AKIA[0-9A-Z]{16}|ghp_[A-Za-z0-9]{20}|sk-[A-Za-z0-9]{20}|-----BEGIN/);
        // The one key in the scenes is a labelled demo value.
        expect([...text.matchAll(/demo-key-\d+/g)].length).toBeGreaterThan(0);
    });

    it("names its agents for their job, in lowercase words joined by hyphens", () => {
        for (const a of AGENTS) expect(a.name).toMatch(/^[a-z]+(-[a-z]+)+$/);
    });
});

describe("the terminals", () => {
    it("run only files the projects write, so no frame shows a real command's output", () => {
        for (const s of SCENES) {
            for (const p of s.panes.filter((x) => x.run)) {
                const m = /^node (tools\/[a-z-]+\.js)$/.exec(p.run);
                expect(m, `${s.id}/${p.key}: ${p.run}`).not.toBeNull();
                const rel = `${s.project}/${m[1]}`;
                expect(PROJECT_FILES[rel], `${rel} is written by the projects`).toBeDefined();
            }
        }
    });

    it("print what the agents beside them report", () => {
        const bashOf = (name) => AGENTS.find((a) => a.name === name).steps.find((s) => s.tool === "Bash").result;
        expect(bashOf("endpoint-tests")).toBe(TEST_OUTPUT);
        expect(bashOf("dep-auditor")).toBe(AUDIT_OUTPUT);
        expect(PROJECT_FILES["acme-web/tools/test-output.js"]).toBe(`console.log(${JSON.stringify(TEST_OUTPUT)});\n`);
        expect(PROJECT_FILES["acme-web/tools/audit-output.js"]).toBe(`console.log(${JSON.stringify(AUDIT_OUTPUT)});\n`);
    });
});

describe("the demo site and project files", () => {
    it("serves exactly the listed pages, as HTML, and nothing else", async () => {
        const server = await serveSite(0);
        try {
            for (const name of Object.keys(SITE)) {
                const res = await fetch(`http://127.0.0.1:${server.port}/${name}`);
                expect(res.status).toBe(200);
                expect(res.headers.get("content-type")).toContain("text/html");
                expect(await res.text()).toBe(SITE[name]);
            }
            expect((await fetch(`http://127.0.0.1:${server.port}/../package.json`)).status).toBe(404);
            expect((await fetch(`http://127.0.0.1:${server.port}/nope.html`)).status).toBe(404);
            expect(await (await fetch(`http://127.0.0.1:${server.port}/`)).text()).toBe(SITE["index.html"]);
        } finally {
            await server.stop();
        }
    });

    it("writes the projects under the given folder, and nowhere else", () => {
        const root = mkdtempSync(join(tmpdir(), "scenes-root-"));
        const written = writeSceneProjects(root);
        expect(written).toHaveLength(Object.keys(PROJECT_FILES).length);
        for (const path of written) {
            expect(path.startsWith(root)).toBe(true);
            expect(existsSync(path)).toBe(true);
        }
        expect(readFileSync(join(root, "acme-orders", "notes.md"), "utf8")).toContain("| Queue A | | | |");
    });

    it("the scripted notes edit starts from the file the project writes", () => {
        const compare = AGENTS.find((a) => a.name === "compare-writer");
        const edit = compare.steps.find((s) => s.tool === "Edit");
        expect(PROJECT_FILES["acme-orders/notes.md"]).toContain(edit.input.old_string);
        const migrator = AGENTS.find((a) => a.name === "schema-migrator");
        const read = migrator.steps.find((s) => s.tool === "Read");
        expect(read.result).toContain("ALTER TABLE entries");
        expect(PROJECT_FILES["acme-ledger/migrations/0001_ledger.sql"]).toContain("ALTER TABLE entries");
    });
});

describe("the landing-scenes suite", () => {
    it("has one shot per scene, each a whole window with a prep, a verify and a cleanup", () => {
        expect(shots.map((s) => s.id)).toEqual(SCENES.map((s) => s.shot));
        for (const s of shots) {
            expect(s.selector).toBe("body");
            expect(s.title.length).toBeGreaterThan(10);
            expect(s.description.length).toBeGreaterThan(100);
            for (const hook of ["prep", "verify", "cleanup"]) expect(s[hook], `${s.id}.${hook}`).toBeTypeOf("function");
            // A frame with several agents is checked by a person before it is published.
            expect(s.containsWorkspaceData).toBe("review");
        }
    });
});
