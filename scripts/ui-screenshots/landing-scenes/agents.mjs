// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The scripted agents of the landing's scenes (scenes.mjs). Every agent here is made up: a name for its job, a prompt, and a
// turn for fake-claude (fake-claude/cli.mjs) to play, so a scene shows several agents working at once with no account, model
// or network. `scenesScript()` merges every turn into one script; fake-claude plays the turn whose `match` the agent's prompt
// contains, so each agent's prompt carries its own phrase.
//
// A turn ends one of three ways, which is what a scene needs on screen:
//   working  its last text holds (`holdMs`): the agent is caught mid-reply, and Swarm lists it as working
//   done     it finishes: the agent is idle and its last line is a summary
//   asking   it stops on a question card (`ask`) and waits for the person
//
// Paths in a script say `{ROOT}`, replaced by the demo folder that holds the scene projects (acme-web, acme-orders,
// acme-ledger); the capture's own data never appears.

/** Long enough to outlast a capture: a held turn stays "working" until the scene's tab is closed. */
const HOLD = 600000;

const read = (path, body, firstLine = 1) => {
    const lines = body.split("\n");
    return {
        tool: "Read",
        input: { file_path: path },
        result: lines.map((l, i) => `${String(firstLine + i).padStart(6)}\t${l}`).join("\n") + "\n",
        extra: { type: "text", file: { filePath: path, numLines: lines.length, startLine: firstLine, totalLines: lines.length } },
    };
};

const bash = (command, description, output, runMs = 1500) => ({
    tool: "Bash",
    input: { command, description },
    runMs,
    result: output,
    extra: { stdout: output, stderr: "", interrupted: false },
});

const edit = (path, oldString, newString, patchLines) => ({
    tool: "Edit",
    input: { file_path: path, old_string: oldString, new_string: newString },
    result: `The file ${path} has been updated successfully.`,
    extra: {
        filePath: path,
        type: "update",
        structuredPatch: [{ oldStart: 1, oldLines: oldString.split("\n").length, newStart: 1, newLines: newString.split("\n").length, lines: patchLines }],
    },
});

const todos = (items) => ({
    tool: "TodoWrite",
    input: { todos: items.map(([content, status, activeForm]) => ({ content, status, activeForm })) },
    result: "Todos have been modified successfully.",
});

export const TEST_OUTPUT =
    "> acme-web@1.4.2 test\n> vitest --run\n\n RUN  v2.1.9 {ROOT}/acme-web\n\n ✓ tests/cart.test.ts (3 tests) 4ms\n\n Test Files  1 passed (1)\n      Tests  3 passed (3)\n   Duration  388ms";
export const AUDIT_OUTPUT =
    "# npm audit report\n\nlodash  <4.17.21\nSeverity: high\nPrototype pollution - https://example.test/advisory/1\nfix available via `npm audit fix`\n\nminimist  <1.2.6\nSeverity: critical\nPrototype pollution - https://example.test/advisory/2\n\n2 vulnerabilities (1 high, 1 critical)";

/** One agent: the scene it belongs to, the prompt the runner sends it, and the steps of its turn. */
export const AGENTS = [
    // ── Development: "a cart total in the header" (acme-web) ──────────────────────────────────────────
    {
        name: "web-frontend",
        scene: "development",
        prompt: "Can you show the cart total in the header too?",
        match: "cart total in the header",
        steps: [
            { thinking: "The header should show the cart total. I need to know where cart state lives before I touch it." },
            { tool: "Task", input: { description: "Find where cart state lives", prompt: "Find where the cart's items and prices are stored in acme-web, and how components read them.", subagent_type: "Explore" }, runMs: 2200, result: "Cart state is passed down as props from App.tsx; prices come from getProducts() in src/api/products.ts. There is no store yet." },
            read("{ROOT}/acme-web/src/components/Header.tsx", 'export function Header() {\n  return <header class="header">Acme</header>;\n}'),
            todos([
                ["Show the cart total next to the badge", "in_progress", "Showing the cart total next to the badge"],
                ["Format the total as dollars", "pending", "Formatting the total as dollars"],
                ["Check it in the browser", "pending", "Checking it in the browser"],
            ]),
            edit(
                "{ROOT}/acme-web/src/components/Header.tsx",
                'export function Header() {\n  return <header class="header">Acme</header>;\n}',
                'export function Header(props: { items: number; total: number }) {\n  return <header class="header">Acme <span class="cart-total">{props.items} items · ${props.total.toFixed(2)}</span></header>;\n}',
                ["-export function Header() {", "-  return <header class=\"header\">Acme</header>;", "+export function Header(props: { items: number; total: number }) {", "+  return <header class=\"header\">Acme <span class=\"cart-total\">{props.items} items · ${props.total.toFixed(2)}</span></header>;", " }"],
            ),
            { text: "The header now takes the item count and the total from App.tsx. Next I'll pass the total down and check how it", holdMs: HOLD },
        ],
    },
    {
        name: "totals-service",
        scene: "development",
        prompt: "Add a /cart/total endpoint that returns the total with tax.",
        match: "Add a /cart/total endpoint",
        steps: [
            { thinking: "A small route: sum the line items, apply the tax rate, round to cents." },
            read("{ROOT}/acme-web/src/api/products.ts", "export const TAX = 0.0825;\nexport function getProducts() {\n  return [{ id: 1, name: 'Mug', price: 14 }, { id: 2, name: 'Poster', price: 28 }];\n}"),
            edit(
                "{ROOT}/acme-web/src/api/cart.ts",
                "export function total(items: Item[]) {\n  return items.reduce((s, i) => s + i.price, 0);\n}",
                "export function total(items: Item[]) {\n  const sub = items.reduce((s, i) => s + i.price, 0);\n  return Math.round(sub * (1 + TAX) * 100) / 100;\n}",
                [" export function total(items: Item[]) {", "-  return items.reduce((s, i) => s + i.price, 0);", "+  const sub = items.reduce((s, i) => s + i.price, 0);", "+  return Math.round(sub * (1 + TAX) * 100) / 100;", " }"],
            ),
            bash("curl -s localhost:5173/cart/total?ids=1,2", "Call the endpoint", '{"subtotal":42,"tax":3.47,"total":45.47}', 900),
            { text: "The endpoint returns the subtotal, the tax and the total. I'm adding the rate to the response so the header can show", holdMs: HOLD },
        ],
    },
    {
        name: "endpoint-tests",
        scene: "development",
        prompt: "Write tests for the new /cart/total endpoint, including an empty cart.",
        match: "tests for the new /cart/total",
        steps: [
            read("{ROOT}/acme-web/tests/cart.test.ts", "import { total } from '../src/api/cart';\n\ntest('adds the prices', () => {\n  expect(total([{ price: 14 }, { price: 28 }])).toBe(45.47);\n});"),
            edit(
                "{ROOT}/acme-web/tests/cart.test.ts",
                "test('adds the prices', () => {",
                "test('an empty cart totals zero', () => {\n  expect(total([])).toBe(0);\n});\n\ntest('adds the prices', () => {",
                ["+test('an empty cart totals zero', () => {", "+  expect(total([])).toBe(0);", "+});", "+", " test('adds the prices', () => {"],
            ),
            bash("npm test -- --run", "Run the test suite", TEST_OUTPUT, 1800),
            { text: "Three tests pass: the two prices, the empty cart, and the tax rounding. I'll add one for a cart with a single item next.", holdMs: HOLD },
        ],
    },
    {
        name: "readme-writer",
        scene: "development",
        prompt: "Update the README with the new cart total endpoint.",
        match: "README with the new cart total",
        steps: [
            read("{ROOT}/acme-web/README.md", "# acme-web\n\nA small demo shop.\n\n## API\n\n- GET /products"),
            edit("{ROOT}/acme-web/README.md", "- GET /products", "- GET /products\n- GET /cart/total?ids=1,2  returns the subtotal, the tax and the total", ["-- GET /products", "+- GET /products", "+- GET /cart/total?ids=1,2  returns the subtotal, the tax and the total"]),
            { text: "Done: the README lists the new endpoint and what it returns." },
        ],
    },

    // ── Research: "which job queue should the shop use?" (acme-orders) ───────────────────────────────
    {
        name: "sources-reader",
        scene: "research",
        prompt: "Read the three queue docs and list what each one guarantees about retries.",
        match: "three queue docs",
        steps: [
            { thinking: "Three documents on the local docs site. I'll read each and note retries, ordering and delivery guarantees." },
            bash("curl -s http://127.0.0.1:4710/queue-a.html | sed 's/<[^>]*>//g' | head -12", "Read the first queue's docs", "Queue A: delivery guarantees\nAt-least-once delivery. A failed job is retried 5 times with exponential backoff.\nJobs in one group run in order; groups run in parallel.", 900),
            bash("curl -s http://127.0.0.1:4710/queue-b.html | sed 's/<[^>]*>//g' | head -12", "Read the second queue's docs", "Queue B: reliability\nExactly-once within a transaction; retries are configured per job, 3 by default.\nNo ordering across jobs.", 900),
            bash("curl -s http://127.0.0.1:4710/queue-c.html | sed 's/<[^>]*>//g' | head -12", "Read the third queue's docs", "Queue C: retries\nUnlimited retries with a dead-letter list after 10 failures.\nPriority lanes; strict order inside a lane.", 900),
            { text: "All three retry. A retries 5 times, B 3 by default, C up to 10 before a dead-letter list. Only B can promise exactly-once, and only inside a transaction. I'm writing these into the table for the", holdMs: HOLD },
        ],
    },
    {
        name: "compare-writer",
        scene: "research",
        prompt: "Fill in the comparison table in notes.md from what sources-reader found.",
        match: "comparison table in notes.md",
        steps: [
            read("{ROOT}/acme-orders/notes.md", "# Queue comparison\n\n| | Retries | Ordering | Delivery |\n|---|---|---|---|\n| Queue A | | | |\n| Queue B | | | |\n| Queue C | | | |"),
            edit(
                "{ROOT}/acme-orders/notes.md",
                "| Queue A | | | |\n| Queue B | | | |\n| Queue C | | | |",
                "| Queue A | 5, exponential backoff | per group | at-least-once |\n| Queue B | 3 by default, per job | none | exactly-once in a transaction |\n| Queue C | up to 10, then dead-letter | strict in a lane | at-least-once |",
                ["-| Queue A | | | |", "-| Queue B | | | |", "-| Queue C | | | |", "+| Queue A | 5, exponential backoff | per group | at-least-once |", "+| Queue B | 3 by default, per job | none | exactly-once in a transaction |", "+| Queue C | up to 10, then dead-letter | strict in a lane | at-least-once |"],
            ),
            { text: "The table is filled in. Order matters for the shop's refunds, which points at A or C. I'm adding a short recommendation under the table, pending the benchmark numbers from", holdMs: HOLD },
        ],
    },
    {
        name: "bench-runner",
        scene: "research",
        prompt: "Run the queue benchmark and report jobs per second for each.",
        match: "queue benchmark",
        steps: [
            bash("node bench/run.js --jobs 20000", "Run the benchmark", "queue-a   20000 jobs  4.1 s   4878 jobs/s\nqueue-b   20000 jobs  6.3 s   3175 jobs/s\nqueue-c   20000 jobs  3.2 s   6250 jobs/s", 2600),
            { text: "Queue C is fastest at 6,250 jobs per second, A next at 4,878, B slowest at 3,175 (it pays for its transaction). One more run with 50,000 jobs to see whether the order holds.", holdMs: HOLD },
        ],
    },

    // ── Security: "audit before the launch" (acme-web) ───────────────────────────────────────────────
    {
        name: "dep-auditor",
        scene: "security",
        prompt: "Run the dependency audit and list anything high or critical.",
        match: "dependency audit",
        steps: [
            bash("npm audit --omit=dev", "Audit the dependencies", AUDIT_OUTPUT, 2400),
            { text: "Two findings: lodash (high) and minimist (critical), both with a fix. I've added them to the board and I'm checking whether either is reachable from the", holdMs: HOLD },
        ],
    },
    {
        name: "authz-reviewer",
        scene: "security",
        prompt: "Review the login and permission checks for anything a signed-out user could reach.",
        match: "login and permission checks",
        steps: [
            { thinking: "Start with the route table: which routes skip the session check?" },
            read("{ROOT}/acme-web/src/api/routes.ts", "app.get('/products', list);\napp.get('/cart/total', total);\napp.get('/orders/:id', requireSession, order);\napp.get('/admin/export', exportAll);"),
            { text: "`/admin/export` has no `requireSession`: a signed-out user can reach it. That is finding 2. The other routes check the session. I'm confirming it with a request and then", holdMs: HOLD },
        ],
    },
    {
        name: "fix-writer",
        scene: "security",
        prompt: "Fix finding 3, the API key committed in the config, and ask me before you rotate anything.",
        match: "API key committed in the config",
        steps: [
            read("{ROOT}/acme-web/config/app.json", '{\n  "name": "acme-web",\n  "payments": { "apiKey": "demo-key-0000" }\n}'),
            { text: "The key is in the config file and in history. I can move it to an environment variable now, but rotating it changes what the live shop uses, so that is your call." },
            {
                ask: {
                    questions: [
                        {
                            question: "How should the leaked payments key be handled?",
                            header: "Rotation",
                            multiSelect: false,
                            options: [
                                { label: "Rotate it now (Recommended)", description: "Issue a new key, update the environment, and revoke the old one." },
                                { label: "Revoke it and leave the shop on test mode", description: "Safe, but checkout stops until a new key is set." },
                                { label: "Only move it out of the config", description: "Leaves the old key valid." },
                            ],
                        },
                    ],
                },
            },
            { text: "Thanks. I'll rotate it and move the new one into the environment." },
        ],
    },

    // ── Migration: "database 13 to 16 in four slices" (acme-ledger) ──────────────────────────────────
    {
        name: "schema-migrator",
        scene: "migration",
        prompt: "Write the migration for the ledger tables, version 13 to 16, and dry-run it.",
        match: "migration for the ledger tables",
        steps: [
            read("{ROOT}/acme-ledger/migrations/0001_ledger.sql", "-- 13 → 16\nALTER TABLE entries ADD COLUMN currency text NOT NULL DEFAULT 'USD';\nCREATE INDEX entries_account ON entries (account_id, posted_at);"),
            bash("node tools/migrate.js --dry-run", "Dry-run the migration", "plan: 2 statements, 3 tables\nentries      1,204,118 rows   ALTER ok   0.8 s\naccounts        18,402 rows   no change\nbalances        18,402 rows   index ok   0.2 s\ndry run complete: nothing was changed", 2200),
            { text: "The dry run touches two statements and changes nothing. The index build on entries is the long part. I'm timing it on the full copy and", holdMs: HOLD },
        ],
    },
    {
        name: "data-checker",
        scene: "migration",
        prompt: "Compare row counts for every ledger table before and after the dry run.",
        match: "row counts for every ledger table",
        steps: [
            bash("node tools/counts.js --compare", "Compare the row counts", "table       before      after       match\nentries     1,204,118   1,204,118   yes\naccounts       18,402      18,402   yes\nbalances       18,402      18,402   yes\nall 3 tables match", 1600),
            { text: "All three tables match. I'm checksumming the amount columns too, in case a row changed without the count moving.", holdMs: HOLD },
        ],
    },
    {
        name: "rollout-planner",
        scene: "migration",
        prompt: "Write the cutover steps for the move to version 16.",
        match: "cutover steps",
        steps: [
            read("{ROOT}/acme-ledger/CUTOVER.md", "# Cutover\n\n1. Freeze writes\n2. Take a snapshot\n3. Run the migration\n4. Check counts\n5. Reopen writes"),
            edit("{ROOT}/acme-ledger/CUTOVER.md", "3. Run the migration", "3. Run the migration (about 14 minutes on the full copy)", ["-3. Run the migration", "+3. Run the migration (about 14 minutes on the full copy)"]),
            { text: "The steps are written and timed against the dry run. The window needs about 25 minutes with the snapshot and the checks.", holdMs: HOLD },
        ],
    },
    {
        name: "rollback-tester",
        scene: "migration",
        prompt: "Rehearse the rollback on a copy and report how long it takes.",
        match: "rollback on a copy",
        steps: [
            bash("node tools/rollback.js --copy ledger_rehearsal", "Rehearse the rollback", "restoring snapshot ledger-2026-12-05 ...\nentries      1,204,118 rows   restored   9.4 s\naccounts        18,402 rows   restored   0.3 s\nbalances        18,402 rows   restored   0.2 s\nrollback complete in 10.1 s", 2400),
            { text: "The rollback takes about ten seconds on the copy. Done: it is safe to say the way back works.", },
        ],
    },
];

/** The agents of one scene, in the order the scene starts them. */
export const agentsOf = (scene) => AGENTS.filter((a) => a.scene === scene);

const withRoot = (value, root) => JSON.parse(JSON.stringify(value).replaceAll("{ROOT}", root));

/** The merged fake-claude script for every scene agent, with `{ROOT}` replaced by the demo folder that holds the projects. */
export function scenesScript(root) {
    return {
        model: "claude-sonnet-5-5",
        account: "dev@acme.example",
        msPerChunk: 25,
        turns: AGENTS.map((a) => withRoot({ match: a.match, steps: a.steps }, root.replace(/\/+$/, ""))),
    };
}
