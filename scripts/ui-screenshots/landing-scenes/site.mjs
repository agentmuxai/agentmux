// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the scenes' browser panes show, and the project files their editors and terminals open: all made up. The pages are
// served from this process on 127.0.0.1 (serveSite), so no frame shows a real site, and the files are written under the demo
// folder (writeSceneProjects), beside the acme-web project demo-env.mjs makes.

import { createServer } from "node:http";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { AUDIT_OUTPUT, TEST_OUTPUT } from "./agents.mjs";
import { SITE_PORT } from "./scenes.mjs";

const page = (title, body) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>${title}</title>
<style>
  body { font: 16px/1.55 system-ui, sans-serif; margin: 0; background: #fff; color: #1d2433; }
  header { background: #1d2433; color: #fff; padding: 14px 28px; display: flex; justify-content: space-between; align-items: center; }
  header .total { background: #ffd24a; color: #1d2433; border-radius: 12px; padding: 3px 12px; font-weight: 600; }
  main { max-width: 46rem; margin: 0 auto; padding: 24px 28px 48px; }
  h1 { font-size: 1.6rem; margin: 0 0 .4em; } h2 { font-size: 1.15rem; margin-top: 1.6em; }
  code { background: #eef1f6; padding: 1px 5px; border-radius: 4px; }
  table { border-collapse: collapse; width: 100%; } td, th { text-align: left; border-bottom: 1px solid #dde2ea; padding: 6px 8px; }
  .note { background: #eef6ff; border-left: 4px solid #3b82f6; padding: 8px 14px; margin: 1em 0; }
</style></head><body>${body}</body></html>`;

const queuePage = (letter, name, tagline, rows, notes) =>
    page(
        `Queue ${letter}: ${tagline}`,
        `<header><strong>${name}</strong><span>Documentation</span></header><main>
<h1>Queue ${letter}: ${tagline}</h1>
<p>${notes[0]}</p>
<h2>Delivery guarantees</h2>
<table><tr><th>Property</th><th>Behaviour</th></tr>${rows.map(([a, b]) => `<tr><td>${a}</td><td>${b}</td></tr>`).join("")}</table>
<div class="note">${notes[1]}</div>
<h2>Configuration</h2>
<p>Set <code>retries</code> and <code>backoff</code> per queue; the defaults are listed above.</p>
</main>`,
    );

/** The pages of the demo site, by file name. */
export const SITE = {
    "index.html": page("Demo site", `<main><h1>Demo site</h1><p>Pages for the AgentMux landing scenes.</p></main>`),
    "queue-a.html": queuePage("A", "Plume Queue", "delivery guarantees", [
        ["Delivery", "At-least-once"],
        ["Retries", "5, with exponential backoff"],
        ["Ordering", "In order within a group; groups run in parallel"],
    ], ["Jobs are grouped by a key you choose, so work for one customer stays in order.", "A job that fails 5 times moves to the failed list and stays there for 7 days."]),
    "queue-b.html": queuePage("B", "Ledgerline", "reliability", [
        ["Delivery", "Exactly-once inside a database transaction"],
        ["Retries", "3 by default, set per job"],
        ["Ordering", "None across jobs"],
    ], ["Enqueue in the same transaction as your data and the job exists if, and only if, the data does.", "Throughput is lower than the others because every job is a row."]),
    "queue-c.html": queuePage("C", "Tern", "retries and lanes", [
        ["Delivery", "At-least-once"],
        ["Retries", "Up to 10, then a dead-letter list"],
        ["Ordering", "Strict inside a lane; lanes have priorities"],
    ], ["Use lanes to keep refunds ahead of newsletters.", "The dead-letter list can be replayed from the dashboard."]),
    "shop.html": page(
        "Acme shop",
        `<header><strong>Acme</strong><span class="total">3 items · $45.47</span></header><main>
<h1>Mugs and posters</h1>
<table><tr><th>Product</th><th>Price</th></tr><tr><td>Mug</td><td>$14.00</td></tr><tr><td>Poster</td><td>$28.00</td></tr><tr><td>Sticker pack</td><td>$3.00</td></tr></table>
<div class="note">Cart total including tax: <strong>$45.47</strong></div>
</main>`,
    ),
};

/** The project files the scenes open, besides acme-web's own (demo-env.mjs): path under the demo folder, then content. */
export const PROJECT_FILES = {
    "acme-web/fix-key.patch": `--- a/config/app.json
+++ b/config/app.json
@@ -1,4 +1,4 @@
 {
   "name": "acme-web",
-  "payments": { "apiKey": "demo-key-0000" }
+  "payments": { "apiKey": "\${PAYMENTS_API_KEY}" }
 }
`,
    "acme-web/config/app.json": `{\n  "name": "acme-web",\n  "payments": { "apiKey": "demo-key-0000" }\n}\n`,
    // What the scenes' terminals run: a fixed output, the same the agents beside them report, so no frame shows a real command's
    // output (a package manager's errors, a registry call, this machine's paths).
    "acme-web/tools/test-output.js": `console.log(${JSON.stringify(TEST_OUTPUT)});\n`,
    "acme-web/tools/audit-output.js": `console.log(${JSON.stringify(AUDIT_OUTPUT)});\n`,
    "acme-orders/docs/queue-a.md": `# Queue A: delivery guarantees\n\nJobs are grouped by a key you choose, so work for one customer stays in order.\n\n| Property | Behaviour |\n|---|---|\n| Delivery | At-least-once |\n| Retries | 5, with exponential backoff |\n| Ordering | In order within a group; groups run in parallel |\n\n> A job that fails 5 times moves to the failed list and stays there for 7 days.\n`,
    "acme-orders/docs/queue-b.md": `# Queue B: reliability\n\nEnqueue in the same transaction as your data and the job exists if, and only if, the data does.\n\n| Property | Behaviour |\n|---|---|\n| Delivery | Exactly-once inside a database transaction |\n| Retries | 3 by default, set per job |\n| Ordering | None across jobs |\n\n> Throughput is lower than the others because every job is a row.\n`,
    "acme-orders/package.json": `{ "name": "acme-orders", "version": "0.3.0", "private": true }\n`,
    "acme-orders/notes.md": `# Queue comparison

Which job queue should order processing use? Notes from the team's read of the three candidates.

| | Retries | Ordering | Delivery |
|---|---|---|---|
| Queue A | | | |
| Queue B | | | |
| Queue C | | | |

## Questions
- Do refunds need to run in order?
- What happens to a job that keeps failing?
`,
    "acme-orders/bench/run.js": `// Benchmarks the three queues with a fixed number of jobs.\nconsole.log("queue-a   20000 jobs  4.1 s   4878 jobs/s");\nconsole.log("queue-b   20000 jobs  6.3 s   3175 jobs/s");\nconsole.log("queue-c   20000 jobs  3.2 s   6250 jobs/s");\n`,
    "acme-ledger/package.json": `{ "name": "acme-ledger", "version": "2.7.0", "private": true }\n`,
    "acme-ledger/README.md": `# acme-ledger\n\nThe ledger service's database, moving from version 13 to version 16.\n`,
    "acme-ledger/migrations/0001_ledger.sql": `-- 13 → 16
ALTER TABLE entries ADD COLUMN currency text NOT NULL DEFAULT 'USD';
CREATE INDEX entries_account ON entries (account_id, posted_at);
`,
    "acme-ledger/CUTOVER.md": `# Cutover

1. Freeze writes
2. Take a snapshot
3. Run the migration
4. Check counts
5. Reopen writes
`,
    "acme-ledger/tools/counts.js": `// Compares row counts before and after.\nconsole.log("table       before      after       match");\nconsole.log("entries     1,204,118   1,204,118   yes");\nconsole.log("accounts       18,402      18,402   yes");\nconsole.log("balances       18,402      18,402   yes");\nconsole.log("all 3 tables match");\n`,
};

/** Writes the scene projects under `root` (the folder that holds acme-web); returns the files written. */
export function writeSceneProjects(root) {
    const written = [];
    for (const [rel, content] of Object.entries(PROJECT_FILES)) {
        const path = join(root, ...rel.split("/"));
        mkdirSync(dirname(path), { recursive: true });
        writeFileSync(path, content.replaceAll("{ROOT}", root.replace(/\\/g, "/").replace(/\/+$/, "")));
        written.push(path);
    }
    return written;
}

/** Serves SITE on 127.0.0.1:`port` until `stop()`. Only the listed pages; anything else is a 404. */
export function serveSite(port = SITE_PORT) {
    const server = createServer((req, res) => {
        const name = new URL(req.url ?? "/", "http://127.0.0.1").pathname.replace(/^\//, "") || "index.html";
        const body = Object.hasOwn(SITE, name) ? SITE[name] : null;
        if (body === null) {
            res.writeHead(404, { "content-type": "text/plain" });
            res.end("not found");
            return;
        }
        res.writeHead(200, { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" });
        res.end(body);
    });
    return new Promise((resolve, reject) => {
        server.once("error", reject);
        server.listen(port, "127.0.0.1", () => {
            // The capture has no teardown step: a listener that kept the process alive would stop a run from ever ending.
            server.unref();
            resolve({ port: server.address().port, stop: () => new Promise((done) => server.close(() => done())) });
        });
    });
}
