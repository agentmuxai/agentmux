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
// How panes get there. A new window tab starts with the default layout: the agent picker, the CPU graph (sysinfo) and Swarm.
// A scene says which of the last two it `keep`s (the runner closes the other). Agent panes come from a picker, as a person
// starts them; the first agent takes the tab's own picker, which becomes its pane, so each further agent is started from a new
// picker, and `picker: true` leaves one picker open at the end. Of the panes in `panes`, those whose view srv's `pane.open` accepts (PANE_OPEN_VIEWS) open with it and a split
// against another pane (`split: { of, dir }`); the rest are widgets (WIDGETS) and open as a person opens them, from the
// widget bar or the palette, where the layout puts them. `layout` is the picture a capture should end up with; the runner
// checks that every pane exists and is visible, not its exact place, and the capture is looked at before it is published.

/** The localhost port the scenes' demo pages are served on (site.mjs). */
export const SITE_PORT = 4710;

/** The browser's address for a page of the demo site. */
export const siteUrl = (page) => `http://127.0.0.1:${SITE_PORT}/${page}`;

/** The views srv's `pane.open` accepts. Any other view is refused with INVALID_VIEW. */
export const PANE_OPEN_VIEWS = new Set(["editor", "term", "browser", "sysinfo", "help", "media", "files", "tower"]);

/** The widgets a scene opens the way a person does (label and icon from the app's widget list). */
export const WIDGETS = {
    kanban: { label: "Kanban", icon: "table-columns" },
    audit: { label: "Audit", icon: "list-check" },
    connectors: { label: "Connectors", icon: "plug" },
    // A new agent picker: the tab's own picker becomes the first agent's pane when that agent is created, so each further agent
    // is made from a picker opened the same way, and a scene that shows a picker opens one last.
    picker: { label: "Agent", icon: "wand-magic-sparkles" },
};

/** What a new window tab starts with besides the picker, and the title each of those panes carries. */
export const DEFAULT_PANES = { sysinfo: "CPU", swarm: "Swarm" };

export const SCENES = [
    {
        id: "development",
        shot: "landing-scene-development",
        title: "Development: a cart total in the header",
        project: "acme-web",
        scenario:
            "Four agents work in parallel on one feature of a small web shop: the front end adds the total to the header, the checkout service adds the endpoint, the test agent covers it and the docs agent writes it down. The window is what a developer would have open: two agents mid-turn, the file they are changing, the test run, the shop in a browser, and Swarm listing all four.",
        agents: ["web-frontend", "totals-service", "endpoint-tests", "readme-writer"],
        keep: ["swarm"],
        panes: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/src/components/Header.tsx" }, split: { of: "agents", dir: "right" } },
            // A browser pane's page is a native view that a screenshot of the app does not include; the runner captures the page's own
            // target and lays it over the pane (shots.mjs, compositeBrowserPanes).
            { key: "browser", view: "browser", open: { url: siteUrl("shop.html") }, split: { of: "editor", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "editor", dir: "down" }, run: "node tools/test-output.js" },
        ],
        layout: ["web-frontend | totals-service | editor | browser", "endpoint-tests | readme-writer | terminal | swarm"],
        kanban: [],
    },
    {
        id: "research",
        shot: "landing-scene-research",
        title: "Research: which job queue should the shop use?",
        project: "acme-orders",
        scenario:
            "Three agents compare three open-source job queues for a shop's order processing: one reads each queue's documentation, one fills in the comparison table in the team's notes, one benchmarks them. One documentation page is open in a browser, another and the notes in editor panes; the docs folder is open in Files, and the picker is the one the agents were started from.",
        agents: ["sources-reader", "compare-writer", "bench-runner"],
        keep: [],
        picker: true,
        panes: [
            // One documentation page in a browser and one as Markdown in an editor (a browser pane's page is laid over the pane by the
            // runner, shots.mjs compositeBrowserPanes).
            { key: "browser-a", view: "browser", open: { url: siteUrl("queue-a.html") }, split: { of: "agents", dir: "right" } },
            { key: "doc-b", view: "editor", open: { file: "{ROOT}/acme-orders/docs/queue-b.md" }, split: { of: "browser-a", dir: "right" } },
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-orders/notes.md" }, split: { of: "doc-b", dir: "right" } },
            { key: "files", view: "files", open: { cwd: "{ROOT}/acme-orders/docs" }, split: { of: "bench-runner", dir: "right" } },
        ],
        layout: ["picker | browser (queue A docs) | doc B | notes", "sources-reader | compare-writer | bench-runner | files"],
        kanban: [],
    },
    {
        id: "security",
        shot: "landing-scene-security",
        title: "Security: an audit before the launch",
        project: "acme-web",
        scenario:
            "Three agents audit the shop before it launches: one runs the dependency audit, one reviews who can reach what, one prepares the fix for a key committed in the config and stops to ask whether to rotate it. The board of findings is the middle of the window, with the agent's question beside it; the Audit log shows what the agents did, Connectors the read-only accounts they used, and a patch is open in the editor.",
        agents: ["dep-auditor", "authz-reviewer", "fix-writer"],
        keep: [],
        panes: [
            // The terminal sits under the agent that runs the audit and the patch under the agent that writes it, each in a whole column
            // (the two used to share one column, which left each too narrow for a line of the patch).
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "agents", dir: "down" }, run: "node tools/audit-output.js" },
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/fix-key.patch" }, split: { of: "fix-writer", dir: "down" } },
            { key: "kanban", view: "kanban" },
            { key: "audit", view: "audit" },
            { key: "connectors", view: "connectors" },
        ],
        layout: ["dep-auditor | authz-reviewer | fix-writer (asks) | kanban (findings) | audit", "terminal (under dep-auditor) | editor (patch, under fix-writer) | connectors"],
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
            "Four agents each own a slice of moving a ledger database to a new major version, in parallel: the migration and its dry run, the row-count comparison, the cutover plan and the rollback rehearsal. A two-by-two of agent panes at different stages, the migration in the editor, the slices on a board, and Swarm and the migrations folder in Files beside them.",
        agents: ["schema-migrator", "data-checker", "rollout-planner", "rollback-tester"],
        keep: ["swarm"],
        panes: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-ledger/migrations/0001_ledger.sql" }, split: { of: "agents", dir: "right" } },
            { key: "files", view: "files", open: { cwd: "{ROOT}/acme-ledger/migrations" }, split: { of: "editor", dir: "right" } },
            { key: "kanban", view: "kanban" },
        ],
        layout: ["schema-migrator | data-checker | editor | kanban", "rollout-planner | rollback-tester | files | swarm"],
        kanban: [
            { title: "Slice 1: write and dry-run the migration", state: "progress", agent: "schema-migrator" },
            { title: "Slice 2: compare row counts before and after", state: "progress", agent: "data-checker" },
            { title: "Slice 3: write the cutover steps", state: "progress", agent: "rollout-planner" },
            // Waits for slice 1 (`after` is the index of an earlier card): the board shows a card that starts after another.
            { title: "Slice 4: rehearse the rollback", state: "open", agent: "rollback-tester", after: 0 },
        ],
    },
];

export const sceneById = (id) => SCENES.find((s) => s.id === id);

/** How many panes a scene shows: its agents, the default panes it keeps, the picker it leaves open, and the panes it opens. */
export const paneCount = (scene) => scene.agents.length + scene.keep.length + (scene.picker ? 1 : 0) + scene.panes.length;

/** Pane arguments with `{ROOT}` replaced by the demo folder that holds the projects. */
export function withRoot(value, root) {
    return JSON.parse(JSON.stringify(value).replaceAll("{ROOT}", root.replace(/\/+$/, "")));
}
