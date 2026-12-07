// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The data of the `feature-highlights` suite (shots.mjs): one shot per feature that agentmux.ai's home page shows, each in a
// workspace of its own with made-up work in it. The agents are the landing scenes' scripted agents (landing-scenes/agents.mjs),
// so what they do and say is the same as in the scenes; nothing here names a real person, host, account, repository or path.
//
// A feature is `{ id, shot, title, scenario, agents, open, maximize?, clicks?, theme?, drone? }`:
//   agents  the landing scenes' scripted agents that are started, in order (an agent's prompt and steps come from agents.mjs);
//   open    the panes opened beside them, each `{ key, view, open?, split?, widget?, ready? }` (`ready`: a selector found inside a widget's own pane, which tells it from the agent panes that are still mounting): a `view` srv's `pane.open` takes (editor,
//           term, ...) with a split against `of` (an agent's name or an earlier key), or a `widget` opened as a person opens it
//           (the widget bar, the menu, the palette);
//   maximize the key of a pane that is maximized for the shot (the whole window is that pane; the agents are still working behind it);
//   clicks  the labels of buttons of that pane, clicked in turn once it is open (a drawing is brought into view and enlarged: Atlas "Fit all" then "Zoom in"; Drone "Fit view");
//   theme   the label of the theme the window is set to for the shot (the logo menu's Theme list), and put back afterwards;
//   drone   a drone saved before the shot and opened in the Drone pane.

/** The theme a window has when nothing else is chosen: the first of the app's list (frontend/app/menu/base-menus.ts). */
export const DEFAULT_THEME_LABEL = "Anduril Bluechip";

/** The widgets these shots open that the landing scenes do not (label and icon as the app's widget list has them). */
export const FEATURE_WIDGETS = {
    atlas: { label: "Atlas", icon: "map" },
    drone: { label: "Drone", icon: "diagram-project" },
};

/** A drone of made-up work, saved for the Drone shot: it checks the night's test run, and says so only when something failed. */
export const MORNING_DRONE = {
    id: "acme-morning-check",
    name: "Night test check",
    description: "Every morning, an agent reads the night's test run and the team is told only when something failed.",
    graph: {
        nodes: [
            {
                id: "read",
                position: { x: 0, y: 120 },
                data: { kind: "agent", task: "Read last night's test run and list every test that failed, with the file it is in. Answer with the number of failures first.", agent_ref: { identityId: "", instanceName: "", memoryId: "", workingDirectory: "" } },
            },
            { id: "any", position: { x: 380, y: 120 }, data: { kind: "condition", expr: "{{read.output}} contains failed" } },
            { id: "tell", position: { x: 760, y: 20 }, data: { kind: "notify", title: "The night's tests failed", body: "{{read.output}}" } },
            { id: "quiet", position: { x: 760, y: 240 }, data: { kind: "notify", title: "The night's tests passed", body: "Nothing to look at." } },
        ],
        edges: [
            { id: "e1", source: "read", sourceHandle: "out", target: "any", targetHandle: "in" },
            { id: "e2", source: "any", sourceHandle: "true", target: "tell", targetHandle: "in" },
            { id: "e3", source: "any", sourceHandle: "false", target: "quiet", targetHandle: "in" },
        ],
    },
    viewport: { x: 40, y: 40, zoom: 0.9 },
};

const DEV_AGENTS = ["web-frontend", "totals-service", "endpoint-tests", "readme-writer"];
// The research scene's three agents, started beside the development ones so the map has a fleet in it.
const RESEARCH_AGENTS = ["sources-reader", "compare-writer", "bench-runner"];

export const FEATURES = [
    {
        id: "atlas",
        shot: "feature-atlas",
        title: "Atlas: every agent on a map",
        scenario: "Seven agents work at once, four on one feature of a small web shop and three comparing job queues; the Atlas pane, taking the whole window, draws them as cards on one map, each with what it is doing.",
        agents: [...DEV_AGENTS, ...RESEARCH_AGENTS],
        open: [{ key: "atlas", widget: "atlas", ready: '[data-testid="atlas"]' }],
        maximize: "atlas",
        clicks: ["Fit all", "Zoom in", "Zoom in", "Zoom in"],
    },
    {
        id: "drone",
        shot: "feature-drone",
        title: "Drone: work that runs without you",
        scenario: "A drone of four steps in the Drone pane, which takes the whole window: an agent reads the night's test run, a condition checks the answer, and a notice goes out on one branch or the other.",
        agents: DEV_AGENTS.slice(0, 2),
        open: [{ key: "drone", widget: "drone", ready: ".drone-pane" }],
        maximize: "drone",
        clicks: ["Fit view"],
        drone: MORNING_DRONE,
    },
    {
        id: "omarchy-tokyo-night",
        shot: "feature-omarchy-tokyo-night",
        title: "The Omarchy look: Tokyo Night",
        scenario: "The shop's feature in progress, in the Tokyo Night palette: two agents, the file they change and a terminal.",
        agents: DEV_AGENTS.slice(0, 2),
        theme: "Tokyo Night",
        open: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/src/components/Header.tsx" }, split: { of: "web-frontend", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "editor", dir: "down" }, run: "node tools/test-output.js" },
        ],
    },
    {
        id: "omarchy-rose-pine",
        shot: "feature-omarchy-rose-pine",
        title: "The Omarchy look: Rose Pine, a light palette",
        scenario: "The same workspace in Rose Pine, one of the light palettes.",
        agents: DEV_AGENTS.slice(0, 2),
        theme: "Rose Pine",
        open: [
            { key: "editor", view: "editor", open: { file: "{ROOT}/acme-web/src/components/Header.tsx" }, split: { of: "web-frontend", dir: "right" } },
            { key: "terminal", view: "term", open: { cwd: "{ROOT}/acme-web" }, split: { of: "editor", dir: "down" }, run: "node tools/test-output.js" },
        ],
    },
];

/** How many panes a feature's window shows: its agents and the panes it opens. */
export const featurePaneCount = (f) => f.agents.length + f.open.length;
