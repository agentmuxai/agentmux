// Copyright 2026, AgentMux Corp
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, writeFileSync } from "node:fs";
import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { findReds, isRed, report, render, scheduledWorkflows, streak } from "./red-watch.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
let id = 100;
const run = (conclusion, day) => ({ id: id++, conclusion, created_at: `2026-12-${String(day).padStart(2, "0")}T08:43:00Z` });
// newest first, as the API answers
const runs = (...cs) => cs.map((c, i) => run(c, 10 - i));

describe("when a scheduled workflow is red", () => {
    it("is red on two failed scheduled runs in a row, not on one", () => {
        expect(isRed(runs("failure", "failure", "success"))).toBe(true);
        expect(isRed(runs("failure", "success", "failure"))).toBe(false);
        expect(isRed(runs("success", "failure", "failure"))).toBe(false);
        expect(isRed(runs("failure"))).toBe(false);
        expect(isRed([])).toBe(false);
    });

    it("counts a timed-out run as red", () => {
        expect(isRed(runs("timed_out", "failure"))).toBe(true);
    });

    it("counts a cancelled run, but not as a failure: three without a success are red, two cancelled are not", () => {
        expect(isRed(runs("cancelled", "cancelled", "cancelled", "success"))).toBe(true);
        expect(isRed(runs("cancelled", "failure", "cancelled", "success"))).toBe(true);
        expect(isRed(runs("cancelled", "cancelled", "success"))).toBe(false);
        expect(isRed(runs("cancelled", "failure", "success"))).toBe(false);
        expect(isRed(runs("failure", "cancelled", "failure"))).toBe(true);
    });

    it("passes over a skipped run: it says nothing either way", () => {
        expect(isRed(runs("failure", "skipped", "success"))).toBe(false);
        expect(isRed(runs("failure", "skipped", "failure"))).toBe(true);
    });

    it("says how many red runs in a row and since when", () => {
        const s = streak(runs("failure", "failure", "failure", "success", "failure"));
        expect(s.red).toHaveLength(3);
        expect(s.since).toBe("2026-12-08T08:43:00Z");
    });
});

describe("the standing issue's body", () => {
    const red = (file, owner, leader, cs) => ({ file, owner, leader, ...streak(runs(...cs)) });

    it("is empty when nothing is red, so the workflow closes the issue", () => {
        expect(render({ reds: [] })).toBe("");
    });

    it("names the workflow, its owner, the streak and a link to the latest run, and nothing from a log", () => {
        const body = render({ reds: [red("ci-nightly-build.yml", "platform", "AgentY", ["failure", "failure", "failure"])], runUrl: "https://github.com/x/y/actions/runs/9" });
        expect(body).toMatch(/\| `ci-nightly-build.yml` \| `platform` \(`AgentY`\) \| 3 \| `2026-12-08` \| \[run (\d+)\]\(https:\/\/github\.com\/agentmuxai\/agentmux\/actions\/runs\/\1\) \|/);
        expect(body).toContain("[This check](https://github.com/x/y/actions/runs/9)");
    });

    it("shows a value as an inert code span: no backtick, pipe, newline or link gets through", () => {
        const body = render({ reds: [red("a`|[x](http://evil)\n.yml", "pl`atform", "A|gent", ["failure", "failure"])] });
        const row = body.split("\n").find((l) => l.includes("evil"));
        expect(row.match(/\|/g)).toHaveLength(6);
        // the hostile text sits inside a code span that no backtick can close early: shown as text, never rendered as a link
        expect(row).toMatch(/^\| `[^`]*\(http:\/\/evil\)[^`]*` \| `[^`]*` \(`[^`]*`\) \| 2 \|/);
        expect(body.split("\n").filter((l) => l.startsWith("| `"))).toHaveLength(1);
    });

    it("the run link is built from the run's id, not from a url the API sent", () => {
        const w = { file: "a.yml", owner: "platform", leader: "AgentY", red: [{ id: 7, html_url: "https://evil.example/x", created_at: "2026-12-01T00:00:00Z", conclusion: "failure" }], since: "2026-12-01T00:00:00Z" };
        expect(render({ reds: [w] })).not.toContain("evil.example");
    });
});

describe("finding the red workflows", () => {
    const get = (table) => async (url) => {
        const file = decodeURIComponent(new URL(url).pathname.split("/workflows/")[1].split("/")[0]);
        expect(url).toContain("event=schedule");
        expect(url).toContain("branch=main");
        if (!(file in table)) return { status: 404, bytes: new Uint8Array() };
        return { status: 200, bytes: Buffer.from(JSON.stringify({ workflow_runs: table[file] })) };
    };
    const w = (file) => ({ file, owner: "platform", leader: "AgentY" });

    it("returns the workflows that are red, and names the ones that could not be read instead of counting them green", async () => {
        const table = { "a.yml": runs("failure", "failure"), "b.yml": runs("failure", "success"), "c.yml": runs("success", "success") };
        const { reds, unread } = await findReds({ workflows: [w("a.yml"), w("b.yml"), w("c.yml"), w("gone.yml")], repo: "agentmuxai/agentmux", get: get(table) });
        expect(reds.map((r) => r.file)).toEqual(["a.yml"]);
        expect(unread).toEqual(["gone.yml"]);
    });
});

describe("the report", () => {
    const get = (table) => async (url) => {
        const file = decodeURIComponent(new URL(url).pathname.split("/workflows/")[1].split("/")[0]);
        if (!(file in table)) return { status: 503, bytes: new Uint8Array() };
        return { status: 200, bytes: Buffer.from(JSON.stringify({ workflow_runs: table[file] })) };
    };
    const w = (file) => ({ file, owner: "platform", leader: "AgentY" });
    const ask = (workflows, table) => report({ workflows, repo: "agentmuxai/agentmux", get: get(table) });

    it("is empty when every workflow could be read and none is red", async () => {
        expect(await ask([w("a.yml"), w("b.yml")], { "a.yml": runs("success", "failure"), "b.yml": runs("failure", "success") })).toBe("");
    });

    it("is NOT an all-clear when a workflow could not be read and none of the others is red: it throws, so the standing issue is left as it is", async () => {
        await expect(ask([w("a.yml"), w("b.yml")], { "a.yml": runs("success", "success") })).rejects.toThrow(/could not be read.*b.yml/);
    });

    it("still reports the red ones when another workflow could not be read", async () => {
        const body = await ask([w("a.yml"), w("b.yml")], { "a.yml": runs("failure", "failure") });
        expect(body).toContain("`a.yml`");
    });
});

describe("the scheduled workflows of a directory", () => {
    it("lists a workflow with its schedule at any indent, with its owner line, and none without a schedule", () => {
        const dir = mkdtempSync(join(tmpdir(), "red-watch-"));
        writeFileSync(join(dir, "a.yml"), "# owner: platform (AgentY's seat)\nname: a\non:\n  schedule:\n    - cron: '1 * * * *'\n");
        writeFileSync(join(dir, "b.yml"), "# owner: product (AgentX's seat)\nname: b\non:\n    schedule:\n        - cron: '1 * * * *'\n");
        writeFileSync(join(dir, "c.yml"), "name: c\non:\n  push:\n");
        writeFileSync(join(dir, "d.yml"), "name: d\non:\n  schedule:\n    - cron: '1 * * * *'\n");
        expect(scheduledWorkflows(dir)).toEqual([
            { file: "a.yml", owner: "platform", leader: "AgentY" },
            { file: "b.yml", owner: "product", leader: "AgentX" },
            { file: "d.yml", owner: "none", leader: "" },
        ]);
    });

    it("reads the repository's own workflows, each with an owner", () => {
        const all = scheduledWorkflows(join(ROOT, ".github", "workflows"));
        expect(all.map((x) => x.file)).toContain("red-watch.yml");
        expect(all.filter((x) => x.owner === "none").map((x) => x.file)).toEqual([]);
    });
});

describe("red-watch.yml", () => {
    const wf = readFileSync(join(ROOT, ".github/workflows/red-watch.yml"), "utf8").replace(/\r\n/g, "\n");

    it("runs on a schedule with an owner, from main, and writes only issues", () => {
        expect(wf).toMatch(/^# owner: \S/m);
        expect(wf).toMatch(/schedule:/);
        expect(wf).toMatch(/permissions:\n {2}contents: read\n {2}actions: read\n {2}issues: write\n/);
        expect(wf.match(/: write/g)).toHaveLength(1);
        expect(wf).toMatch(/ref: main\n/);
        expect(wf).not.toMatch(/secrets\.|id-token|environment:|pull_request/);
    });

    it("pins its actions by commit", () => {
        const uses = [...wf.matchAll(/uses: (\S+)/g)].map((m) => m[1]);
        expect(uses.length).toBeGreaterThan(0);
        for (const u of uses) expect(u).toMatch(/^actions\/[a-z-]+@[0-9a-f]{40}$/);
    });

    it("checks out what the script reads: the workflows and its own scripts", () => {
        for (const p of [".github/workflows", "scripts/red-watch.mjs", "scripts/release-watch.mjs", "scripts/release-channels.mjs"]) expect(wf).toContain(p);
    });
});

describe("reading more than one page of runs", () => {
    /** A fake get that serves a workflow's runs ten to a page, as the API does, and counts the pages asked for. */
    const paged = (all) => {
        const asked = [];
        const get = async (url) => {
            const u = new URL(url);
            const page = Number(u.searchParams.get("page") ?? 1);
            asked.push(page);
            expect(u.searchParams.get("per_page")).toBe("10");
            return { status: 200, bytes: Buffer.from(JSON.stringify({ workflow_runs: all.slice((page - 1) * 10, page * 10) })) };
        };
        return { get, asked };
    };
    const many = (n, c) => Array.from({ length: n }, () => c);
    const w = (file) => ({ file, owner: "platform", leader: "AgentY" });
    const find = (all) => {
        const { get, asked } = paged(runs(...all));
        return findReds({ workflows: [w("a.yml")], repo: "agentmuxai/agentmux", get }).then((r) => ({ ...r, asked }));
    };

    it("reads past a first page of cancelled runs to the failures and the success behind them", async () => {
        const { reds, unread, asked } = await find([...many(10, "cancelled"), "failure", "failure", "success"]);
        expect(reds.map((r) => r.file)).toEqual(["a.yml"]);
        expect(reds[0].red).toHaveLength(12);
        expect(unread).toEqual([]);
        expect(asked).toEqual([1, 2]);
    });

    it("counts a streak longer than one page to the run that ends it", async () => {
        const { reds, asked } = await find([...many(13, "failure"), "success", "failure"]);
        expect(reds[0].red).toHaveLength(13);
        expect(asked).toEqual([1, 2]);
    });

    it("stops at the first page that has the run that ends the streak", async () => {
        const { reds, asked } = await find(["success", ...many(30, "failure")]);
        expect(reds).toEqual([]);
        expect(asked).toEqual([1]);
    });

    it("stops when the history is used up, and a short one is not red or unread", async () => {
        const { reds, unread, asked } = await find(["failure", "cancelled"]);
        expect(reds).toEqual([]);
        expect(unread).toEqual([]);
        expect(asked).toEqual([1]);
    });

    it("is unread, not green, when five pages hold only skipped runs", async () => {
        const { reds, unread, asked } = await find(many(60, "skipped"));
        expect(reds).toEqual([]);
        expect(unread).toEqual(["a.yml"]);
        expect(asked).toEqual([1, 2, 3, 4, 5]);
    });

    it("is unread when the limit is reached with only one red run and nothing that ends it", async () => {
        const { reds, unread } = await find(["failure", ...many(59, "skipped")]);
        expect(reds).toEqual([]);
        expect(unread).toEqual(["a.yml"]);
    });

    it("is red when the limit is reached inside a streak that already has enough red runs", async () => {
        const { reds, unread, asked } = await find(many(60, "failure"));
        expect(reds[0].red).toHaveLength(50);
        expect(unread).toEqual([]);
        expect(asked).toEqual([1, 2, 3, 4, 5]);
    });

    it("gives no all-clear for a workflow it could not read far enough, so the standing issue stays", async () => {
        const { get } = paged(runs(...many(60, "skipped")));
        await expect(report({ workflows: [w("a.yml")], repo: "agentmuxai/agentmux", get })).rejects.toThrow(/could not be read.*a.yml/);
    });
});
