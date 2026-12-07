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
//   prompts   every agent has been given its prompt, so all of them work at once
//   waitMs    how long to let the scripted agents run before the capture (their scripts finish their tool calls and edits)
//
// Everything is invented (acme-*, `.example`, localhost), as in the scenes; nothing here names a real person, host, account,
// repository or task.

export const TUTORIALS = [
    {
        id: "research-fan-out",
        scene: "research",
        title: "Research: split one question between agents that work at once",
        // The scene's Swarm is kept: the steps are read from it. The scene's own panes (two browsers on the demo docs, the notes file,
        // Memory) are the workspace the research happens in.
        keep: ["swarm"],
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
            { id: "step-4-merged", title: "The pieces back: the table in notes.md is filled in", cards: true, prompts: true, waitMs: 40000 },
        ],
    },
];

export const tutorialById = (id) => TUTORIALS.find((t) => t.id === id);

/** The shot id of one frame of one tutorial: `tutorial-<tutorial>-<frame>`. */
export const frameShotId = (tutorial, frame) => `tutorial-${tutorial.id}-${frame.id}`;
