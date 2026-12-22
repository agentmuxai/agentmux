// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The guide agent's pane and the Move in pane as the guide-mode actor drives them over CDP: the rendered
// conversation, real composer sends, real notice-card buttons (`Allow now` / `Stop it`) and the panel handoff.
// Uses the agent pane's existing data-node-id / data-node-type row attributes and the small data-testid hooks.

import { SetupError } from "./profile.mjs";
import { PanelUi } from "./panel-ui.mjs";

function cssAttr(value) {
    return String(value).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

const SLEEP = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export class CdpGuideUi {
    constructor(driver, { platform = process.platform, guideName = "Nell", setupTimeoutMs = 30000, clock = () => Date.now() } = {}) {
        this.driver = driver;
        // Accept either the runner's names (windows/macos/linux) or Node's process.platform values.
        this.platform = platform === "macos" ? "darwin" : platform === "windows" ? "win32" : platform;
        this.guideName = guideName;
        this.setupTimeoutMs = setupTimeoutMs;
        this.clock = clock;
        this.panel = new PanelUi(driver, { platform: this.platform });
    }

    setDriver(driver) {
        this.driver = driver;
        this.panel = new PanelUi(driver, { platform: this.platform });
    }

    async findGuideTab({ timeoutMs = 0 } = {}) {
        const deadline = Date.now() + timeoutMs;
        for (;;) {
            const tab = await this.driver.call(
                `(label) => {
                    const ws = [...document.querySelectorAll(".tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                    if (ws) return { tabId: ws.getAttribute("data-tab-id"), label: (ws.innerText || "").trim(), workspace: true };
                    const hit = [...document.querySelectorAll(".pane-tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                    return hit ? { tabId: hit.getAttribute("data-tab-id"), label: (hit.innerText || "").trim(), workspace: false } : null;
                }`,
                [this.guideName]
            );
            if (tab) return tab;
            if (Date.now() >= deadline) return null;
            await SLEEP(250);
        }
    }

    async clickGuideTab(tab) {
        const selector = tab.workspace
            ? `.tab[data-tab-id="${cssAttr(tab.tabId)}"]`
            : `.pane-tab[data-tab-id="${cssAttr(tab.tabId)}"]`;
        await this.driver.click(selector).catch(() => {});
        await SLEEP(200);
        if (tab.workspace) {
            // Inside the guide's workspace tab there may be a pane pill too; select it if the guide pane is not
            // the visible agent pane yet.
            const info = await this.guidePaneInfo();
            if (!info || info.name !== this.guideName || !info.visible) {
                const paneTab = await this.driver.call(
                    `(label) => {
                        const hit = [...document.querySelectorAll(".pane-tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                        return hit ? hit.getAttribute("data-tab-id") : null;
                    }`,
                    [this.guideName]
                );
                if (paneTab) await this.driver.click(`.pane-tab[data-tab-id="${cssAttr(paneTab)}"]`).catch(() => {});
            }
        }
    }

    async guidePaneInfo() {
        return this.driver.evaluate(`(() => {
            const panes = [...document.querySelectorAll('[data-testid="agent-pane"]')];
            const visible = panes.find((el) => el.offsetParent !== null) ?? panes[0];
            if (!visible) return null;
            return {
                name: visible.getAttribute("data-agent-name"),
                blockId: visible.getAttribute("data-block-id"),
                visible: visible.offsetParent !== null,
            };
        })()`);
    }

    /** Select the guide's tab and wait until its pane has rendered. Fails setup clearly when no guide exists. */
    async selectGuideTab() {
        const deadline = Date.now() + this.setupTimeoutMs;
        for (;;) {
            const info = await this.guidePaneInfo();
            if (info && info.name === this.guideName && info.visible) return info;
            const tab = await this.findGuideTab();
            if (tab?.tabId) {
                await this.clickGuideTab(tab);
                await SLEEP(150);
                const after = await this.guidePaneInfo();
                if (after && after.name === this.guideName && after.visible) return after;
                if (after && (after.name === null || after.name === "")) {
                    // The guide tab is selected but its pane shows the sign-in/empty state.
                    const hasComposer = await this.driver.exists('[data-testid="agent-composer-input"]');
                    if (!hasComposer) {
                        throw new SetupError(`the ${this.guideName} pane is present but not ready (is the test model account signed in?)`, {
                            exitCode: 2,
                            kind: "guide_not_ready",
                        });
                    }
                }
            }
            if (Date.now() >= deadline) {
                const tabs = await this.driver.evaluate(`[
                    ...document.querySelectorAll(".tab[data-tab-id], .pane-tab[data-tab-id]"),
                ].map((el) => (el.innerText || "").trim())`);
                throw new SetupError(`this build has no Move in guide (no pane for ${this.guideName} found; tabs: ${tabs.join(", ") || "none"})`, {
                    exitCode: 2,
                    kind: "guide_unavailable",
                    details: { tabs },
                });
            }
            await SLEEP(300);
        }
    }

    /** Reopen the guide through its command palette entry (after a restart). */
    async reopenGuideOnRequest() {
        const combo = this.platform === "darwin" ? "meta+shift+p" : "ctrl+shift+p";
        await this.driver.keyCombo(combo);
        await this.driver.waitForSelector(".command-palette-input", { timeoutMs: 10000 });
        await this.driver.type(".command-palette-input", "Open Move in guide", { clear: true, platform: this.platform });
        await this.driver.waitForSelector(".command-palette-item", { timeoutMs: 8000 });
        await this.driver.pressKey("Enter");
        await SLEEP(400);
        await this.selectGuideTab();
    }

    async waitGuideReady() {
        const info = await this.selectGuideTab();
        await this.driver.waitForSelector('[data-testid="agent-composer-input"]', { timeoutMs: 30000 });
        await this.waitForTranscript({ minRows: 1, timeoutMs: 60000 });
        await this.waitIdle({ timeoutMs: 30000 });
        return info;
    }

    async waitForTranscript({ minRows = 1, timeoutMs = 30000 } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            const rows = await this.readTranscript();
            if (rows.length >= minRows) return rows;
            await SLEEP(200);
        }
        throw new SetupError(`the guide transcript did not render ${minRows} message(s)`, { exitCode: 2, kind: "guide_not_ready" });
    }

    async readTranscript() {
        return this.driver.evaluate(`(() => {
            const panes = [...document.querySelectorAll('[data-testid="agent-pane"]')];
            const pane = panes.find((el) => el.offsetParent !== null) ?? panes[0];
            if (!pane) return [];
            const rows = [...pane.querySelectorAll('.agent-document-row')];
            const out = [];
            for (const row of rows) {
                const type = row.getAttribute("data-node-type");
                const id = row.getAttribute("data-node-id");
                if (type === "user_message") {
                    const el = row.querySelector(".agent-user-message");
                    if (!el) continue;
                    const text = ((el.querySelector("pre") || el).innerText || "").trim();
                    if (text) out.push({ id, role: "user", type, text });
                } else if (type === "markdown") {
                    const el = row.querySelector(".agent-markdown-block");
                    if (!el) continue;
                    const text = (el.innerText || "").trim();
                    if (text) out.push({ id, role: "assistant", type, text });
                }
            }
            return out;
        })()`);
    }

    async isIdle() {
        return this.driver.evaluate(`(() => {
            const panes = [...document.querySelectorAll('[data-testid="agent-pane"]')];
            const pane = panes.find((el) => el.offsetParent !== null) ?? panes[0];
            if (!pane) return false;
            if (pane.querySelector(".agent-working-row-progress, .agent-working-row--loading")) return false;
            const composer = pane.querySelector('[data-testid="agent-composer-input"]');
            return Boolean(composer);
        })()`);
    }

    async waitIdle({ timeoutMs = 30000, settleMs = 600, pollMs = 150 } = {}) {
        const deadline = Date.now() + timeoutMs;
        let idleSince = null;
        while (Date.now() < deadline) {
            const idle = await this.isIdle();
            if (idle) {
                if (idleSince == null) idleSince = Date.now();
                if (Date.now() - idleSince >= settleMs) return true;
            } else {
                idleSince = null;
            }
            await SLEEP(pollMs);
        }
        return false;
    }

    async readCard() {
        const card = await this.driver.evaluate(`(() => {
            const cards = [...document.querySelectorAll('[data-testid="agent-notice-card"]')].filter((el) => el.offsetParent !== null);
            const el = cards.find((c) => c.getAttribute("data-notice-kind") === "move_in") ?? cards[0];
            if (!el) return null;
            const text = (sel) => { const n = el.querySelector(sel); return n ? (n.innerText || "").trim() : ""; };
            return {
                id: el.getAttribute("data-notice-id"),
                kind: el.getAttribute("data-notice-kind"),
                headline: text('[data-testid="agent-notice-headline"]'),
                body: text('[data-testid="agent-notice-body"]'),
                quote: text(".agent-notice-quote"),
                hasAllow: Boolean(el.querySelector('[data-testid="agent-notice-allow"]')),
                hasStop: Boolean(el.querySelector('[data-testid="agent-notice-stop"]')),
            };
        })()`);
        return card;
    }

    async answerCard(choice) {
        const sel = choice === "stop" ? '[data-testid="agent-notice-stop"]' : '[data-testid="agent-notice-allow"]';
        const visible = await this.driver.call(
            `(sel) => {
                const cards = [...document.querySelectorAll('[data-testid="agent-notice-card"]')].filter((el) => el.offsetParent !== null);
                const el = cards.find((c) => c.getAttribute("data-notice-kind") === "move_in") ?? cards[0];
                if (!el) return false;
                const btn = el.querySelector(sel);
                return Boolean(btn) && !btn.disabled;
            }`,
            [sel]
        );
        if (!visible) throw new Error(`no visible notice card with a ${choice} button`);
        await this.driver.click(sel);
        return { at: this.clock(), choice };
    }

    async waitForCardGone(id, { timeoutMs = 45000 } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            const present = await this.driver.call(
                `(id) => [...document.querySelectorAll('[data-testid="agent-notice-card"]')].some((el) => el.getAttribute("data-notice-id") === id && el.offsetParent !== null)`,
                [id]
            );
            if (!present) return { gone: true, at: this.clock() };
            await SLEEP(300);
        }
        return { gone: false, at: this.clock() };
    }

    async sendMessage(text) {
        await this.selectGuideTab();
        await this.driver.waitForSelector('[data-testid="agent-composer-input"]', { timeoutMs: 15000 });
        const before = (await this.readTranscript()).length;
        await this.driver.type('[data-testid="agent-composer-input"]', text, { clear: true, enter: true, platform: this.platform });
        const sentAt = this.clock();
        const deadline = Date.now() + 20000;
        while (Date.now() < deadline) {
            const rows = await this.readTranscript();
            if (rows.length > before) return { sentAt, at: this.clock(), rows: rows.length };
            await SLEEP(200);
        }
        return { sentAt, at: this.clock(), rows: before, note: "user row not observed" };
    }

    async waitForAssistantReply({ sinceAssistantCount, timeoutMs = 90000, settleMs = 1200 } = {}) {
        const deadline = Date.now() + timeoutMs;
        let lastKey = null;
        let stableSince = null;
        while (Date.now() < deadline) {
            const rows = await this.readTranscript();
            const assistant = rows.filter((r) => r.role === "assistant");
            if (assistant.length > sinceAssistantCount) {
                const key = rows.map((r) => `${r.id}:${r.text.length}`).join("|");
                const idle = await this.isIdle();
                if (key !== lastKey) {
                    lastKey = key;
                    stableSince = Date.now();
                } else if (idle && Date.now() - stableSince >= settleMs) {
                    return { replied: true, at: this.clock(), rows };
                }
            }
            await SLEEP(250);
        }
        return { replied: false, at: null, rows: await this.readTranscript() };
    }

    async openMoveInPanelForHandoff() {
        await this.panel.openPanel();
        await this.panel.waitConsentLoaded();
        if (!(await this.panel.readDomainRows().catch(() => [])).length) {
            await this.panel.groupDomains().catch(() => {});
        }
        return this.panel;
    }

    async renameDomainInPanel(folder, newName) {
        const panel = await this.openMoveInPanelForHandoff();
        const rows = await panel.readDomainRows();
        const normal = (p) => String(p || "").replace(/\\/g, "/").replace(/\/+$/, "");
        const match = rows.find((r) => r.folders.some((f) => normal(f).endsWith(`/${folder}`) || normal(f) === folder));
        if (!match) throw new Error(`no domain row for ${folder} in the Move in pane`);
        await panel.renameDomain(match.id, newName);
        return { domainId: match.id, name: newName };
    }

    async backToGuide() {
        // Move in may put each agent in its own workspace tab; switch back to the guide's workspace tab and
        // its pane pill the same way selectGuideTab does.
        await this.selectGuideTab();
        await this.waitIdle({ timeoutMs: 15000 });
    }

    async openAgentTab(name) {
        // Move in creates each agent in its own workspace tab (.tab[data-tab-id]); activate that workspace
        // tab first, then its pane pill when present.
        const found = await this.driver.call(
            `(label) => {
                const ws = [...document.querySelectorAll(".tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                const pane = [...document.querySelectorAll(".pane-tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                return {
                    workspaceTabId: ws ? ws.getAttribute("data-tab-id") : null,
                    paneTabId: pane ? pane.getAttribute("data-tab-id") : null,
                };
            }`,
            [name]
        );
        if (!found?.workspaceTabId && !found?.paneTabId) throw new Error(`no tab for created agent ${name}`);
        if (found.workspaceTabId) {
            await this.driver.click(`.tab[data-tab-id="${cssAttr(found.workspaceTabId)}"]`);
            await SLEEP(200);
            const paneTab = await this.driver.call(
                `(label) => {
                    const hit = [...document.querySelectorAll(".pane-tab[data-tab-id]")].find((el) => (el.innerText || "").includes(label));
                    return hit ? hit.getAttribute("data-tab-id") : null;
                }`,
                [name]
            );
            if (paneTab) await this.driver.click(`.pane-tab[data-tab-id="${cssAttr(paneTab)}"]`).catch(() => {});
        } else if (found.paneTabId) {
            await this.driver.click(`.pane-tab[data-tab-id="${cssAttr(found.paneTabId)}"]`);
        }
        await this.driver.waitForSelector('[data-testid="agent-held-pane"], [data-testid="agent-composer-input"]', { timeoutMs: 20000 });
    }

    async startHeldAgent() {
        if (await this.driver.exists('[data-testid="agent-held-start"]')) {
            await this.driver.click('[data-testid="agent-held-start"]');
        }
        await this.driver.waitForSelector('[data-testid="agent-composer-input"]', { timeoutMs: 30000 });
    }

    async agentMessageCounts() {
        return this.driver.evaluate(`({
            user: document.querySelectorAll(".agent-user-message").length,
            assistant: document.querySelectorAll(".agent-markdown-block").length,
        })`);
    }

    async sendAgentMessage(text) {
        const before = await this.agentMessageCounts();
        await this.driver.type('[data-testid="agent-composer-input"]', text, { clear: true, enter: true, platform: this.platform });
        const deadline = Date.now() + 15000;
        while (Date.now() < deadline) {
            const now = await this.agentMessageCounts();
            if (now.user > before.user) return { sentAt: this.clock(), at: this.clock() };
            await SLEEP(200);
        }
        return { sentAt: this.clock(), at: this.clock(), note: "user row not observed" };
    }

    async waitForAgentReply({ sinceCount, timeoutMs = 45000 } = {}) {
        const deadline = Date.now() + timeoutMs;
        while (Date.now() < deadline) {
            const now = await this.agentMessageCounts();
            if (now.assistant > sinceCount) return { replied: true, at: this.clock() };
            await SLEEP(250);
        }
        return { replied: false, at: null };
    }

    async secondUndo(planId) {
        return this.driver.call(
            `async (planId) => {
                const headers = { "Content-Type": "application/json" };
                const api = window.api || {};
                const key = (api.getWindowKey && (await api.getWindowKey())) || (api.getAuthKey && api.getAuthKey());
                const session = api.getSessionToken && api.getSessionToken();
                if (key) headers["X-AuthKey"] = key;
                if (session) headers["X-AM-Session"] = session;
                const res = await fetch("/api/v1/move-in/undo", {
                    method: "POST",
                    headers,
                    body: JSON.stringify({ planId, keepAgents: false, keepRecord: false }),
                });
                const json = await res.json().catch(() => null);
                return { status: res.status, ok: Boolean(res.ok && json && json.ok), body: json };
            }`,
            [planId]
        );
    }

    async screenshot(filePath) {
        return this.driver.screenshot(filePath);
    }
}
