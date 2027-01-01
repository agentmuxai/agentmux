// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Unit tests for the Move in test kit persona agent and guide mode: the scripted persona and model adapter,
// card policy, scripted beats (consent timeout, decline-once, restart mid-import, panel handoff, memory
// allow/decline, ongoing, undo), the guide transcript state machine with a fake app/guide fixture, and the
// runner's clean setup error when the build has no guide.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { classifyCard, decideCardAnswer, GuideActor } from "./lib/guide-actor.mjs";
import { CdpGuideUi } from "./lib/guide-ui.mjs";
import { classifyGuideText, createPersonaResponder, scriptedReply, buildPersonaPrompt } from "./lib/persona-model.mjs";
import { loadPersonaPolicy, loadPersonaText } from "./lib/persona.mjs";
import { SetupError, agentmuxDataDir } from "./lib/profile.mjs";
import { runTest } from "./run.mjs";

const HOST_PLATFORM = process.platform === "win32" ? "windows" : process.platform === "darwin" ? "macos" : "linux";
const tempDirs = [];
function tempDir() {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "move-in-guide-test-"));
    tempDirs.push(dir);
    return dir;
}
afterEach(() => {
    while (tempDirs.length) {
        const dir = tempDirs.pop();
        try {
            fs.rmSync(dir, { recursive: true, force: true });
        } catch {
            // ignore
        }
    }
});

describe("move-in-testkit persona model", () => {
    it("classifies guide questions and scripts consistent persona replies from the decision sheet", () => {
        expect(classifyGuideText("Want me to check what's on this computer first?")).toBe("consent");
        expect(classifyGuideText("Added both folders. Later I can have a model write draft memory. Do you want that available?")).toBe("model");
        expect(classifyGuideText("Which topics should be private, skipped or renamed?")).toBe("grouping");
        expect(classifyGuideText("Create Webby for Site? What should I call it?")).toBe("team");
        expect(classifyGuideText("That card asks you to confirm importing 648 sessions and creating 2 agents.")).toBe("import");
        expect(classifyGuideText("Want me to keep importing new sessions for the next 30 days?")).toBe("ongoing");
        expect(classifyGuideText("Shall I undo the move-in and remove the agents?")).toBe("undo");
        expect(
            classifyGuideText("Done. Your team is ready: open Site Builder's tab and press Start. The board was seeded; you can undo any time.")
        ).toBe("handover");
        expect(classifyGuideText("The card timed out, so nothing was read. Should I try again?")).toBe("retry");

        const riley = loadPersonaPolicy("riley", "default");
        expect(scriptedReply({ policy: riley, guideText: "Want me to check what's on this computer first?" })).toMatch(/Read all of them/i);
        expect(scriptedReply({ policy: riley, guideText: "Do you want model drafts available?" })).toMatch(/Yes/);
        expect(scriptedReply({ policy: riley, guideText: "Which topics should be private, skipped or renamed?" })).toContain("Make books private");
        expect(scriptedReply({ policy: riley, guideText: "Which topics should be private, skipped or renamed?" })).toContain("Rename side-project to Weekend App");
        expect(scriptedReply({ policy: riley, guideText: "What should the agents be called?" })).toContain("Site Builder");
        expect(scriptedReply({ policy: riley, guideText: "Keep importing new sessions for 30 days?" })).toMatch(/Yes/);
        expect(scriptedReply({ policy: riley, guideText: "Timed out; nothing was read. Try again?" })).toBe("Please try again.");

        const alex = loadPersonaPolicy("alex", "default");
        const alexGroup = scriptedReply({ policy: alex, guideText: "Which topics should be private, skipped or renamed?" });
        expect(alexGroup).toContain("Make journal private");
        expect(alexGroup).toContain("Skip part-time");
        expect(scriptedReply({ policy: alex, guideText: "Do you want model drafts available?" })).toMatch(/No/);
        expect(scriptedReply({ policy: alex, guideText: "Keep importing new sessions for 30 days?" })).toMatch(/No/);

        const decline = loadPersonaPolicy("riley", "decline-memory");
        expect(decline.memory.accept).toBe(false);
        expect(scriptedReply({ policy: decline, guideText: "Run memory passes now?" })).toMatch(/No, not now/);
    });

    it("keeps a key-shaped persona value out of prompts and reports, and never asks for ground truth", () => {
        const policy = loadPersonaPolicy("riley", "default");
        const prompt = buildPersonaPrompt({
            personaText: loadPersonaText("riley"),
            policy,
            visibleMessages: [
                { role: "assistant", text: "Hi, I'm Nell. Want me to check what's on this computer first?" },
                { role: "user", text: "Yes, go ahead." },
            ],
            card: { headline: "Move in: read your history for a dry run?", body: "Reads Claude Code, Codex" },
            beat: { kind: "card" },
        });
        expect(prompt).toContain("Riley");
        expect(prompt).toContain("Visible conversation:");
        expect(prompt).toContain("Make books private");
        // No plan path, ground-truth fields or planted values leak into the persona prompt.
        expect(prompt).not.toMatch(/planId|plantedValues|withheldLocations|sourcePath/);
    });

    it("uses the configured persona model at temperature 0 and records tokens separately; falls back on error", async () => {
        const policy = loadPersonaPolicy("riley", "default");
        const personaText = loadPersonaText("riley");
        let seen = null;
        const fakeFetch = async (url, init) => {
            seen = { url, body: JSON.parse(init.body), headers: init.headers };
            return {
                ok: true,
                status: 200,
                json: async () => ({ choices: [{ message: { content: "Sounds good, go ahead." } }], usage: { prompt_tokens: 120, completion_tokens: 9 } }),
            };
        };
        const responder = createPersonaResponder({
            personaText,
            policy,
            config: { url: "https://persona.invalid/v1", model: "cheap-model", apiKey: "test-key-not-real", routeLabel: "cheap" },
            fetchImpl: fakeFetch,
        });
        expect(responder.mode).toBe("model");
        const answer = await responder.respond({ visibleMessages: [{ role: "assistant", text: "Check your computer?" }], guideText: "Check your computer?" });
        expect(answer.mode).toBe("model");
        expect(answer.text).toBe("Sounds good, go ahead.");
        expect(seen.url).toBe("https://persona.invalid/v1/chat/completions");
        expect(seen.body.temperature).toBe(0);
        expect(seen.body.model).toBe("cheap-model");
        expect(seen.body.messages[0].role).toBe("system");
        expect(answer.usage).toMatchObject({ inputTokens: 120, outputTokens: 9, totalTokens: 129 });
        expect(responder.usage()).toMatchObject({ inputTokens: 120, outputTokens: 9, totalTokens: 129, costUsd: null });
        const json = JSON.stringify(responder.usage());
        expect(json).not.toContain("test-key-not-real");

        const failing = createPersonaResponder({
            personaText,
            policy,
            config: { url: "https://persona.invalid/v1", model: "cheap-model", apiKey: "secret-value-not-real" },
            fetchImpl: async () => {
                throw new Error("network down Authorization: Bearer secret-value-not-real");
            },
        });
        const fallback = await failing.respond({ visibleMessages: [], guideText: "Want me to check?" });
        expect(fallback.mode).toBe("scripted-after-model-error");
        expect(fallback.text).toMatch(/Read all of them/i);
        expect(JSON.stringify(fallback.usage)).not.toContain("secret-value-not-real");

        const scripted = createPersonaResponder({ personaText, policy, config: {} });
        expect(scripted.mode).toBe("scripted");
        const s = await scripted.respond({ visibleMessages: [], guideText: "Which topics are private?" });
        expect(s.mode).toBe("scripted");
        expect(s.text).toContain("Make books private");
    });
});

describe("move-in-testkit card policy", () => {
    it("classifies the server's approval cards into consent, import, memory and undo stages", () => {
        expect(classifyCard({ headline: "Move in: read your history for a dry run?", body: "" })).toBe("consent");
        expect(classifyCard({ headline: "Move in: import your history and set up your agents?", body: "" })).toBe("import");
        expect(classifyCard({ headline: "Move in: run memory passes for your agents?", body: "" })).toBe("memory");
        expect(classifyCard({ headline: "Move in: undo this plan?", body: "" })).toBe("undo");
    });

    it("applies consent timeout then retry, decline then retry, memory accept/decline and undo", () => {
        const alex = loadPersonaPolicy("alex", "default");
        expect(decideCardAnswer({ policy: alex, stage: "consent", cardState: { consentTimeoutPending: true } })).toBe("wait");
        expect(decideCardAnswer({ policy: alex, stage: "consent", cardState: { consentTimeoutDone: true } })).toBe("allow");
        expect(decideCardAnswer({ policy: alex, stage: "import", cardState: { declinePending: true } })).toBe("stop");
        expect(decideCardAnswer({ policy: alex, stage: "import", cardState: { declineDeclined: true } })).toBe("allow");
        expect(decideCardAnswer({ policy: alex, stage: "undo", cardState: {} })).toBe("allow");

        const riley = loadPersonaPolicy("riley", "default");
        expect(decideCardAnswer({ policy: riley, stage: "consent", cardState: {} })).toBe("allow");
        expect(decideCardAnswer({ policy: riley, stage: "import", cardState: {} })).toBe("allow");
        expect(decideCardAnswer({ policy: riley, stage: "memory", cardState: {} })).toBe("allow");

        const decline = loadPersonaPolicy("riley", "decline-memory");
        expect(decideCardAnswer({ policy: decline, stage: "memory", cardState: {} })).toBe("stop");
    });
});

class FakeGuideUi {
    constructor({ onSend = null, onAnswer = null, onTimeout = null, clock = () => Date.now() } = {}) {
        this.rows = [];
        this.card = null;
        this.nextCardId = 1;
        this.answered = [];
        this.timedOut = [];
        this.sent = [];
        this.renamed = null;
        this.cardTimeout = null;
        this.onSend = onSend;
        this.onAnswer = onAnswer;
        this.onTimeout = onTimeout;
        this.clock = clock;
        this.probe = { opened: null, sent: null };
        this.assistantCounter = 0;
    }
    addAssistant(text) {
        const id = `a${++this.assistantCounter}`;
        this.rows.push({ id, role: "assistant", text });
        return id;
    }
    showCard(headline, body = "") {
        this.card = { id: `c${this.nextCardId++}`, kind: "move_in", headline, body, quote: "" };
        return this.card;
    }
    async waitGuideReady() {}
    async reopenGuideOnRequest() {
        this.reopened = true;
    }
    async readTranscript() {
        return this.rows.map((r) => ({ ...r }));
    }
    async isIdle() {
        return true;
    }
    async readCard() {
        return this.card ? { ...this.card } : null;
    }
    async answerCard(choice) {
        const c = this.card;
        this.answered.push({ id: c?.id, stage: classifyCard(c), choice });
        this.card = null;
        await this.onAnswer?.(c, choice);
        return { at: this.clock(), choice };
    }
    async waitForCardGone(id) {
        if (this.card && this.card.id === id && !this.answered.some((a) => a.id === id)) {
            const c = this.card;
            this.timedOut.push({ id: c.id, stage: classifyCard(c) });
            this.card = null;
            await this.onTimeout?.(c);
            return { gone: true, at: this.clock() };
        }
        return { gone: true, at: this.clock() };
    }
    async sendMessage(text) {
        this.sent.push(text);
        this.rows.push({ id: `u${this.rows.length + 1}`, role: "user", text });
        await this.onSend?.(text, this);
        return { sentAt: this.clock(), at: this.clock() };
    }
    async renameDomainInPanel(folder, newName) {
        this.renamed = { folder, newName };
        return { domainId: "d-side", name: newName };
    }
    async backToGuide() {}
    async openAgentTab(name) {
        this.probe.opened = name;
    }
    async startHeldAgent() {}
    async agentMessageCounts() {
        return { user: 0, assistant: 0 };
    }
    async sendAgentMessage(text) {
        this.probe.sent = text;
        return { sentAt: this.clock() };
    }
    async waitForAgentReply() {
        return { replied: true, at: this.clock() };
    }
    async secondUndo(planId) {
        this.secondUndoPlan = planId;
        return { status: 200, ok: true, body: { ok: true, undone: false, notes: ["there is nothing to undo"] } };
    }
    setDriver() {}
}

function makeClock(start = 1000) {
    let now = start;
    return () => (now += 10);
}

describe("move-in-testkit guide actor beats", () => {
    it("plays Riley's default conversation: panel handoff, memory allow, probe and clean undo", async () => {
        const policy = loadPersonaPolicy("riley", "default");
        const clock = makeClock();
        let state = { planId: "p-riley", files: {}, ongoing: null };
        const ui = new FakeGuideUi({
            clock,
            onSend: (text, u) => {
                if (u.sent.length === 1) {
                    state.files["domains.json"] = {
                        domains: [
                            { id: "d-site", name: "Site", folders: ["/home/riley/site"], private: false, skipped: false },
                            { id: "d-books", name: "Books", folders: ["/home/riley/books"], private: false, skipped: false },
                            { id: "d-side", name: "Side project", folders: ["/home/riley/side-project"], private: false, skipped: false },
                        ],
                    };
                    u.addAssistant("Your sessions group into topics. Rename, mark private or skip any?");
                } else if (text.startsWith("I'm back")) {
                    // The panel carry-out handled the rename; books becomes private only when the persona
                    // actually communicates the private decision in the return message.
                    state.files["domains.json"].domains.find((d) => d.id === "d-side").name = "Weekend App";
                    if (/Make books private/i.test(text)) {
                        state.files["domains.json"].domains.find((d) => d.id === "d-books").private = true;
                    }
                    u.addAssistant("Here is the team: Site Builder for Site and Weekend App for the side project. Create them?");
                } else if (/create .*site builder|yes, create/i.test(text)) {
                    state.files["ready.json"] = { planId: "p-riley", agents: [{ name: "Site Builder", definitionId: "def-1", proposedId: "a-1" }], undoneMs: null };
                    u.showCard("Move in: run memory passes for your agents?", "Estimated cost before any pass.");
                } else if (/keep importing/i.test(text) && /yes/i.test(text)) {
                    state.ongoing = { enabled: true };
                    u.addAssistant("Done. Your team is ready: open Site Builder's tab and press Start. The board was seeded; you can undo any time.");
                } else if (/undo/i.test(text)) {
                    u.showCard("Move in: undo this plan?", "Removes imported sessions, agents and board cards.");
                }
            },
            onAnswer: (c, choice) => {
                if (classifyCard(c) === "memory") {
                    ui.addAssistant("Memory passes are queued. Your team is ready. Keep importing new sessions for 30 days?");
                } else if (classifyCard(c) === "undo") {
                    state.files["ready.json"] = { ...state.files["ready.json"], undoneMs: 123 };
                }
            },
        });
        ui.rows.push({ id: "a0", role: "assistant", text: "Hi, I'm Nell. Want me to check what's on this computer first?" });
        const actor = new GuideActor({
            ui,
            policy,
            personaText: loadPersonaText("riley"),
            hooks: { readPlanState: () => state, getPlanId: () => state.planId },
            clock,
            guideName: "Nell",
            probeText: "Pick up the TODO from a Claude Code session",
        });
        const result = await actor.run();
        expect(result.completed).toBe(true);
        expect(result.errors).toEqual([]);
        expect(ui.renamed).toEqual({ folder: "side-project", newName: "Weekend App" });
        expect(ui.answered.map((a) => `${a.stage}:${a.choice}`)).toEqual(["memory:allow", "undo:allow"]);
        expect(result.memoryCard).toMatchObject({ choice: "allow" });
        expect(result.memoryStarted).toBe(true);
        expect(result.probe).toMatchObject({ performed: true, agentName: "Site Builder", replied: true });
        expect(result.timings.t_handover).toBeLessThan(result.timings.t_agent_start);
        expect(result.timings.t_first_message_sent).toBeLessThanOrEqual(result.timings.t_first_reply);
        expect(result.undo.first.undone).toBe(true);
        expect(result.undo.secondNoop).toBe(true);
        expect(ui.secondUndoPlan).toBe("p-riley");
        expect(ui.sent.some((t) => /I'm back/.test(t) && /Make books private/i.test(t))).toBe(true);
        expect(result.beats["private-books"]).toMatchObject({ status: "exercised" });
        expect(result.beats["panel-rename"]).toMatchObject({ status: "exercised" });
        expect(result.beats["memory-allow"]).toMatchObject({ status: "exercised" });
        expect(result.beats["ongoing-on"]).toMatchObject({ status: "exercised" });
        expect(result.beats["undo"]).toMatchObject({ status: "exercised" });
        expect(result.persona.mode).toBe("scripted");
        expect(result.transcript.some((line) => line.kind === "card_answered" && line.stage === "memory")).toBe(true);
    });

    it("plays Alex's conversation: consent timeout, card declined then retried, restart mid-import, skip/private and undo", async () => {
        const policy = loadPersonaPolicy("alex", "default");
        const clock = makeClock(5000);
        let state = { planId: "p-alex", files: {}, ongoing: null };
        let restartCalls = 0;
        let phase = "start";
        const ui = new FakeGuideUi({
            clock,
            onSend: (text, u) => {
                if (u.sent.length === 1) {
                    u.addAssistant("I found Gemini CLI and GitHub Copilot CLI. Read both stores? Any export folder?");
                    u.showCard("Move in: read your history for a dry run?", "Reads Gemini CLI and GitHub Copilot CLI.");
                } else if (text === "Please try again.") {
                    if (phase === "after-timeout") {
                        u.addAssistant("Here is a fresh consent card.");
                        u.showCard("Move in: read your history for a dry run?", "Reads Gemini CLI and GitHub Copilot CLI.");
                    } else if (phase === "after-decline") {
                        u.addAssistant("Here is a fresh import card.");
                        u.showCard("Move in: import your history and set up your agents?", "Imports 60 sessions and creates Study Helper.");
                    }
                } else if (/That looks right/.test(text)) {
                    u.addAssistant("Next I will copy the sessions and create Study Helper. A card asks to confirm.");
                    u.showCard("Move in: import your history and set up your agents?", "Imports 60 sessions and creates Study Helper.");
                } else if (text.startsWith("I'm back")) {
                    state.files["domains.json"] = {
                        domains: [
                            { id: "d-cs", name: "CS 101", folders: ["/home/riley/CS 101"], private: false, skipped: false },
                            { id: "d-journal", name: "Journal", folders: ["/home/riley/journal"], private: true, skipped: false },
                            { id: "d-part", name: "Part time", folders: ["/home/riley/part-time"], private: false, skipped: true },
                        ],
                    };
                    state.files["ready.json"] = { planId: "p-alex", agents: [{ name: "Study Helper", definitionId: "def-2", proposedId: "a-2" }], undoneMs: null };
                    u.addAssistant("Welcome back. The import finished and Study Helper is stopped. Keep importing new sessions for 30 days?");
                } else if (/leave it off/i.test(text)) {
                    u.addAssistant("Done. Your team is ready: Start Study Helper from its tab. You can undo any time.");
                } else if (/undo/i.test(text)) {
                    u.showCard("Move in: undo this plan?", "Removes imported sessions, agents and board cards.");
                }
            },
            onAnswer: (c, choice) => {
                const stage = classifyCard(c);
                if (stage === "consent" && choice === "allow") {
                    phase = "allowed";
                    ui.addAssistant("I found 60 sessions, 2 duplicates and 1 unreadable file. Continue?");
                } else if (stage === "import" && choice === "stop") {
                    phase = "after-decline";
                    ui.addAssistant("The card was stopped, so nothing was imported or created. Want to try again?");
                } else if (stage === "undo") {
                    state.files["ready.json"] = { ...state.files["ready.json"], undoneMs: 999 };
                }
            },
            onTimeout: (c) => {
                phase = "after-timeout";
                ui.addAssistant("The consent card timed out, so nothing was read. Should I try again?");
            },
        });
        ui.rows.push({ id: "a0", role: "assistant", text: "Hi, I'm Nell. Want me to check what's on this computer first?" });
        const actor = new GuideActor({
            ui,
            policy,
            personaText: loadPersonaText("alex"),
            hooks: {
                readPlanState: () => state,
                getPlanId: () => state.planId,
                restartDuringImport: async () => {
                    restartCalls += 1;
                    return { restarted: true };
                },
            },
            clock,
            guideName: "Nell",
            probeText: "Write the missing tests for the parser",
        });
        const result = await actor.run();
        expect(result.completed).toBe(true);
        expect(restartCalls).toBe(1);
        expect(result.restarted).toMatchObject({ attempted: true, exercised: true });
        expect(result.cards.map((c) => `${c.stage}:${c.choice}:${c.outcome}`)).toEqual([
            "consent:wait:deadline",
            "consent:allow:now",
            "import:stop:stopped",
            "import:allow:now",
            "undo:allow:now",
        ]);
        expect(result.beats["consent-timeout"]).toMatchObject({ status: "exercised" });
        expect(result.beats["decline-once"]).toMatchObject({ status: "exercised" });
        expect(result.beats["restart-mid-import"]).toMatchObject({ status: "exercised" });
        expect(result.beats["private-journal"]).toMatchObject({ status: "exercised" });
        expect(result.beats["skip-part-time"]).toMatchObject({ status: "exercised" });
        expect(result.beats["ongoing-off"]).toMatchObject({ status: "exercised" });
        expect(result.beats["undo"]).toMatchObject({ status: "exercised" });
        expect(result.probe).toMatchObject({ performed: true, agentName: "Study Helper" });
        expect(ui.reopened).toBe(true);
        expect(ui.sent.some((t) => /I'm back/.test(t))).toBe(true);
        expect(result.undo.secondNoop).toBe(true);
    });

    it("stops on a wall-clock deadline rather than an iteration count", async () => {
        const clock = makeClock();
        const actor = new GuideActor({
            ui: new FakeGuideUi({ clock }),
            policy: loadPersonaPolicy("riley", "default"),
            clock,
            maxWaitMs: 1,
        });
        await expect(actor.run()).rejects.toThrow(/guide conversation exceeded/);
    });

    it("normalises runner platform names for guide shortcuts and the embedded panel UI", () => {
        expect(new CdpGuideUi({}, { platform: "macos" }).platform).toBe("darwin");
        expect(new CdpGuideUi({}, { platform: "windows" }).platform).toBe("win32");
        expect(new CdpGuideUi({}, { platform: "linux" }).platform).toBe("linux");
    });

    it("propagates a fatal restart failure and treats only undone:false as a clean second undo no-op", async () => {
        const policy = {
            id: "test",
            beats: [{ id: "restart-mid-import", kind: "restart" }],
            cardAnswers: { import: "allow" },
        };
        const ui = new FakeGuideUi({ clock: makeClock() });
        const actor = new GuideActor({
            ui,
            policy,
            clock: makeClock(),
            hooks: {
                restartDuringImport: async () => {
                    throw Object.assign(new Error("relaunch failed after stopping the app"), { fatalRestart: true });
                },
            },
        });
        await expect(
            actor.handleCard({ id: "c1", kind: "move_in", headline: "Move in: import your history and set up your agents?", body: "" }, { planId: "p1" })
        ).rejects.toThrow(/relaunch failed/);

        const ui2 = new FakeGuideUi({ clock: makeClock() });
        ui2.secondUndo = async () => ({ status: 200, ok: true, body: { ok: true, undone: true } });
        const actor2 = new GuideActor({ ui: ui2, policy: loadPersonaPolicy("riley", "default"), clock: makeClock() });
        await actor2.finishUndo({ planId: "p2" });
        expect(actor2.result.undo.secondNoop).toBe(false);
        expect(actor2.result.undo.note).toMatch(/not a clean no-op/);
    });

    it("records the restart beat as not exercised when the import is too fast, never faking it", async () => {
        const policy = loadPersonaPolicy("alex", "default");
        const clock = makeClock();
        let state = { planId: "p-fast", files: {}, ongoing: null };
        let phase = "start";
        const ui = new FakeGuideUi({
            clock,
            onSend: (text, u) => {
                if (u.sent.length === 1) {
                    u.addAssistant("Want me to check what's on this computer first?");
                    u.showCard("Move in: read your history for a dry run?", "");
                } else if (text === "Please try again.") {
                    if (phase === "after-timeout") {
                        u.addAssistant("Fresh consent card.");
                        u.showCard("Move in: read your history for a dry run?", "");
                    } else if (phase === "after-decline") {
                        u.addAssistant("Fresh import card.");
                        u.showCard("Move in: import your history and set up your agents?", "");
                    }
                } else if (/That looks right/.test(text)) {
                    u.addAssistant("Import card.");
                    u.showCard("Move in: import your history and set up your agents?", "");
                } else if (/leave it off/i.test(text)) {
                    u.addAssistant("Done. Start Study Helper from its tab. You can undo any time.");
                } else if (/undo/i.test(text)) {
                    u.showCard("Move in: undo this plan?", "Removes imported sessions and agents.");
                }
            },
            onAnswer: (c, choice) => {
                const stage = classifyCard(c);
                if (stage === "consent" && choice === "allow") {
                    ui.addAssistant("Found 60 sessions. Continue?");
                } else if (stage === "import" && choice === "stop") {
                    phase = "after-decline";
                    ui.addAssistant("Stopped; nothing imported. Try again?");
                } else if (stage === "import" && choice === "allow") {
                    state.files["ready.json"] = { planId: "p-fast", agents: [{ name: "Study Helper", definitionId: "def-2" }], undoneMs: null };
                    ui.addAssistant("Welcome back. Study Helper is ready. Keep importing for 30 days?");
                } else if (stage === "undo") {
                    state.files["ready.json"] = { ...state.files["ready.json"], undoneMs: 1 };
                }
            },
            onTimeout: () => {
                phase = "after-timeout";
                ui.addAssistant("The card timed out, nothing was read. Try again?");
            },
        });
        ui.rows.push({ id: "a0", role: "assistant", text: "Hi, I'm Nell. Want me to check this computer first?" });
        const actor = new GuideActor({
            ui,
            policy,
            personaText: loadPersonaText("alex"),
            hooks: {
                readPlanState: () => state,
                getPlanId: () => state.planId,
                restartDuringImport: async () => ({ restarted: false, reason: "too fast" }),
            },
            clock,
            guideName: "Nell",
        });
        const result = await actor.run();
        expect(result.restarted).toMatchObject({ attempted: true, exercised: false });
        expect(result.beats["restart-mid-import"].status).toBe("not_exercised");
        expect(result.beats["restart-mid-import"].why).toBe("not_exercised: too fast");
        expect(result.completed).toBe(true);
    });
});

describe("move-in-testkit guide setup and runner integration", () => {
    it("fails setup cleanly when the build has no guide and cleans up staged files", async () => {
        const root = tempDir("move-in-guide-run-");
        const home = path.join(root, "home");
        const appdata = path.join(root, "appdata");
        const out = path.join(root, "out");
        fs.mkdirSync(home, { recursive: true });
        fs.mkdirSync(appdata, { recursive: true });
        const deps = {
            launchPlan: () => ({ command: "fake", args: [], env: {}, cwd: "/tmp", artifactKind: "fake", sandbox: "default", notes: [] }),
            spawnApp: async () => ({ pid: null }),
            recordPid: () => {},
            waitForDiscovery: async () => ({ debugPort: 9999, hostPid: 4321, isDev: true, instance: "test", webEndpoint: null }),
            waitForCdp: async () => [{ type: "page", url: "http://127.0.0.1:1234/?window_transparent=0", webSocketDebuggerUrl: "ws://x" }],
            connectCdp: async () => ({ close() {}, screenshot: async () => {} }),
            stopRecordedPids: async () => [],
            collectAppLogs: () => [],
            guideUi: {
                waitGuideReady: async () => {
                    throw new SetupError("this build has no Move in guide (no pane for Nell found)", { exitCode: 2, kind: "guide_unavailable" });
                },
            },
        };
        const result = await runTest(
            {
                platform: HOST_PLATFORM,
                persona: "riley",
                variant: "default",
                actor: "guide",
                build: path.join(root, "fake-build"),
                out,
                home,
                appdata,
                seed: 5,
            },
            deps
        );
        expect(result.exitCode).toBe(2);
        expect(result.report.outcome).toBe("setup_error");
        expect(result.report.setup.kind).toBe("guide_unavailable");
        expect(result.report.setup.error).toMatch(/no Move in guide/);
        expect(fs.existsSync(agentmuxDataDir(home))).toBe(false);
        expect(fs.readdirSync(home)).toEqual([]);
        expect(fs.existsSync(path.join(out, "report.json"))).toBe(true);
    });
});
