// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The four whole-workspace scenes for agentmux.ai, one per mode of work: what the made-up project is, which agents work in
// it (agents.mjs), which panes are open beside them and how they sit, and the Kanban cards that go with it. Everything is
// invented (acme-*, `.example`, localhost); nothing here names a real person, host, account, repository or task.
//
// A scene is captured once, as a whole window; the landing's manifest then crops the details it needs out of that one
// capture (publish-landing.mjs `crop`), so a section's close-up always shows the same moment, in the same chrome, as the
// scene. Which slot of the site uses which scene or crop is decided in the site's own manifest, not here.
//
// Layout notes. Panes other than agents open with `pane.open` and a split against another pane (`split: { of, dir }`);
// agent panes come from the picker, as a person starts them, and sit where the layout puts them. `layout` is the picture
// a capture should end up with (read left to right, top to bottom): the runner checks that the panes exist and are
// visible, not their exact place, and the capture is looked at before it is published.

/** The localhost port the scenes' demo pages are served on (site.mjs). One fixed port keeps it out of every frame's URL bar noise. */
export const SITE_PORT = 4710;

/** The browser's address for a page of the demo site. */
export const siteUrl = (page) => `http://127.0.0.1:${SITE_PORT}/${page}`;

export const SCENES = [
    {
        id: "development",
        shot: "landing-scene-development",
        title: "Development: a cart total in the header",
        project: "acme-web",
        scenario:
            "Four agents work in parallel on one feature of a small web shop: the front end adds the total to the header, the checkout service adds the endpoint, the test agent covers it and the docs agent writes it down. The window is what a developer would have open: two agents mid-turn, the file they are changing, the test run, the shop in a browser, and Swarm listing all four.",
        agents: ["web-frontend", "totals-service", "endpoint-tests", "readme-writer"],
        panes: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/src/components/Header.tsx" }, split: { of: "agents", dir: "right" } },
            { key: "browser", view: "browser", open: { url: siteUrl("shop.html") }, split: { of: "editor", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "editor", dir: "down" }, run: "npm test -- --run" },
            { key: "swarm", view: "swarm", split: { of: "browser", dir: "down" } },
            { key: "sysinfo", view: "sysinfo", split: { of: "swarm", dir: "right" } },
        ],
        layout: ["web-frontend | totals-service | editor | browser", "swarm | terminal | sysinfo"],
        kanban: [],
    },
    {
        id: "research",
        shot: "landing-scene-research",
        title: "Research: which job queue should the shop use?",
        project: "acme-orders",
        scenario:
            "Three agents compare three open-source job queues for a shop's order processing: one reads each queue's documentation, one fills in the comparison table in the team's notes, one benchmarks them. Two documentation pages are open in browser panes, the notes in the editor, the benchmark in a terminal; Memory holds the note the agents read again after a restart, and the picker the agents were started from.",
        agents: ["sources-reader", "compare-writer", "bench-runner"],
        panes: [
            { key: "browser-a", view: "browser", open: { url: siteUrl("queue-a.html") }, split: { of: "agents", dir: "right" } },
            { key: "browser-b", view: "browser", open: { url: siteUrl("queue-b.html") }, split: { of: "browser-a", dir: "right" } },
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-orders/notes.md" }, split: { of: "browser-b", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-orders" }, split: { of: "editor", dir: "down" }, run: "node bench/run.js --jobs 20000" },
            { key: "memory", view: "memory", split: { of: "browser-a", dir: "down" } },
        ],
        layout: ["picker | browser A | browser B | editor", "sources-reader | compare-writer | memory | terminal"],
        kanban: [],
    },
    {
        id: "security",
        shot: "landing-scene-security",
        title: "Security: an audit before the launch",
        project: "acme-web",
        scenario:
            "Three agents audit the shop before it launches: one runs the dependency audit, one reviews who can reach what, one prepares the fix for a key committed in the config and stops to ask whether to rotate it. The board of findings is the middle of the window, with the agent's question under it; the Audit log shows what the agents did, Connectors the read-only accounts they used, and a patch is open in the editor.",
        agents: ["dep-auditor", "authz-reviewer", "fix-writer"],
        panes: [
            { key: "kanban", view: "kanban", split: { of: "agents", dir: "right" } },
            { key: "audit", view: "audit", split: { of: "kanban", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "kanban", dir: "down" }, run: "npm audit --omit=dev" },
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/fix-key.patch" }, split: { of: "terminal", dir: "right" } },
            { key: "connectors", view: "connectors", split: { of: "audit", dir: "down" } },
        ],
        layout: ["kanban (findings) | authz-reviewer | audit", "fix-writer (asks) | terminal | editor (patch) | connectors"],
        kanban: [
            { title: "Committed API key in config/app.json", severity: "high", state: "fixing", agent: "fix-writer" },
            { title: "/admin/export has no session check", severity: "high", state: "open", agent: "authz-reviewer" },
            { title: "lodash < 4.17.21 (prototype pollution)", severity: "high", state: "open", agent: "dep-auditor" },
            { title: "minimist < 1.2.6 (prototype pollution)", severity: "critical", state: "open", agent: "dep-auditor" },
            { title: "Session cookie missing SameSite", severity: "medium", state: "open", agent: "authz-reviewer" },
            { title: "Error pages show the stack trace", severity: "low", state: "open", agent: "authz-reviewer" },
        ],
    },
    {
        id: "migration",
        shot: "landing-scene-migration",
        title: "Migration: the ledger database, 13 to 16, in four slices",
        project: "acme-ledger",
        scenario:
            "Four agents each own a slice of moving a ledger database to a new major version, in parallel: the migration and its dry run, the row-count comparison, the cutover plan and the rollback rehearsal. A two-by-two of agent panes at different stages, the migration in the editor, the dry run in a terminal, the slices on a board, and Swarm and Tower showing the load of that many agents.",
        agents: ["schema-migrator", "data-checker", "rollout-planner", "rollback-tester"],
        panes: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-ledger/migrations/0001_ledger.sql" }, split: { of: "agents", dir: "right" } },
            { key: "kanban", view: "kanban", split: { of: "editor", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-ledger" }, split: { of: "editor", dir: "down" }, run: "node tools/counts.js --compare" },
            { key: "swarm", view: "swarm", split: { of: "kanban", dir: "down" } },
            { key: "tower", view: "tower", split: { of: "swarm", dir: "right" } },
        ],
        layout: ["schema-migrator | data-checker | editor | kanban", "rollout-planner | rollback-tester | terminal | swarm + tower"],
        kanban: [
            { title: "Slice 1: write and dry-run the migration", state: "progress", agent: "schema-migrator" },
            { title: "Slice 2: compare row counts before and after", state: "progress", agent: "data-checker" },
            { title: "Slice 3: write the cutover steps", state: "progress", agent: "rollout-planner" },
            { title: "Slice 4: rehearse the rollback", state: "open", agent: "rollback-tester" },
        ],
    },
];

export const sceneById = (id) => SCENES.find((s) => s.id === id);

/** Pane arguments with `{ROOT}` replaced by the demo folder that holds the projects. */
export function withRoot(value, root) {
    return JSON.parse(JSON.stringify(value).replaceAll("{ROOT}", root.replace(/\/+$/, "")));
}
