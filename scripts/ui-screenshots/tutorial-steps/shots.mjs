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

/** The CDP mouse events of one drag of the pointer from `from` to `to`, in steps so the page sees a drag and not a jump. */
async function dragPointer(session, from, to) {
    // A release names the button that was let go (`buttons` is what is still held: none). Without it the page never sees the drag end, and the
    // next click is spent finishing it (every frame that sends a prompt after the board is opened timed out on its first prompt).
    const mouse = (type, x, y, buttons) => {
        const left = buttons > 0 || type === "mouseReleased";
        return session.send("Input.dispatchMouseEvent", { type, x, y, button: left ? "left" : "none", buttons, clickCount: left ? 1 : 0 });
    };
    await mouse("mouseMoved", from.x, from.y, 0);
    await mouse("mousePressed", from.x, from.y, 1);
    const steps = 12;
    for (let i = 1; i <= steps; i++) {
        await mouse("mouseMoved", from.x + ((to.x - from.x) * i) / steps, from.y + ((to.y - from.y) * i) / steps, 1);
        await session.wait(30);
    }
    await mouse("mouseReleased", to.x, to.y, 0);
}

/**
 * Gives the board `share` of its column's height by dragging the divider over it up (a pane the app opens takes half of the pane it
 * splits). Fails when the divider isn't found, so a change to the layout shows up in the run, not as a cut-off board in a picture.
 */
async function giveBoardHeight(session, blockId, share) {
    const geo = await session.evaluate(`(() => {
        const pane = document.querySelector('.pane-stack:has([data-blockid="${blockId}"])');
        if (!pane) return null;
        const r = pane.getBoundingClientRect();
        const mid = r.x + r.width / 2;
        const column = [...document.querySelectorAll(".pane-stack")].map((p) => p.getBoundingClientRect()).filter((b) => b.width > 0 && b.height > 0 && b.x < mid && b.x + b.width > mid);
        const handle = [...document.querySelectorAll(".resize-handle.flex-column")]
            .map((h) => h.getBoundingClientRect())
            .find((b) => b.x < mid && b.x + b.width > mid && Math.abs(b.y + b.height / 2 - r.y) < 24);
        if (!handle) return null;
        return { handle: { x: handle.x + handle.width / 2, y: handle.y + handle.height / 2 }, top: Math.min(...column.map((b) => b.y)), bottom: Math.max(...column.map((b) => b.y + b.height)) };
    })()`);
    if (!geo) throw new Error("the divider above the board wasn't found, so the board can't be made taller");
    const to = { x: geo.handle.x, y: geo.bottom - share * (geo.bottom - geo.top) };
    await dragPointer(session, geo.handle, to);
    await session.wait(800);
}

/** Whether every card title in `titles` is on screen in the board pane: the title's own element is what a click at its middle reaches. */
const cardsOnScreen = (blockId, titles) => `(() => {
    const pane = document.querySelector('.pane-stack:has([data-blockid="${blockId}"])');
    if (!pane) return "the board pane is gone";
    for (const title of ${JSON.stringify(titles)}) {
        const at = title.slice(0, 24);
        // A task can be drawn more than once (once under Backlog and again under In progress, once its agent has started): the deepest
        // element of each copy is its card, and the card is on screen when any copy is.
        const copies = [...pane.querySelectorAll("*")].filter((e) => (e.innerText ?? "").includes(at) && ![...e.children].some((c) => (c.innerText ?? "").includes(at)));
        if (!copies.length) return "no card starts " + JSON.stringify(at);
        const onScreen = (el) => {
            const b = el.getBoundingClientRect();
            const hit = document.elementFromPoint(b.x + Math.min(b.width / 2, 40), b.y + Math.min(b.height / 2, 8));
            return Boolean(hit && pane.contains(hit));
        };
        if (!copies.some(onScreen)) {
            const p = pane.getBoundingClientRect();
            const b = copies[0].getBoundingClientRect();
            return JSON.stringify(at) + " is cut off (its top is at " + Math.round(b.y) + " and its height " + Math.round(b.height) + "; the board runs from " + Math.round(p.y) + " to " + Math.round(p.bottom) + ")";
        }
    }
    return true;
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
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": false, "notify:waiting:toast": false, "term:disablewebgl": true })`);
            await session.pressKey("Escape");
            // What a frame never shows: the host's own status bar (its disk warning, its build tag), the editor's tooling banner and chip, the resume preflight, and a finished turn's "Worked" line (its time, tokens and cost).
            // First, so the layout the board is sized in is the layout of the picture.
            await session.evaluate(`(() => { const s = document.createElement("style"); s.id = "tutorial-steps-style"; s.textContent = ".agent-resume-preflight, .editor-lsp-banner, .editor-lsp-status, .status-bar, .agent-working-row--worked { display: none !important; }"; document.head.appendChild(s); })()`);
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
                blocks.kanban = await openWidgetPane(session, "kanban");
                seeded = await seedBoard(session, { kanban: tutorial.cards });
                // The board opens as half of a column, and a card is tall in a pane that narrow: the divider above it is dragged up so that
                // every card is on screen, with its "after" mark.
                await giveBoardHeight(session, blocks.kanban, tutorial.boardShare ?? 0.7);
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
            await session.parkMouse();
        },
        verify: async (session) => {
            if (await session.evaluate(`!!document.querySelector(".status-bar")?.offsetHeight`)) return "the host's status bar is still on screen";
            const visible = (await session.evaluate(VISIBLE_BLOCK_IDS)).split(",").filter(Boolean);
            const wanted = scene.agents.length + tutorial.keep.length + scenePanes.length + (frame.cards ? 1 : 0);
            if (visible.length < wanted) return `${visible.length} panes are visible; this frame has at least ${wanted}`;
            if (frame.cards) {
                const seen = await session.evaluate(cardsOnScreen(blocks.kanban, tutorial.cards.map((c) => c.title)));
                if (seen !== true) return `the board: ${seen}`;
                if (tutorial.cards.some((c) => c.after !== undefined) && !(await session.evaluate(`/after #\\d+/.test(document.querySelector('.pane-stack:has([data-blockid="${blocks.kanban}"])')?.innerText ?? "")`))) return "no card shows what it starts after";
            }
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
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": true, "notify:waiting:toast": true, "term:disablewebgl": false })`);
            await session.clearViewport();
        },
    };
}

export const shots = TUTORIALS.flatMap((tutorial) => tutorial.frames.map((frame) => frameShot(tutorial, frame)));
