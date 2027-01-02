// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the terminal comparison knows of each product: how to start it on its own data folder, where that data is, and how to lay out
// one or five terminals. Settings are left as they come, telemetry and update checks included, in every product.

import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { launcherIn } from "../adapters/agentmux.mjs";
import { macProgram as warpInApp } from "../adapters/warp.mjs";
import { macProgram as waveInApp } from "../adapters/wave.mjs";
import { evaluate, findPage } from "./page.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const isApp = (p) => /\.app\/?$/.test(p);

/** Warp runs extra shells for a while after a start or a split: the number that counts is one that has held for a few counts. */
async function settled(run, shells) {
    let n = await shells(run);
    for (let i = 0, held = 0; i < 60 && held < 5; i++) {
        await sleep(1000);
        const now = await shells(run);
        held = now === n ? held + 1 : 0;
        n = now;
    }
    return n;
}

/** Runs in Wave's page: answers the welcome with its defaults, then leaves `n` terminals and nothing else (`n` 0 leaves the layout alone). */
const waveScene = (n) => `(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 6; i++) {
    const b = [...document.querySelectorAll("button")].filter((x) => x.offsetParent && /^(continue|skip feature tour|get started)/i.test(x.innerText.trim()));
    if (!b.length) break;
    (b.find((x) => /^skip/i.test(x.innerText.trim())) ?? b[0]).click();
    await wait(900);
  }
  await wait(1500);
  const n = ${n}, tab = globalStore.get(globalAtoms.staticTabId);
  const ids = () => [...new Set([...document.querySelectorAll("[data-blockid]")].map((b) => b.dataset.blockid))];
  if (!n) return ids().length;
  await RpcApi.SetMetaCommand(TabRpcClient, { oref: "tab:" + tab, meta: { "waveai:panelopen": false } });
  let terms = 0;
  for (const id of ids()) {
    const m = await RpcApi.GetMetaCommand(TabRpcClient, { oref: "block:" + id });
    if (m.view !== "term" || ++terms > n) await RpcApi.DeleteBlockCommand(TabRpcClient, { blockid: id });
    await wait(200);
  }
  for (; terms < n; terms++) {
    await RpcApi.CreateBlockCommand(TabRpcClient, { tabid: tab, blockdef: { meta: { view: "term", controller: "shell" } }, focused: true });
    await wait(700);
  }
  await wait(1500);
  return ids().length;
})()`;

/** The same in AgentMux's page: opens the terminals, then closes the panes that came with the first start, by their own close button. */
const agentmuxScene = (n) => `(async () => {
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const ids = () => [...new Set([...document.querySelectorAll("[data-blockid]")].map((b) => b.dataset.blockid))];
  await wait(3000);
  const n = ${n};
  if (!n) return ids().length;
  const tab = document.querySelector(".tab.active").getAttribute("data-tab-id");
  const close = async (id) => { document.querySelector('[data-blockid="' + id + '"] .block-frame-default-close').click(); await wait(500); };
  const terms = [];
  for (const id of ids()) (await RpcApi.GetMetaCommand(TabRpcClient, { oref: "block:" + id })).view === "term" ? terms.push(id) : null;
  const others = ids().filter((id) => !terms.slice(0, n).includes(id));
  const turns = ["right", "down", "right", "down"];
  while (terms.length < n) {
    const at = terms.at(-1);
    const r = await TabRpcClient.rpcCall("pane.open", { view: "term", tab_id: tab, focus: true, ...(at ? { split_direction: turns[(terms.length - 1) % 4], split_reference_block_id: at } : {}) });
    terms.push(r.block_id);
    await wait(900);
  }
  for (const id of others) await close(id);
  await wait(2500);
  return ids().length;
})()`;

/** Where Warp keeps its data, which it cannot be told to put elsewhere. */
const warpData = (os, env) =>
    os === "windows"
        ? [join(env.LOCALAPPDATA, "warp"), join(env.APPDATA, "warp")]
        : os === "macos"
          ? [join(homedir(), "Library/Application Support/dev.warp.Warp-Stable"), join(homedir(), "Library/Group Containers/2BBY89MBSN.dev.warp"), join(homedir(), ".warp")]
          : [join(env.HOME, ".local/state/warp-terminal"), join(env.HOME, ".config/warp-terminal"), join(env.HOME, ".local/share/warp-terminal"), join(env.HOME, ".cache/warp-terminal")];

/**
 * The products on this system. `where` is `{ agentmux, wave, warp }`: the installed folder (Windows), the `.app` (macOS) or the AppImage
 * (Linux); `work` is the run's own folder. Each: `exe`, `folder` (what its processes run from), `env`, `data` (its data folders),
 * `scene(n, start)` which lays out `n` terminals in a start of its own.
 */
export function productsOn(os, where, work, env = process.env) {
    const clean = Object.fromEntries(Object.entries(env).filter(([k]) => !/^(AGENTMUX_|WAVETERM_|CLAUDE|MUXBUS)/.test(k)));
    const out = [];
    const byPage = (pageOf) => async (n, start) => {
        const run = await start({ port: 9351 });
        const page = await findPage(9351, pageOf.probe, 90000);
        await sleep(2000);
        const blocks = await evaluate(page.url, pageOf.script(n), 60000);
        await sleep(4000);
        return { run, blocks };
    };
    if (where.agentmux) {
        const home = join(work, "home-agentmux");
        const file = /\.AppImage$/i.test(where.agentmux);
        const exe = file ? where.agentmux : launcherIn(where.agentmux, os);
        out.push({
            id: "agentmux", name: "AgentMux", exe, folder: isApp(where.agentmux) || os === "windows" ? where.agentmux : dirname(exe),
            env: { ...clean, AGENTMUX_HOME_OVERRIDE: home }, portEnv: (p) => ({ AGENTMUX_CDP_PORT: String(p) }), args: () => [], data: [home],
            scene: byPage({ probe: `typeof RpcApi === "object" && document.querySelectorAll("[data-blockid]").length > 0 && document.querySelector(".tab.active") !== null`, script: agentmuxScene }),
        });
    }
    if (where.wave) {
        const [config, data] = [join(work, "home-wave", "config"), join(work, "home-wave", "data")];
        const exe = os === "windows" ? join(where.wave, "Wave.exe") : isApp(where.wave) ? waveInApp(where.wave) : where.wave;
        // Electron's own profile, which the two variables do not move
        const profile = os === "windows" ? join(env.APPDATA, "Wave") : os === "macos" ? join(homedir(), "Library/Application Support/Wave") : join(env.HOME, ".config/Wave");
        out.push({
            id: "wave", name: "Wave", exe, folder: isApp(where.wave) || os === "windows" ? where.wave : dirname(exe),
            env: { ...clean, WAVETERM_CONFIG_HOME: config, WAVETERM_DATA_HOME: data, WAVETERM_NOCONFIRMQUIT: "1" }, folders: [config, data], portEnv: () => ({}), args: (p) => (p ? [`--remote-debugging-port=${p}`] : []), data: [config, data, profile],
            scene: byPage({ probe: `typeof RpcApi !== "undefined" && typeof TabRpcClient === "object" && (document.querySelectorAll("[data-blockid]").length > 0 || [...document.querySelectorAll("button")].some((b) => /^continue/i.test(b.innerText.trim())))`, script: waveScene }),
        });
    }
    if (where.warp) {
        const exe = os === "windows" ? join(where.warp, "warp.exe") : isApp(where.warp) ? warpInApp(where.warp) : where.warp;
        out.push({
            id: "warp", name: "Warp", exe, folder: isApp(where.warp) || os === "windows" ? where.warp : dirname(exe),
            env: clean, portEnv: () => ({}), args: () => [], data: warpData(os, clean),
            // Its page is drawn by itself and has no port: the panes are split with its own shortcut. It opens with one terminal.
            async scene(n, start, shells) {
                const run = await start({});
                await sleep(12000);
                if (n) {
                    // one press at a time, and the next once its terminal has come or gone: keys typed into a pane that is closing are lost
                    for (let have = await settled(run, shells), tries = 0; have !== n && tries < 10; tries++) {
                        if (!(await run.watch.ask("front", "front"))?.ok) { await sleep(500); continue; }
                        if (have < n) await run.watch.ask(`combo ${os === "macos" ? "cmd+d" : "ctrl+shift+d"}`, "combo");
                        else {
                            await run.watch.ask("key exit", "typed");
                            await run.watch.ask("enter", "entered");
                        }
                        const before = have;
                        for (let i = 0; i < 20 && have === before; i++) { await sleep(1000); have = await shells(run); }
                        // where shells are what is counted, the first change may be a passing one
                        have = await settled(run, shells);
                    }
                    await settled(run, shells);
                }
                await sleep(4000);
                return { run, blocks: null };
            },
        });
    }
    return out;
}
