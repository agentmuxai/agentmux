// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The `landing-scenes` suite: one whole-window shot per mode of work for agentmux.ai (scenes.mjs), each with several
// scripted agents working at once (agents.mjs) and the panes that work would have open (a browser on a made-up local site,
// an editor, a terminal, Swarm, Kanban, Audit, Connectors, Files). The landing's manifest crops the detail shots
// it needs out of these captures (publish-landing.mjs `crop`).
//
//   AGENTMUX_HOME_OVERRIDE=<capture home> DEMO_DIR=<demo folder>/acme-web \
//     node scripts/ui-screenshots/capture.mjs --suite landing-scenes --port N [--only landing-scene-security]
//
// Same instance and prerequisites as the other suites (README.md): an isolated instance prepared with demo-env.mjs, with
// the terminal's WebGL off. This suite adds the projects the scenes open next to acme-web and serves the demo pages on
// 127.0.0.1 for as long as the capture runs. Set LANDING_CHROME_ZOOM (a factor such as 0.85) to capture at a lower chrome
// zoom so six to eight panes read; the capture also looks at the result before it is published, as for every shot.

import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { CAPTURE_SCALE } from "../lib/crisp.mjs";
import { homeProblem, installCaptureClaude } from "../install-fake-claude.mjs";
import { createAgent, deleteAgent, PICKER_AGENTS, send, setup as agentSetup, waitFor } from "../agent-shots.mjs";
import { closeTab, openNewTab, openWidget, VISIBLE_BLOCK_IDS } from "../widget-shots.mjs";
import { DEMO_FILES, demoPathProblem } from "../demo-env.mjs";
import { CdpSession } from "../lib/session.mjs";
import { agentsOf, scenesScript } from "./agents.mjs";
import { DEFAULT_PANES, PANE_OPEN_VIEWS, SCENES, WIDGETS, paneCount, withRoot } from "./scenes.mjs";
import { serveSite, writeSceneProjects } from "./site.mjs";

/** acme-web, the project demo-env.mjs makes; the scene projects sit beside it. */
const DEMO = process.env.DEMO_DIR || "D:/demo/acme-web";
const ROOT = DEMO.replace(/[\\/]+$/, "").replace(/\\/g, "/").replace(/\/[^/]+$/, "");

/** The window at a size where eight panes have room: the same 16:10 as the other whole-window shots, larger. */
/**
 * The terminal font size (px) a scene's terminals use. A terminal draws on a canvas that the chrome zoom does not scale, and in a
 * 2x capture it came out about twice the size of the text around it (the first run, 15 px against the panes' own text), so it is
 * set to read like the rest of the frame.
 */
export const SCENE_TERM_FONT_SIZE = 7;

export const SCENE_VIEWPORT = { width: 1920, height: 1200, scale: CAPTURE_SCALE };
const CHROME_ZOOM_KEY = "agentmux:chrome-zoom";
const BLOCK_IDS = `[...document.querySelectorAll('.pane-stack [data-blockid]')].map(e => e.getAttribute('data-blockid'))`;

const blockOf = (paneSelector) => /data-blockid="([^"]+)"/.exec(paneSelector)?.[1];

/** A pane opened with `pane.open` (the RPC the app's own panes use), waited for until it mounts. */
export async function openPane(session, tabId, args) {
    const before = new Set(await session.evaluate(BLOCK_IDS));
    await session.evaluate(`TabRpcClient.rpcCall("pane.open", ${JSON.stringify({ origin_tab_id: tabId, ...args })}, {})`);
    for (let t = 0; t < 60; t++) {
        const id = (await session.evaluate(BLOCK_IDS)).find((b) => !before.has(b));
        if (id) return id;
        await session.wait(250);
    }
    throw new Error(`a ${args.view} pane didn't open`);
}

/** A pane opened the way a person opens a widget (the widget bar, the menu, the palette): srv's `pane.open` takes only some views. */
export async function openWidgetPane(session, view) {
    const before = new Set(await session.evaluate(BLOCK_IDS));
    await openWidget(session, WIDGETS[view]);
    for (let t = 0; t < 60; t++) {
        const id = (await session.evaluate(BLOCK_IDS)).find((b) => !before.has(b));
        if (id) return id;
        await session.wait(250);
    }
    throw new Error(`the ${view} widget didn't open`);
}

/** The block id of the default pane whose header starts with `title`, or null. */
const defaultPaneBlock = (title) => `(() => {
    for (const p of document.querySelectorAll(".pane-stack")) {
        const r = p.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const h = p.querySelector(".block-frame-default-header");
        if (h && h.innerText.trim().startsWith(${JSON.stringify(title)})) return p.querySelector("[data-blockid]")?.getAttribute("data-blockid") ?? null;
    }
    return null;
})()`;

/** Closes the pane `blockId` with its own close button. */
export async function closePane(session, blockId) {
    const pt = await session.evaluate(`(() => {
        const pane = document.querySelector('.pane-stack:has([data-blockid="${blockId}"])');
        const b = ['.block-frame-default-close', '[title="Close"]', '[aria-label="Close"]'].map((q) => pane?.querySelector(q)).find((e) => e && e.offsetParent);
        if (!b) return null;
        const r = b.getBoundingClientRect();
        return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
    })()`);
    if (!pt) throw new Error(`no close button found on pane ${blockId}`);
    await session.clickAt(pt);
    await session.wait(500);
}

/** Types a line into a terminal's shell, as if typed and Enter pressed. */
export async function sendLine(session, blockId, line) {
    const data = Buffer.from(`${line}\r`).toString("base64");
    await session.evaluate(`RpcApi.ControllerInputCommand(TabRpcClient, { blockid: ${JSON.stringify(blockId)}, inputdata64: ${JSON.stringify(data)} })`);
}

/** Sends raw keystrokes to a terminal (no Enter): `\x0c` is Ctrl-L, which clears the screen in every shell. */
export async function sendRaw(session, blockId, text) {
    const data = Buffer.from(text).toString("base64");
    await session.evaluate(`RpcApi.ControllerInputCommand(TabRpcClient, { blockid: ${JSON.stringify(blockId)}, inputdata64: ${JSON.stringify(data)} })`);
}

/** The chrome zoom set for this page (the app reads it from the session on load), then the page reloaded so it applies. */
export async function setChromeZoom(session, factor) {
    await session.evaluate(`sessionStorage.setItem(${JSON.stringify(CHROME_ZOOM_KEY)}, ${JSON.stringify(String(factor))})`);
    await session.evaluate("location.reload()");
    await session.wait(1500);
    await waitFor(session, `!!(window.RpcApi && document.querySelector(".window-header"))`, "the page to reload");
    await session.wait(1000);
}

/**
 * Cards for a scene's board, made through the app's own `kanban.act`: each is aimed at its agent, waits on hold when it is still
 * open, and is started on its agent when it is in progress, so the board shows the stages the scene describes. Returns the ids
 * for cleanup; a card the app refuses fails the shot, so a change to the board's API shows up here.
 */
export async function seedBoard(session, scene) {
    const act = (request) => session.evaluate(`RpcApi.KanbanActCommand(TabRpcClient, ${JSON.stringify(request)})`);
    const ids = [];
    for (const card of scene.kanban) {
        const payload = [card.severity ? `Severity: ${card.severity}.` : "", `Owner: ${card.agent}.`].filter(Boolean).join(" ");
        const live = card.state === "progress" || card.state === "fixing";
        // A card that starts after another waits on that one (`after` is an index into the scene's earlier cards), not on hold.
        const after = card.after === undefined ? [] : [ids[card.after]];
        if (after.some((a) => a === undefined)) throw new Error(`"${card.title}" starts after a card that isn't made yet`);
        const made = await act({ action: "create", title: card.title, payload, agent: card.agent, hold: !live && !after.length, review: false, ...(after.length ? { after } : {}) });
        const id = made?.id ?? made?.task?.id ?? made?.item?.id;
        if (id === undefined) throw new Error(`kanban.act create gave no id for "${card.title}"`);
        ids.push(String(id));
        if (live) await act({ action: "start", id: String(id), agent: card.agent });
    }
    return ids;
}

export async function dropBoard(session, ids) {
    for (const id of ids) {
        await session
            .evaluate(`RpcApi.KanbanActCommand(TabRpcClient, ${JSON.stringify({ action: "cancel", id, text: "capture finished" })})`)
            .catch(() => {});
    }
}

/**
 * A Browser pane's page is a native view above the app's page, so a screenshot of the app shows the pane empty. The page is a CDP
 * target of its own, though: this captures that target at the size of the pane's placeholder and lays the picture over the placeholder
 * as an <img>, so the frame shows what a person sees. The overlay goes away with the next reload.
 */
export async function compositeBrowserPanes(session, panes) {
    const port = session.port;
    if (!port) throw new Error("the session has no CDP port: capture.mjs sets it");
    for (const { blockId, url } of panes) {
        const rect = await session.evaluate(`(() => {
            const e = document.querySelector('.pane-stack:has([data-blockid="${blockId}"]) .browser-placeholder');
            if (!e) return null;
            const r = e.getBoundingClientRect();
            return { x: r.x, y: r.y, width: r.width, height: r.height };
        })()`);
        if (!rect || rect.width < 20 || rect.height < 20) throw new Error(`the browser pane for ${url} has no visible page area`);
        let target = null;
        for (let t = 0; t < 60 && !target; t++) {
            const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
            target = list.find((x) => x.type === "page" && x.url === url && x.webSocketDebuggerUrl) ?? null;
            if (!target) await session.wait(250);
        }
        if (!target) throw new Error(`the page ${url} did not appear as a CDP target`);
        const page = await CdpSession.connect(target.webSocketDebuggerUrl);
        try {
            await page.send("Emulation.setDeviceMetricsOverride", {
                width: Math.round(rect.width),
                height: Math.round(rect.height),
                deviceScaleFactor: SCENE_VIEWPORT.scale,
                mobile: false,
            });
            await page.wait(500);
            const { data } = await page.send("Page.captureScreenshot", { format: "png" }, 20000);
            await page.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
            await session.evaluate(`(() => {
                const img = document.createElement("img");
                img.className = "landing-scenes-browser-overlay";
                img.src = "data:image/png;base64,${data}";
                img.style.cssText = "position:fixed;left:${rect.x}px;top:${rect.y}px;width:${rect.width}px;height:${rect.height}px;z-index:99999;pointer-events:none;";
                document.body.appendChild(img);
            })()`);
        } finally {
            page.ws.close();
        }
    }
}

/** One scene as a shot: a window tab of its own, the agents started and given their prompts, the other panes opened. */
function sceneShot(scene) {
    const tab = { tabId: null };
    let seeded = [];
    const agentNames = scene.agents;
    return {
        id: scene.shot,
        title: scene.title,
        description: scene.scenario,
        retries: 1,
        settleMs: 4000,
        containsWorkspaceData: "review",
        prep: async (session) => {
            const problem = demoPathProblem(DEMO);
            if (problem) throw new Error(`DEMO_DIR: ${problem}`);
            await session.setViewport(SCENE_VIEWPORT);
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": false, "notify:waiting:toast": false, "term:disablewebgl": true })`);
            await session.pressKey("Escape");
            tab.tabId = null;
            await openNewTab(session, tab);
            // The agents the agent suite's setup makes for its picker are not in these scenes: Swarm and the picker list only the scene's own.
            for (const name of PICKER_AGENTS) await deleteAgent(session, name);

            // The agents, started from the picker as a person does, then each given its prompt: every one works at once.
            const blocks = {};
            for (const [i, name] of agentNames.entries()) {
                await deleteAgent(session, name);
                // The tab's own picker becomes the first agent's pane; each further agent is started from a picker opened beside it.
                if (i > 0) await openWidgetPane(session, "picker");
                const pane = await createAgent(session, name, { maximized: false });
                blocks[name] = blockOf(pane);
            }
            blocks.agents = blocks[agentNames[0]];
            for (const name of agentNames) {
                const agent = agentsOf(scene.id).find((a) => a.name === name);
                const pane = `.pane-stack:has([data-blockid="${blocks[name]}"])`;
                await send(session, pane, agent.prompt);
            }

            // A new tab starts with the CPU graph and Swarm beside the picker (now the first agent's pane); the scene keeps some and closes the rest.
            for (const [key, title] of Object.entries(DEFAULT_PANES)) {
                if (scene.keep.includes(key)) continue;
                const id = await session.evaluate(defaultPaneBlock(title));
                if (!id) throw new Error(`the default "${title}" pane isn't on screen to close`);
                await closePane(session, id);
            }

            // The panes beside them: `pane.open` where srv takes the view, each split against one already open, and the
            // other widgets opened the way a person opens them.
            const terminals = [];
            const browsers = [];
            for (const p of scene.panes) {
                let id;
                if (PANE_OPEN_VIEWS.has(p.view)) {
                    id = await openPane(session, tab.tabId, {
                        view: p.view,
                        ...withRoot(p.open ?? {}, ROOT),
                        split_direction: p.split.dir,
                        split_reference_block_id: blocks[p.split.of],
                    });
                } else {
                    id = await openWidgetPane(session, p.view);
                }
                blocks[p.key] = id;
                // A terminal in the size of the text around it; an editor shows whole lines (a patch's lines are short), never wrapped fragments.
                const meta = p.view === "term" ? { "term:fontsize": SCENE_TERM_FONT_SIZE } : p.view === "editor" ? { "editor:word_wrap": false } : null;
                if (meta) await session.evaluate(`RpcApi.SetMetaCommand(TabRpcClient, { oref: "block:${id}", meta: ${JSON.stringify(meta)} })`);
                if (p.run) terminals.push({ id, run: p.run });
                if (p.view === "browser") browsers.push({ blockId: id, url: p.open.url });
            }
            // A scene that shows the picker leaves one open, after the agents it started.
            if (scene.picker) blocks.picker = await openWidgetPane(session, "picker");
            for (const t of terminals) {
                await session.wait(2500);
                await sendRaw(session, t.id, "\x0c");
                await sendLine(session, t.id, t.run);
            }
            seeded = await seedBoard(session, scene);
            await compositeBrowserPanes(session, browsers);
            // The scripted agents have no saved session behind them, so each pane would open with the "will start a new conversation"
            // notice that a real agent with history shows; it says nothing about the scene, so it is hidden for the capture (the page
            // is reloaded for the next shot, which clears the style).
            await session.evaluate(`(() => { const s = document.createElement("style"); s.id = "landing-scenes-style"; s.textContent = ".agent-resume-preflight, .editor-lsp-banner, .editor-lsp-status, .status-bar { display: none !important; }"; document.head.appendChild(s); })()`);
            await session.parkMouse();
        },
        verify: async (session) => {
            // A pane that could not open its file or folder says so on screen; that must never reach the picture.
            const broken = await session.evaluate(`document.body.innerText.includes("Couldn't open")`);
            if (broken) return "a pane shows \"Couldn't open ...\" (a file or folder the scene names is missing from the demo folder)";
            const visible = (await session.evaluate(VISIBLE_BLOCK_IDS)).split(",").filter(Boolean);
            const wanted = paneCount(scene);
            if (visible.length !== wanted) return `${visible.length} panes are visible; the scene has ${wanted}`;
            // The agents caught mid-turn show a live working row (not the "worked" summary of a finished turn).
            const held = agentsOf(scene.id).filter((a) => a.steps.some((s) => s.holdMs)).length;
            const rows = await session.evaluate(`document.querySelectorAll(".agent-working-row:not(.agent-working-row--worked)").length`);
            if (rows < held) return `${rows} agents show as working; the scene has ${held} mid-turn`;
            return true;
        },
        selector: "body",
        cleanup: async (session) => {
            await session.pressKey("Escape");
            if (tab.tabId) await closeTab(session, tab.tabId);
            tab.tabId = null;
            await dropBoard(session, seeded);
            seeded = [];
            // The agents stop when the tab closes; give srv a moment, then remove them.
            await session.wait(1000);
            for (const name of agentNames) await deleteAgent(session, name);
            await session.evaluate(`document.getElementById("landing-scenes-style")?.remove(); document.querySelectorAll(".landing-scenes-browser-overlay").forEach((e) => e.remove())`);
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": true, "notify:waiting:toast": true, "term:disablewebgl": false })`);
            await session.clearViewport();
        },
    };
}

let site = null;

/** The picker's agents and demo account (the agent suite's setup), then this suite's script in place of the agent suite's. */
export async function setup(session) {
    const home = process.env.AGENTMUX_HOME_OVERRIDE;
    const problem = home ? homeProblem(home) : "set AGENTMUX_HOME_OVERRIDE to the capture instance's data folder";
    if (problem) throw new Error(`AGENTMUX_HOME_OVERRIDE: ${problem}`);
    if (!DEMO.replace(/[\\/]+$/, "").replace(/\\/g, "/").endsWith("/acme-web")) {
        throw new Error("DEMO_DIR must be the acme-web folder: the scene projects are written beside it");
    }
    await agentSetup(session);
    const dir = mkdtempSync(join(tmpdir(), "landing-scenes-"));
    const script = join(dir, "conversation.json");
    writeFileSync(script, JSON.stringify(scenesScript(ROOT)));
    installCaptureClaude(home, script);
    // The acme-web project itself (demo-env.mjs writes the same files): a scene's editor and Files pane open it.
    for (const [rel, content] of Object.entries(DEMO_FILES)) {
        const p = join(DEMO, rel);
        mkdirSync(dirname(p), { recursive: true });
        writeFileSync(p, content);
    }
    writeSceneProjects(ROOT);
    site ??= await serveSite();
    if (process.env.LANDING_CHROME_ZOOM) await setChromeZoom(session, process.env.LANDING_CHROME_ZOOM);
}

export const shots = SCENES.map(sceneShot);
