// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pattern tutorials' frames (agentmux.ai/blog, series "patterns"): for each tutorial, the scene it is set in (landing-scenes/
// scenes.mjs, so a tutorial shows the same made-up workspace as the site) and one frame per step, each frame being the state the
// step ends in. A scene is captured once, as the finished window; a tutorial step needs the window as it stands at that step,
// so each frame here is its own capture that brings the scene up to that point: the agents are started, and the cards, the
// prompts and the waiting are added as the steps reach them.
//
// A frame says what is true by then:
//   cards     the Kanban pane is open with the tutorial's cards on it (made through the app's own `kanban.act`)
//   prompts   the agents given their prompts: `true` for every agent of the scene, or a list of agent names, so the others stay idle
//             (a card that waits on another has an agent that is not prompted until its card's turn)
//   waitMs    how long to let the scripted agents run before the capture (their scripts finish their tool calls and edits)
//   files     files of the demo projects changed before the panes open, for what a scripted agent shows but cannot do: its Edit
//             is a picture of an edit (fake-claude writes nothing), so a frame that must show the edited file writes the result
//             itself. Each is `{ file, from, to }` under the demo folder; the original is put back afterwards.
//
// Everything is invented (acme-*, `.example`, localhost), as in the scenes; nothing here names a real person, host, account,
// repository or task.

// Tutorial-level fields besides the cards and frames:
//   keep        the default panes of a new tab that the tutorial keeps (the CPU graph and Swarm are the others, closed)
//   without     panes of the scene that the tutorial does not show: Memory and Tower list this machine's own figures and a page of the
//               app's own startup notes, which a step-by-step picture has no use for; the scene's board is opened by the frames that need it
//   boardShare  the share of its column the board is given when it opens (a card is tall in a pane that narrow)

export const TUTORIALS = [
    {
        id: "research-fan-out",
        scene: "research",
        title: "Research: split one question between agents that work at once",
        // The scene's Swarm is kept: the steps are read from it. The scene's own panes (two browsers on the demo docs, the notes file,
        // Memory) are the workspace the research happens in.
        keep: ["swarm"],
        without: ["memory"],
        boardShare: 0.68,
        // One card per agent, aimed at it: what each is to bring back. The board in the last frame is the tutorial's audit trail.
        cards: [
            { title: "Read the three queue docs and list what each guarantees about retries", state: "open", agent: "sources-reader" },
            { title: "Fill in the comparison table in notes.md from the findings", state: "open", agent: "compare-writer" },
            { title: "Run the queue benchmark and report jobs per second for each", state: "open", agent: "bench-runner" },
        ],
        frames: [
            { id: "step-1-agents", title: "Three agents, each with its own pane, and Swarm beside them", cards: false, prompts: false, waitMs: 0 },
            { id: "step-2-cards", title: "One card per piece of the question on the Kanban", cards: true, prompts: false, waitMs: 0 },
            { id: "step-3-working", title: "All three working at once, seen in Swarm", cards: true, prompts: true, waitMs: 6000 },
            {
                id: "step-4-merged",
                title: "The pieces back: the table in notes.md is filled in",
                cards: true,
                prompts: true,
                waitMs: 30000,
                // The same rows compare-writer's scripted Edit shows (landing-scenes/agents.mjs).
                files: [
                    {
                        file: "acme-orders/notes.md",
                        from: "| Queue A | | | |\n| Queue B | | | |\n| Queue C | | | |",
                        to: "| Queue A | 5, exponential backoff | per group | at-least-once |\n| Queue B | 3 by default, per job | none | exactly-once in a transaction |\n| Queue C | up to 10, then dead-letter | strict in a lane | at-least-once |",
                    },
                ],
            },
        ],
    },
    {
        id: "builder-and-reviewer",
        scene: "development",
        title: "Development: one agent builds, another checks it afterwards",
        keep: ["swarm"],
        boardShare: 0.6,
        // Two of the scene's four agents are the pattern: totals-service builds the endpoint and endpoint-tests checks it. The checker's card
        // starts after the builder's (`after` is the index of an earlier card), so the board shows that it waits.
        cards: [
            { title: "Add the cart total endpoint, with tax", state: "open", agent: "totals-service" },
            { title: "Check the endpoint with tests, including an empty cart", state: "open", agent: "endpoint-tests", after: 0 },
        ],
        frames: [
            { id: "step-1-agents", title: "The builder and the checker, each with its own pane", cards: false, prompts: false, waitMs: 0 },
            { id: "step-2-cards", title: "The checker's card waits on the builder's", cards: true, prompts: false, waitMs: 0 },
            { id: "step-3-builder", title: "The builder works; the checker still waits", cards: true, prompts: ["totals-service"], waitMs: 6000 },
            { id: "step-4-checker", title: "The change handed over: the checker works on it", cards: true, prompts: ["totals-service", "endpoint-tests"], waitMs: 12000 },
        ],
    },
    {
        id: "migration-in-cards",
        scene: "migration",
        title: "Migration: four slices, one of which must wait",
        keep: ["swarm"],
        // The scene's own board pane is opened by the frames that show cards, not up front.
        without: ["kanban", "tower"],
        boardShare: 0.82,
        cards: [
            { title: "Slice 1: write and dry-run the migration", state: "open", agent: "schema-migrator" },
            { title: "Slice 2: compare row counts before and after", state: "open", agent: "data-checker" },
            { title: "Slice 3: write the cutover steps", state: "open", agent: "rollout-planner" },
            // Waits for slice 1: the rollback can only be rehearsed once there is a migration to roll back.
            { title: "Slice 4: rehearse the rollback", state: "open", agent: "rollback-tester", after: 0 },
        ],
        frames: [
            { id: "step-1-agents", title: "Four agents, one per slice", cards: false, prompts: false, waitMs: 0 },
            { id: "step-2-cards", title: "The four slices on the board, the fourth waiting on the first", cards: true, prompts: false, waitMs: 0 },
            { id: "step-3-working", title: "The three slices that can start are working", cards: true, prompts: ["schema-migrator", "data-checker", "rollout-planner"], waitMs: 8000 },
        ],
    },
];

/** The agents a frame has prompted: every agent of the scene for `prompts: true`, the named ones for a list, none otherwise. */
export const promptedAgents = (frame, sceneAgents) => (frame.prompts === true ? sceneAgents : Array.isArray(frame.prompts) ? frame.prompts : []);

export const tutorialById = (id) => TUTORIALS.find((t) => t.id === id);

/** The shot id of one frame of one tutorial: `tutorial-<tutorial>-<frame>`. */
export const frameShotId = (tutorial, frame) => `tutorial-${tutorial.id}-${frame.id}`;
