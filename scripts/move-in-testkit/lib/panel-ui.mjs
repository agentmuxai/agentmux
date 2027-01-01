// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Move in pane as the panel actor drives it over CDP: real clicks, real typing and real input events on
// the rendered controls (data-testid hooks added without behavior change). Every method waits for the pane
// to settle before returning, so the actor state machine sees a stable UI.

const T = (id) => `[data-testid="${id}"]`;

function cssAttr(value) {
    return String(value).replace(/\\/g, "\\\\").replace(/"/g, '\\"');
}

export const SELECTORS = {
    pane: T("move-in-pane"),
    consent: T("move-in-consent"),
    inventory: T("move-in-inventory"),
    importPanel: T("move-in-import"),
    importResult: T("move-in-import-result"),
    domains: T("move-in-domains"),
    domainRow: T("move-in-domain-row"),
    team: T("move-in-team"),
    teamRow: T("move-in-team-row"),
    ready: T("move-in-ready"),
    createdAgent: T("move-in-created-agent"),
    dreaming: T("move-in-dreaming"),
    dreamJob: T("move-in-dream-job"),
    summary: T("move-in-summary"),
    heldPane: T("agent-held-pane"),
    composer: T("agent-composer-input"),
    noticeCard: T("agent-notice-card"),
};

export class PanelUi {
    constructor(driver, { platform = process.platform } = {}) {
        this.driver = driver;
        // Accept either the runner's names (windows/macos/linux) or Node's process.platform values.
        this.platform = platform === "macos" ? "darwin" : platform === "windows" ? "win32" : platform;
        this.screenshots = {};
    }

    async openPanel() {
        if (await this.driver.exists(SELECTORS.pane)) return;
        const combo = this.platform === "darwin" ? "meta+shift+p" : "ctrl+shift+p";
        await this.driver.keyCombo(combo);
        await this.driver.waitForSelector(".command-palette-input", { timeoutMs: 10000 });
        await this.driver.type(".command-palette-input", "Bring your history in", { clear: true });
        await this.driver.waitForSelector(".command-palette-item", { timeoutMs: 8000 });
        await this.driver.pressKey("Enter");
        await this.driver.waitForSelector(SELECTORS.pane, { timeoutMs: 15000 });
        await this.driver.waitForSelector(`${SELECTORS.pane} ${SELECTORS.consent}, ${SELECTORS.pane} ${SELECTORS.inventory}`, {
            timeoutMs: 15000,
        });
    }

    async waitConsentLoaded() {
        const has = await this.driver.evaluate(`Boolean(document.querySelector(${JSON.stringify(SELECTORS.inventory)}))`);
        if (has) return;
        await this.driver.waitForSelector(`${SELECTORS.consent}[data-loaded="true"]`, { timeoutMs: 15000 });
    }

    async readStores() {
        return this.driver.evaluate(`[...document.querySelectorAll('[data-testid^="move-in-store-"]')].map((el) => ({
            id: el.getAttribute("data-testid").slice("move-in-store-".length),
            checked: Boolean(el.checked),
            label: el.getAttribute("aria-label") || "",
        }))`);
    }

    async setStoreChecked(id, checked) {
        const sel = T(`move-in-store-${id}`);
        if (!(await this.driver.exists(sel))) return false;
        const current = await this.driver.call("(sel) => Boolean(document.querySelector(sel)?.checked)", [sel]);
        if (current === checked) return true;
        await this.driver.click(sel);
        await this.driver.waitForCall(
            "(sel, checked) => { const el = document.querySelector(sel); return Boolean(el) && Boolean(el.checked) === checked; }",
            [sel, Boolean(checked)],
            { timeoutMs: 8000, label: sel }
        );
        return true;
    }

    async addFolder(folderPath) {
        await this.driver.type(T("move-in-folder-input"), folderPath, { clear: true });
        await this.driver.click(T("move-in-folder-add"));
        await this.driver.waitForCall(
            "(folder) => { const list = document.querySelector('.move-in-folders'); return Boolean(list) && (list.innerText || '').includes(folder); }",
            [folderPath],
            { timeoutMs: 8000, label: "added folder" }
        );
    }

    async setModel(enabled) {
        const sel = T("move-in-model-toggle");
        const current = await this.driver.call("(sel) => Boolean(document.querySelector(sel)?.checked)", [sel]);
        if (current === enabled) return;
        await this.driver.click(sel);
        await this.driver.waitForCall(
            "(sel, checked) => { const el = document.querySelector(sel); return Boolean(el) && Boolean(el.checked) === checked; }",
            [sel, Boolean(enabled)],
            { timeoutMs: 8000, label: sel }
        );
    }

    async runDryRun() {
        await this.driver.click(T("move-in-run-dry-run"));
        const result = await this.driver.waitUntil(
            `(() => {
                if (document.querySelector(${JSON.stringify(SELECTORS.inventory)})) return { ok: true };
                const err = document.querySelector(".move-in-error");
                if (err && (err.innerText || "").trim()) return { ok: false, error: (err.innerText || "").trim() };
                return null;
            })()`,
            { timeoutMs: 180000, pollMs: 250 }
        );
        if (!result.ok) throw new Error(`dry run failed: ${result.error}`);
        return result;
    }

    async importSessions() {
        await this.driver.click(T("move-in-import-run"));
        const result = await this.driver.waitUntil(
            `(() => {
                const el = document.querySelector(${JSON.stringify(SELECTORS.importResult)});
                if (el && el.offsetParent !== null) return { ok: true, text: (el.innerText || "").trim() };
                const err = document.querySelector(".move-in-error");
                if (err && (err.innerText || "").trim()) return { ok: false, error: (err.innerText || "").trim() };
                return null;
            })()`,
            { timeoutMs: 300000, pollMs: 250 }
        );
        if (!result.ok) throw new Error(`import failed: ${result.error}`);
        return result;
    }

    async groupDomains() {
        await this.driver.click(T("move-in-group"));
        await this.driver.waitForSelector(SELECTORS.domainRow, { timeoutMs: 120000 });
        return this.readDomainRows();
    }

    async readDomainRows() {
        return this.driver.evaluate(`[...document.querySelectorAll('[data-testid="move-in-domain-row"]')].map((el) => ({
            id: el.getAttribute("data-domain-id"),
            name: el.getAttribute("data-domain-name"),
            private: el.getAttribute("data-domain-private") === "true",
            skipped: el.getAttribute("data-domain-skipped") === "true",
            folders: (el.getAttribute("data-domain-folders") || "").split("\\n").filter(Boolean),
            text: (el.innerText || "").trim(),
        }))`);
    }

    async renameDomain(id, name) {
        const row = `[data-testid="move-in-domain-row"][data-domain-id="${cssAttr(id)}"]`;
        const input = `${row} [data-testid="move-in-domain-name"]`;
        await this.driver.type(input, name, { clear: true, enter: true, platform: this.platform });
        await this.driver.waitForCall(
            "(row, name) => { const el = document.querySelector(row); return Boolean(el) && el.getAttribute('data-domain-name') === name; }",
            [row, name],
            { timeoutMs: 15000, label: "domain rename" }
        );
    }

    async setDomainPrivate(id, value) {
        const row = `[data-testid="move-in-domain-row"][data-domain-id="${cssAttr(id)}"]`;
        const box = `${row} [data-testid="move-in-domain-private-toggle"]`;
        if (!(await this.driver.exists(box))) throw new Error(`no private checkbox for domain ${id}`);
        const current = await this.driver.call("(sel) => Boolean(document.querySelector(sel)?.checked)", [box]);
        if (current !== value) await this.driver.click(box);
        await this.driver.waitForCall(
            "(row, value) => { const el = document.querySelector(row); return Boolean(el) && el.getAttribute('data-domain-private') === String(Boolean(value)); }",
            [row, Boolean(value)],
            { timeoutMs: 15000, label: "domain private" }
        );
    }

    async setDomainSkipped(id, skipped) {
        const row = `[data-testid="move-in-domain-row"][data-domain-id="${cssAttr(id)}"]`;
        const box = `${row} [data-testid="move-in-domain-include"]`;
        if (!(await this.driver.exists(box))) throw new Error(`no include checkbox for domain ${id}`);
        const currentChecked = await this.driver.call("(sel) => Boolean(document.querySelector(sel)?.checked)", [box]);
        const desiredChecked = !skipped;
        if (currentChecked !== desiredChecked) await this.driver.click(box);
        await this.driver.waitForCall(
            "(row, skipped) => { const el = document.querySelector(row); return Boolean(el) && el.getAttribute('data-domain-skipped') === String(Boolean(skipped)); }",
            [row, Boolean(skipped)],
            { timeoutMs: 15000, label: "domain skipped" }
        );
    }

    async proposeTeam() {
        await this.driver.click(T("move-in-propose-team"));
        await this.driver.waitForSelector(SELECTORS.teamRow, { timeoutMs: 120000 });
        return this.readTeamRows();
    }

    async readTeamRows() {
        return this.driver.evaluate(`[...document.querySelectorAll('[data-testid="move-in-team-row"]')].map((el) => ({
            id: el.getAttribute("data-proposed-id"),
            name: el.getAttribute("data-agent-name"),
            included: el.getAttribute("data-agent-included") === "true",
            private: el.getAttribute("data-agent-private") === "true",
            workspace: el.getAttribute("data-agent-workspace") || "",
            text: (el.innerText || "").trim(),
        }))`);
    }

    async setTeamInclude(id, included) {
        const row = `[data-testid="move-in-team-row"][data-proposed-id="${cssAttr(id)}"]`;
        const box = `${row} [data-testid="move-in-team-include"]`;
        const current = await this.driver.call("(sel) => Boolean(document.querySelector(sel)?.checked)", [box]);
        if (current !== included) await this.driver.click(box);
        await this.driver.waitForCall(
            "(row, included) => { const el = document.querySelector(row); return Boolean(el) && el.getAttribute('data-agent-included') === String(Boolean(included)); }",
            [row, Boolean(included)],
            { timeoutMs: 15000, label: "team include" }
        );
    }

    async renameAgent(id, name) {
        const row = `[data-testid="move-in-team-row"][data-proposed-id="${cssAttr(id)}"]`;
        const input = `${row} [data-testid="move-in-team-name"]`;
        await this.driver.type(input, name, { clear: true, enter: true, platform: this.platform });
        await this.driver.waitForCall(
            "(row, name) => { const el = document.querySelector(row); return Boolean(el) && el.getAttribute('data-agent-name') === name; }",
            [row, name],
            { timeoutMs: 15000, label: "agent rename" }
        );
    }

    async createAgents() {
        const hasButton = await this.driver.exists(T("move-in-create-agents"));
        if (!hasButton) return [];
        const disabled = await this.driver.evaluate(`Boolean(document.querySelector(${JSON.stringify(T("move-in-create-agents"))})?.disabled)`);
        if (disabled) return this.readCreatedAgents();
        await this.driver.click(T("move-in-create-agents"));
        await this.driver.waitUntil(
            `(() => {
                const ready = document.querySelector(${JSON.stringify(SELECTORS.ready)});
                if (!ready) return null;
                if (ready.querySelectorAll('[data-testid="move-in-created-agent"]').length > 0) return { ok: true };
                const btn = ready.querySelector('[data-testid="move-in-create-agents"]');
                if (!btn) return { ok: true };
                const err = document.querySelector(".move-in-error");
                if (err && (err.innerText || "").trim()) return { ok: false, error: (err.innerText || "").trim() };
                // The button is disabled while the request is in flight (and when no agents remain); only a
                // created agent row or an error ends the wait.
                return null;
            })()`,
            { timeoutMs: 300000, pollMs: 250 }
        ).then((res) => {
            if (!res.ok) throw new Error(`create failed: ${res.error}`);
        });
        return this.readCreatedAgents();
    }

    async readCreatedAgents() {
        return this.driver.evaluate(`[...document.querySelectorAll('[data-testid="move-in-created-agent"]')].map((el) => ({
            name: el.getAttribute("data-agent-name"),
            definitionId: el.getAttribute("data-definition-id"),
            proposedId: el.getAttribute("data-proposed-id"),
        }))`);
    }

    async waitForDreaming() {
        await this.driver.waitForSelector(SELECTORS.dreamJob, { timeoutMs: 30000 });
    }

    async startDreaming() {
        const sel = T("move-in-dream-all");
        const disabled = await this.driver.evaluate(`Boolean(document.querySelector(${JSON.stringify(sel)})?.disabled)`);
        if (disabled) return { started: false, reason: "dream button disabled" };
        await this.driver.click(sel);
        await this.driver.waitUntil(
            `(() => {
                const err = document.querySelector(".move-in-error");
                if (err && (err.innerText || "").trim()) return { ok: true, error: (err.innerText || "").trim() };
                const jobs = [...document.querySelectorAll('[data-testid="move-in-dream-job"]')];
                return jobs.some((j) => j.getAttribute("data-job-state") !== "idle") ? { ok: true } : null;
            })()`,
            { timeoutMs: 60000, pollMs: 200 }
        );
        return { started: true };
    }

    async startOngoing() {
        const start = T("move-in-ongoing-start");
        const summary = T("move-in-ongoing-summary");
        if (await this.driver.exists(start)) await this.driver.click(start);
        else if (await this.driver.exists(summary)) await this.driver.click(summary);
        else throw new Error("no Keep importing control in the Move in pane");
        await this.driver.waitUntil(
            `(() => {
                if (document.querySelector(${JSON.stringify(T("move-in-ongoing-extend"))})) return true;
                const sec = [...document.querySelectorAll(".move-in-summary__section")].find((s) => /keep importing/i.test(s.innerText || ""));
                return sec ? /until/i.test(sec.innerText || "") : false;
            })()`,
            { timeoutMs: 20000 }
        );
    }

    async showMoveInTab() {
        if (await this.driver.exists(SELECTORS.pane)) return;
        const tabId = await this.driver.evaluate(`(() => {
            const tab = [...document.querySelectorAll(".pane-tab")].find((el) => /Bring your history in/i.test(el.innerText || ""));
            return tab ? tab.getAttribute("data-tab-id") : null;
        })()`);
        if (!tabId) throw new Error("the Move in tab is not open");
        await this.driver.click(`.pane-tab[data-tab-id="${cssAttr(tabId)}"]`);
        await this.driver.waitForSelector(SELECTORS.pane, { timeoutMs: 15000 });
    }

    async openCreatedAgent(created) {
        const sel = `[data-testid="move-in-created-agent"][data-agent-name="${cssAttr(created.name)}"] [data-testid="move-in-created-agent-open"]`;
        if (await this.driver.exists(sel)) {
            await this.driver.click(sel);
        } else {
            const summaryStart = T("move-in-start-agent");
            if (await this.driver.exists(summaryStart)) await this.driver.click(summaryStart);
        }
        await this.driver.waitForSelector(SELECTORS.heldPane, { timeoutMs: 20000 }).catch(async () => {
            // An already-started agent has a composer instead of the held pane.
            await this.driver.waitForSelector(SELECTORS.composer, { timeoutMs: 20000 });
        });
    }

    async startHeldAgent() {
        if (await this.driver.exists(T("agent-held-start"))) {
            await this.driver.click(T("agent-held-start"));
        }
        await this.driver.waitForSelector(SELECTORS.composer, { timeoutMs: 30000 });
    }

    async agentMessageCounts() {
        return this.driver.evaluate(`({
            user: document.querySelectorAll(".agent-user-message").length,
            assistant: document.querySelectorAll(".agent-markdown-block").length,
        })`);
    }

    async sendAgentMessage(text) {
        const before = await this.driver.evaluate(`document.querySelectorAll(".agent-user-message").length`);
        await this.driver.type(SELECTORS.composer, text, { clear: true, enter: true, platform: this.platform });
        await this.driver.waitUntil(`document.querySelectorAll(".agent-user-message").length > ${Number(before)}`, { timeoutMs: 15000 });
        return { sentAt: Date.now() };
    }

    async waitForAgentReply({ sinceCount, timeoutMs = 45000 } = {}) {
        try {
            await this.driver.waitUntil(`document.querySelectorAll(".agent-markdown-block").length > ${sinceCount}`, {
                timeoutMs,
                pollMs: 250,
            });
            return { replied: true, at: Date.now() };
        } catch {
            return { replied: false, at: null };
        }
    }

    async undoRemove() {
        await this.showMoveInTab();
        await this.driver.waitForSelector(`${SELECTORS.ready} [data-testid="move-in-undo"]`, { timeoutMs: 20000 });
        await this.driver.click(`${SELECTORS.ready} [data-testid="move-in-undo"]`);
        await this.driver.click(T("move-in-undo-confirm-remove"));
        await this.driver.waitUntil(
            `(() => {
                const ready = document.querySelector(${JSON.stringify(SELECTORS.ready)});
                return ready && (ready.getAttribute("data-undone") === "true" || /undone/i.test(ready.innerText || ""));
            })()`,
            { timeoutMs: 120000 }
        );
        return { undone: true, at: Date.now() };
    }

    /** A second undo through the same route the panel posts to, with the window's own auth headers. */
    async secondUndo(planId) {
        const result = await this.driver.call(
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
        return result;
    }

    screenshotPath(runDir, name) {
        return `${runDir}/screenshots/${name}.png`;
    }

    async screenshot(runDir, name) {
        const file = this.screenshotPath(runDir, name);
        await this.driver.screenshot(file);
        this.screenshots[name] = `screenshots/${name}.png`;
        return file;
    }
}
