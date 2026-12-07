// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The `tutorial-steps` suite: the pictures of the pattern tutorials on agentmux.ai/blog, one shot per step (tutorials.mjs). It
// runs on the same instance, demo folder, scripted agents and demo site as `landing-scenes` (that suite's setup is used as it
// is) and brings a scene up to each step in turn, so a step's picture shows the workspace as it stands at that step.
//
//   AGENTMUX_HOME_OVERRIDE=<capture home> DEMO_DIR=<demo folder>/acme-web LANDING_CHROME_ZOOM=0.85 \
//     node scripts/ui-screenshots/capture.mjs --suite tutorial-steps --port N [--only tutorial-research-fan-out-step-2-cards]
//
// Each frame is its own capture (a tab of its own, closed afterwards), so a frame never depends on the one before it; the cost
// is that an earlier step's work is done again for a later frame. Look at every frame before it is published, as for any shot.

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { PICKER_AGENTS, createAgent, deleteAgent, send, waitFor } from "../agent-shots.mjs";
import { closeTab, openNewTab, VISIBLE_BLOCK_IDS } from "../widget-shots.mjs";
import { demoPathProblem } from "../demo-env.mjs";
import { agentsOf } from "../landing-scenes/agents.mjs";
import { DEFAULT_PANES, PANE_OPEN_VIEWS, sceneById, withRoot } from "../landing-scenes/scenes.mjs";
import {
    SCENE_TERM_FONT_SIZE,
    SCENE_VIEWPORT,
    closePane,
    compositeBrowserPanes,
    dropBoard,
    openPane,
    openWidgetPane,
    seedBoard,
    sendLine,
    sendRaw,
} from "../landing-scenes/shots.mjs";
import { TUTORIALS, frameShotId, promptedAgents } from "./tutorials.mjs";

export { setup } from "../landing-scenes/shots.mjs";

const DEMO = process.env.DEMO_DIR || "D:/demo/acme-web";
const ROOT = DEMO.replace(/[\\/]+$/, "").replace(/\\/g, "/").replace(/\/[^/]+$/, "");
const BLOCK_ID = /data-blockid="([^"]+)"/;
const blockOf = (paneSelector) => BLOCK_ID.exec(paneSelector)?.[1];

/** The block id of the default pane whose header starts with `title`, or null (same lookup as the scenes'). */
const defaultPaneBlock = (title) => `(() => {
    for (const p of document.querySelectorAll(".pane-stack")) {
        const r = p.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const h = p.querySelector(".block-frame-default-header");
        if (h && h.innerText.trim().startsWith(${JSON.stringify(title)})) return p.querySelector("[data-blockid]")?.getAttribute("data-blockid") ?? null;
    }
    return null;
})()`;

/** One frame of one tutorial as a shot: the scene's tab and panes, then whatever this step has added to it. */
function frameShot(tutorial, frame) {
    const scene = sceneById(tutorial.scene);
    if (!scene) throw new Error(`${tutorial.id}: no scene "${tutorial.scene}"`);
    // The scene's panes this tutorial shows: a pane it opens only at the step that needs it (the board) is left out here.
    const scenePanes = scene.panes.filter((p) => !(tutorial.without ?? []).includes(p.key));
    const prompted = promptedAgents(frame, scene.agents);
    const tab = { tabId: null };
    let seeded = [];
    const changed = [];
    const blocks = {};
    return {
        id: frameShotId(tutorial, frame),
        title: `${tutorial.title}: ${frame.title}`,
        description: `Frame "${frame.id}" of the tutorial "${tutorial.id}", set in the "${scene.id}" scene (${scene.project}).`,
        retries: 1,
        settleMs: 4000,
        containsWorkspaceData: "review",
        prep: async (session) => {
            const problem = demoPathProblem(DEMO);
            if (problem) throw new Error(`DEMO_DIR: ${problem}`);
            await session.setViewport(SCENE_VIEWPORT);
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": false, "notify:waiting:toast": false })`);
            await session.pressKey("Escape");
            // The agents the suite's setup makes for the picker are not in this tutorial: Swarm lists only the ones it is about.
            for (const name of PICKER_AGENTS) await deleteAgent(session, name);
            // What a scripted agent shows but cannot do (its Edit writes nothing) is written here, before the panes that show the file.
            for (const f of frame.files ?? []) {
                const path = join(ROOT, f.file);
                const before = readFileSync(path, "utf8");
                // The file keeps whichever line ending the project writer used on this system.
                const eol = (text) => text.split("\n").join(before.includes("\r\n") ? "\r\n" : "\n");
                if (!before.includes(eol(f.from))) throw new Error(`${f.file} no longer holds the text this frame replaces`);
                changed.push({ path, before });
                writeFileSync(path, before.replace(eol(f.from), eol(f.to)));
            }
            tab.tabId = null;
            await openNewTab(session, tab);

            // The agents, started from the picker as a person does. Each further agent comes from a picker opened beside the last.
            for (const k of Object.keys(blocks)) delete blocks[k];
            for (const [i, name] of scene.agents.entries()) {
                await deleteAgent(session, name);
                if (i > 0) await openWidgetPane(session, "picker");
                blocks[name] = blockOf(await createAgent(session, name, { maximized: false }));
            }
            blocks.agents = blocks[scene.agents[0]];

            // A new tab starts with the CPU graph and Swarm; the tutorial keeps some and closes the rest.
            for (const [key, title] of Object.entries(DEFAULT_PANES)) {
                if (tutorial.keep.includes(key)) continue;
                const id = await session.evaluate(defaultPaneBlock(title));
                if (!id) throw new Error(`the default "${title}" pane isn't on screen to close`);
                await closePane(session, id);
            }

            // The scene's own panes, as the scene opens them.
            const terminals = [];
            const browsers = [];
            for (const p of scenePanes) {
                const id = PANE_OPEN_VIEWS.has(p.view)
                    ? await openPane(session, tab.tabId, {
                          view: p.view,
                          ...withRoot(p.open ?? {}, ROOT),
                          split_direction: p.split.dir,
                          split_reference_block_id: blocks[p.split.of],
                      })
                    : await openWidgetPane(session, p.view);
                blocks[p.key] = id;
                const meta = p.view === "term" ? { "term:fontsize": SCENE_TERM_FONT_SIZE } : p.view === "editor" ? { "editor:word_wrap": false } : null;
                if (meta) await session.evaluate(`RpcApi.SetMetaCommand(TabRpcClient, { oref: "block:${id}", meta: ${JSON.stringify(meta)} })`);
                if (p.run) terminals.push({ id, run: p.run });
                if (p.view === "browser") browsers.push({ blockId: id, url: p.open.url });
            }
            for (const t of terminals) {
                await session.wait(2500);
                await sendRaw(session, t.id, "\x0c");
                await sendLine(session, t.id, t.run);
            }

            // What this step adds: the cards on the Kanban, then the prompts that set every agent working, then time to run.
            if (frame.cards) {
                await openWidgetPane(session, "kanban");
                seeded = await seedBoard(session, { kanban: tutorial.cards });
            }
            if (prompted.length) {
                // One at a time: the next prompt goes in only when this agent's own pane shows the prompt, so a prompt cannot land in the
                // composer of the pane that was clicked before it. (A "Worked" summary row is there from the launch turn, so a working
                // row is no sign of it; the prompt's own words in the pane's transcript are.)
                for (const name of prompted) {
                    const agent = agentsOf(scene.id).find((a) => a.name === name);
                    const pane = `.pane-stack:has([data-blockid="${blocks[name]}"])`;
                    await send(session, pane, agent.prompt);
                    const seen = `(document.querySelector(${JSON.stringify(pane)})?.innerText ?? "").includes(${JSON.stringify(agent.prompt.slice(0, 24))})`;
                    await waitFor(session, seen, `${name}'s prompt to show in its own pane`, 20000);
                }
            }
            if (frame.waitMs) await session.wait(frame.waitMs);
            // A browser pane's page is a native view a window screenshot leaves out: laid over its pane as a picture, last, once the layout is settled.
            await compositeBrowserPanes(session, browsers);
            await session.evaluate(`(() => { const s = document.createElement("style"); s.id = "tutorial-steps-style"; s.textContent = ".agent-resume-preflight { display: none !important; }"; document.head.appendChild(s); })()`);
            await session.parkMouse();
        },
        verify: async (session) => {
            const visible = (await session.evaluate(VISIBLE_BLOCK_IDS)).split(",").filter(Boolean);
            const wanted = scene.agents.length + tutorial.keep.length + scenePanes.length + (frame.cards ? 1 : 0);
            if (visible.length < wanted) return `${visible.length} panes are visible; this frame has at least ${wanted}`;
            if (prompted.length) {
                // The agents caught mid-turn show a live working row, not the "Worked" summary of a finished turn (as the scenes' own check).
                const held = agentsOf(scene.id).filter((a) => prompted.includes(a.name) && a.steps.some((st) => st.holdMs)).length;
                const rows = await session.evaluate(`document.querySelectorAll(".agent-working-row:not(.agent-working-row--worked)").length`);
                if (rows < held) return `${rows} agents show as working; the tutorial's scene has ${held} mid-turn`;
                // Each prompted agent's own prompt is in its own pane, and no pane holds another agent's prompt waiting in its queue.
                for (const name of prompted) {
                    const own = agentsOf(scene.id).find((a) => a.name === name).prompt;
                    const text = await session.evaluate(`document.querySelector(${JSON.stringify(`.pane-stack:has([data-blockid="${blocks[name]}"])`)})?.innerText ?? ""`);
                    if (!text.includes(own.slice(0, 24))) return `${name}'s pane does not show its own prompt`;
                    const stray = scene.agents.filter((o) => o !== name).find((o) => text.includes(agentsOf(scene.id).find((a) => a.name === o).prompt.slice(0, 24)));
                    if (stray) return `${name}'s pane holds ${stray}'s prompt`;
                }
            }
            return true;
        },
        selector: "body",
        cleanup: async (session) => {
            await session.pressKey("Escape");
            if (tab.tabId) await closeTab(session, tab.tabId);
            tab.tabId = null;
            await dropBoard(session, seeded);
            seeded = [];
            for (const c of changed.splice(0)) writeFileSync(c.path, c.before);
            await session.wait(1000);
            for (const name of scene.agents) await deleteAgent(session, name);
            await session.evaluate(`document.querySelectorAll(".landing-scenes-browser-overlay").forEach((e) => e.remove())`);
            await session.evaluate(`document.getElementById("tutorial-steps-style")?.remove()`);
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": true, "notify:waiting:toast": true })`);
            await session.clearViewport();
        },
    };
}

export const shots = TUTORIALS.flatMap((tutorial) => tutorial.frames.map((frame) => frameShot(tutorial, frame)));
