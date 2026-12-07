// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The `feature-highlights` suite: one whole-window shot per feature that agentmux.ai's home page shows (features.mjs), each in a
// window tab of its own with a few scripted agents working (the landing scenes' agents) and the feature's pane beside them. The
// landing's manifest crops the detail it needs out of each capture (publish-landing.mjs `crop`), as it does for the scenes.
//
//   AGENTMUX_HOME_OVERRIDE=<capture home> DEMO_DIR=<demo folder>/acme-web \
//     node scripts/ui-screenshots/capture.mjs --suite feature-highlights --port N [--only feature-atlas]
//
// Same instance and prerequisites as the landing-scenes suite (its setup is used as it is: the scripted agents, the demo
// project and the demo site). Set LANDING_CHROME_ZOOM as for the scenes if the panes need a lower chrome zoom to read.

import { closeTab, openNewTab, openWidget, VISIBLE_BLOCK_IDS } from "../widget-shots.mjs";
import { createAgent, deleteAgent, PICKER_AGENTS, send } from "../agent-shots.mjs";
import { demoPathProblem } from "../demo-env.mjs";
import { AGENTS } from "../landing-scenes/agents.mjs";
import { DEFAULT_PANES, withRoot } from "../landing-scenes/scenes.mjs";
import { closePane, openPane, sendLine, sendRaw, SCENE_TERM_FONT_SIZE, SCENE_VIEWPORT, setChromeZoom, setup } from "../landing-scenes/shots.mjs";
import { DEFAULT_THEME_LABEL, FEATURES, FEATURE_WIDGETS, featurePaneCount } from "./features.mjs";

export { setup };

/** acme-web, the project the scenes' setup writes; the scene projects sit beside it. */
const DEMO = process.env.DEMO_DIR || "D:/demo/acme-web";
const ROOT = DEMO.replace(/[\\/]+$/, "").replace(/\\/g, "/").replace(/\/[^/]+$/, "");

const BLOCK_IDS = `[...document.querySelectorAll('.pane-stack [data-blockid]')].map(e => e.getAttribute('data-blockid'))`;
const MENU = ".menu:not(.sub-menu)";
const SUBMENU = ".menu.sub-menu";
const blockOf = (paneSelector) => /data-blockid="([^"]+)"/.exec(paneSelector)?.[1];
const paneOf = (blockId) => `.pane-stack:has([data-blockid="${blockId}"])`;

/** The block id of the default pane whose header starts with `title`, or null (the same lookup the scenes use). */
const defaultPaneBlock = (title) => `(() => {
    for (const p of document.querySelectorAll(".pane-stack")) {
        const r = p.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) continue;
        const h = p.querySelector(".block-frame-default-header");
        if (h && h.innerText.trim().startsWith(${JSON.stringify(title)})) return p.querySelector("[data-blockid]")?.getAttribute("data-blockid") ?? null;
    }
    return null;
})()`;

/**
 * A widget opened the way a person opens it; the block id of its pane. The pane is found by what is inside it (`ready`), not as
 * the first new pane: an agent pane that is still mounting would be one too, and the wrong pane was maximized.
 */
async function openFeatureWidget(session, key, ready) {
    await openWidget(session, FEATURE_WIDGETS[key]);
    for (let t = 0; t < 60; t++) {
        const id = await session.evaluate(`document.querySelector('.pane-stack:has(${ready}) [data-blockid]')?.getAttribute("data-blockid") ?? null`);
        if (id) return id;
        await session.wait(250);
    }
    throw new Error(`the ${key} widget didn't open`);
}

/** The agent picker opened beside the others (a new agent is made from one). */
async function openPicker(session) {
    const before = new Set(await session.evaluate(BLOCK_IDS));
    await openWidget(session, { label: "Agent", icon: "wand-magic-sparkles" });
    for (let t = 0; t < 60; t++) {
        const id = (await session.evaluate(BLOCK_IDS)).find((b) => !before.has(b));
        if (id) return id;
        await session.wait(250);
    }
    throw new Error("the agent picker didn't open");
}

/** The window's theme, chosen from the AgentMux logo menu's Theme list as a person chooses it. */
async function chooseTheme(session, label) {
    await session.clickSelector(".logo-menu-btn");
    await session.wait(300);
    await session.hoverText(MENU, "Theme");
    await session.wait(500);
    await session.clickText(SUBMENU, label);
    await session.wait(800);
    await session.pressKey("Escape");
    await session.wait(300);
}

/** The ids (uids) of the user's agents with these names, by name. */
const agentIds = (session, names) =>
    session.evaluate(`(async () => {
        const r = await TabRpcClient.rpcCall("listagents", {});
        return Object.fromEntries((r.agents ?? r).filter((d) => !d.is_seeded && ${JSON.stringify(names)}.includes(d.name)).map((d) => [d.name, d.id]));
    })()`);

/** Seats set through the app's own RPC (the person's client), so the Atlas draws a line from a lead to each agent that reports to it. */
async function setSeats(session, seats) {
    const ids = await agentIds(session, seats.flatMap((s) => [s.agent, s.lead].filter(Boolean)));
    for (const s of seats) {
        if (!ids[s.agent] || (s.lead && !ids[s.lead])) throw new Error(`no agent to give the seat of ${s.agent}`);
        const seat = { role: s.role, area: s.area, ...(s.lead ? { lead: ids[s.lead] } : {}) };
        await session.evaluate(`RpcApi.AgentSetSeatCommand(TabRpcClient, ${JSON.stringify({ agent_id: ids[s.agent], seat })})`);
    }
}

/** A drone saved through the app's own RPC, then shown in a Drone pane (the pane's `drone:open` meta, as a link to a drone sets it). */
async function saveAndShowDrone(session, blockId, drone) {
    const now = Math.floor(Date.now() / 1000);
    await session.evaluate(`RpcApi.UpsertDroneCommand(TabRpcClient, ${JSON.stringify({ ...drone, created_at: now, updated_at: now })})`);
    await session.evaluate(`RpcApi.SetMetaCommand(TabRpcClient, { oref: "block:${blockId}", meta: { "drone:open": ${JSON.stringify(drone.id)} } })`);
    for (let t = 0; t < 40; t++) {
        if (await session.evaluate(`!!document.querySelector('${paneOf(blockId)} .drone-bar')`)) return;
        await session.wait(250);
    }
    throw new Error("the Drone pane did not show the drone's graph");
}

function featureShot(f) {
    const tab = { tabId: null };
    let droneId = null;
    let blocks = {};
    return {
        id: f.shot,
        title: f.title,
        description: f.scenario,
        retries: 1,
        settleMs: 3000,
        containsWorkspaceData: "review",
        prep: async (session) => {
            const problem = demoPathProblem(DEMO);
            if (problem) throw new Error(`DEMO_DIR: ${problem}`);
            if (f.zoom) await setChromeZoom(session, f.zoom);
            await session.setViewport(SCENE_VIEWPORT);
            await session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": false, "notify:waiting:toast": false, "term:disablewebgl": true })`);
            await session.pressKey("Escape");
            tab.tabId = null;
            await openNewTab(session, tab);
            for (const name of PICKER_AGENTS) await deleteAgent(session, name);

            // The scripted agents, started from the picker as a person does, then each given its prompt.
            blocks = {};
            for (const [i, name] of f.agents.entries()) {
                await deleteAgent(session, name);
                if (i > 0) await openPicker(session);
                blocks[name] = blockOf(await createAgent(session, name, { maximized: false }));
            }
            if (f.seats) await setSeats(session, f.seats);
            for (const name of f.prompted ?? f.agents) {
                const agent = AGENTS.find((a) => a.name === name);
                if (!agent) throw new Error(`no scripted agent "${name}" in the landing scenes`);
                await send(session, paneOf(blocks[name]), agent.prompt);
            }
            // A new tab starts with the CPU graph and Swarm; these windows show neither.
            for (const title of Object.values(DEFAULT_PANES)) {
                const id = await session.evaluate(defaultPaneBlock(title));
                if (!id) throw new Error(`the default "${title}" pane isn't on screen to close`);
                await closePane(session, id);
            }

            const terminals = [];
            for (const p of f.open) {
                let id;
                if (p.widget) {
                    id = await openFeatureWidget(session, p.widget, p.ready);
                } else {
                    id = await openPane(session, tab.tabId, {
                        view: p.view,
                        ...withRoot(p.open ?? {}, ROOT),
                        split_direction: p.split.dir,
                        split_reference_block_id: blocks[p.split.of],
                    });
                    const meta = p.view === "term" ? { "term:fontsize": SCENE_TERM_FONT_SIZE } : p.view === "editor" ? { "editor:word_wrap": false } : null;
                    if (meta) await session.evaluate(`RpcApi.SetMetaCommand(TabRpcClient, { oref: "block:${id}", meta: ${JSON.stringify(meta)} })`);
                    if (p.run) terminals.push({ id, run: p.run });
                }
                blocks[p.key] = id;
            }
            for (const t of terminals) {
                await session.wait(2500);
                await sendRaw(session, t.id, "\x0c");
                await sendLine(session, t.id, t.run);
            }
            if (f.drone) {
                droneId = f.drone.id;
                await saveAndShowDrone(session, blocks.drone, f.drone);
            }
            if (f.maximize) {
                await session.clickSelector(`${paneOf(blocks[f.maximize])} .block-frame-magnify[title="Maximize"]`);
                await session.wait(800);
            }
            for (const label of f.clicks ?? []) {
                const pane = paneOf(blocks[f.maximize ?? Object.keys(blocks).at(-1)]);
                await session.clickSelector(`${pane} [aria-label="${label}"], ${pane} [title="${label}"]`);
                await session.wait(600);
            }
            // The Atlas filter box has the focus when the pane opens; the picture shows it idle.
            await session.evaluate("document.activeElement?.blur?.()");
            if (f.theme) await chooseTheme(session, f.theme);
            // The scripted agents have no saved session behind them: hide the notice a real agent with history would not show.
            await session.evaluate(`(() => { const s = document.createElement("style"); s.id = "feature-highlights-style"; s.textContent = ".agent-resume-preflight, .editor-lsp-banner, .editor-lsp-status, .status-bar { display: none !important; }"; document.head.appendChild(s); })()`);
            await session.parkMouse();
        },
        verify: async (session) => {
            if (await session.evaluate(`document.body.innerText.includes("Couldn't open")`)) return "a pane shows \"Couldn't open ...\"";
            if (f.maximize) {
                const whole = await session.evaluate(`(() => { const r = document.querySelector('${paneOf(blocks[f.maximize])}')?.getBoundingClientRect(); return !!r && r.width > window.innerWidth * 0.9; })()`);
                if (!whole) return `the ${f.maximize} pane does not fill the window`;
            } else {
                const visible = (await session.evaluate(VISIBLE_BLOCK_IDS)).split(",").filter(Boolean);
                const wanted = featurePaneCount(f);
                if (visible.length !== wanted) return `${visible.length} panes are visible; the feature has ${wanted}`;
            }
            if (f.id === "atlas") {
                const text = await session.evaluate(`document.querySelector('${paneOf(blocks.atlas)}')?.innerText ?? ""`);
                const missing = f.agents.filter((a) => !text.includes(a));
                if (missing.length) return `the Atlas pane does not show ${missing.join(", ")}`;
            }
            if (f.drone) {
                const bar = await session.evaluate(`!!document.querySelector('${paneOf(blocks.drone)} .drone-bar')`);
                if (!bar) return "the Drone pane does not show the drone's graph";
                const text = await session.evaluate(`document.querySelector('${paneOf(blocks.drone)}')?.innerText ?? ""`);
                if (!text.includes("failed")) return "the Drone graph's branches are not on screen";
            }
            if (f.theme) {
                const id = await session.evaluate(`document.documentElement.getAttribute("data-theme")`);
                const wanted = `omarchy-${f.theme.toLowerCase().replace(/\s+/g, "-")}`;
                if (id !== wanted) return `the window's theme is "${id}", not "${wanted}"`;
            }
            return true;
        },
        selector: "body",
        cleanup: async (session) => {
            // Each step is tried twice and never ends the run: with six agents stopping, srv can take longer than the RPC's 5 s to
            // answer, and a picture already taken must not be reported as failed because of it (the next shot clears what is left).
            const step = async (what, fn) => {
                for (let attempt = 0; attempt < 2; attempt++) {
                    try {
                        return await fn();
                    } catch (e) {
                        if (attempt === 1) console.warn(`  cleanup: ${what} did not finish: ${String(e).slice(0, 120)}`);
                        else await session.wait(2000);
                    }
                }
            };
            await step("Escape", () => session.pressKey("Escape"));
            if (tab.tabId) await step("closing the tab", () => closeTab(session, tab.tabId));
            tab.tabId = null;
            if (droneId) await step("deleting the drone", () => session.evaluate(`RpcApi.DeleteDroneCommand(TabRpcClient, { id: ${JSON.stringify(droneId)} })`));
            if (f.theme) await step("putting the theme back", () => chooseTheme(session, DEFAULT_THEME_LABEL));
            await session.wait(1000);
            for (const name of f.agents) await step(`deleting ${name}`, () => deleteAgent(session, name));
            await step("the style", () => session.evaluate(`document.getElementById("feature-highlights-style")?.remove()`));
            await step("the settings", () => session.evaluate(`RpcApi.SetConfigCommand(TabRpcClient, { "term:showstatsbadge": true, "notify:waiting:toast": true, "term:disablewebgl": false })`));
            await step("the viewport", () => session.clearViewport());
            if (f.zoom) await step("the chrome zoom", () => setChromeZoom(session, process.env.LANDING_CHROME_ZOOM || "1"));
        },
    };
}

export const shots = FEATURES.map(featureShot);
